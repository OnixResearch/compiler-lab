use crate::{coverage::configure, lab::write_json};
use anyhow::{Context, Result, ensure};
use compiler_lab::{
    coverage_map::CoverageMap,
    process::{ProcessStatus, run_command_to_file_with_budget},
    storage::{StorageBudget, StorageLimits, remove_owned_tree},
    validation::cache_protocol::{CacheEvent, CacheProbe},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{OpenOptionsExt, PermissionsExt},
        },
    },
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

const OWNER: &str = "compiler-lab instrumented build cache 1\n";
const RECIPE: &str = "compiler-lab cargo-llvm-cov run --locked --offline --json --skip-functions --dep-coverage cranelift-codegen,cranelift-frontend --bin compiler-lab --target HOST -- --version; dev-debug=0; nix-build-top=unset; cache=1; mapping=04; sources=codegen-all,frontend-switch";
const BINARY: &str = "compiler-lab-instrumented";
const MAPPING: &str = "coverage-map.bin";
static INSTALL_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Serialize)]
pub struct CacheSettings {
    pub directory: Option<PathBuf>,
    pub max_bytes: u64,
    pub min_free_bytes: u64,
}

impl Default for CacheSettings {
    fn default() -> Self {
        Self {
            directory: None,
            max_bytes: 512 * 1024 * 1024,
            min_free_bytes: 1024 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PreparationTiming {
    pub input_scan_ns: u64,
    pub lookup_ns: u64,
    pub build_ns: u64,
    pub mapping_ns: u64,
    pub install_ns: u64,
    pub total_ns: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct CacheReport {
    pub key: String,
    pub status: String,
    pub directory: PathBuf,
    pub binary_blake3: String,
    pub publication: String,
    pub corruption: Option<String>,
}

pub(crate) fn elapsed_ns(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct InputRecord {
    path: PathBuf,
    kind: String,
    blake3: String,
    executable: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct InputIdentity {
    pub key: String,
    pub host: String,
    pub cargo: PathBuf,
    records: BTreeMap<String, InputRecord>,
    environment: BTreeMap<String, String>,
}

fn frame(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

fn regular_file(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .with_context(|| format!("Open regular cache input {}", path.display()))?;
    ensure!(
        file.metadata()?.is_file(),
        "Input is not a regular file: {}",
        path.display()
    );
    Ok(file)
}

pub(crate) fn file_hash(path: &Path) -> Result<String> {
    let mut file = regular_file(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn record_file(
    records: &mut BTreeMap<String, InputRecord>,
    label: String,
    path: &Path,
) -> Result<()> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("Read build input {}", path.display()))?;
    let (kind, digest, executable) = if metadata.file_type().is_symlink() {
        let link = fs::read_link(path)?;
        let actual = fs::canonicalize(path)
            .with_context(|| format!("Resolve build input {}", path.display()))?;
        let mut hasher = blake3::Hasher::new();
        frame(&mut hasher, link.as_os_str().as_bytes());
        frame(&mut hasher, actual.as_os_str().as_bytes());
        frame(&mut hasher, file_hash(&actual)?.as_bytes());
        (
            "symlink",
            hasher.finalize().to_hex().to_string(),
            fs::metadata(&actual)?.permissions().mode() & 0o111 != 0,
        )
    } else {
        ensure!(
            metadata.is_file(),
            "Unsupported build input {}",
            path.display()
        );
        (
            "file",
            file_hash(path)?,
            metadata.permissions().mode() & 0o111 != 0,
        )
    };
    records.insert(
        label,
        InputRecord {
            path: path.to_path_buf(),
            kind: kind.to_owned(),
            blake3: digest,
            executable,
        },
    );
    Ok(())
}

fn excluded_name(name: &OsStr, root_child: bool) -> bool {
    matches!(
        name.to_str(),
        Some(
            ".git" | ".devenv" | ".direnv" | ".tools" | ".cargo" | ".rustup" | ".cache" | ".build"
        )
    ) || root_child
        && (matches!(name.to_str(), Some("target" | "runs" | "result"))
            || name
                .to_str()
                .is_some_and(|name| name.starts_with("result-")))
}

fn is_run_directory(path: &Path) -> bool {
    (path.join("guided.json").is_file()
        && path.join("instrumentation").is_dir()
        && path.join("config.json").is_file())
        || (path.join("campaign.json").is_file() && path.join("work").is_dir())
        || (path.join("coverage.json").is_file()
            && path.join("storage.json").is_file()
            && path.join("command.json").is_file())
}

fn is_cache_directory(path: &Path) -> bool {
    let mut prefix = [0_u8; 128];
    if let Ok(mut file) = regular_file(&path.join("compiler-lab-cache-owner"))
        && file
            .read(&mut prefix)
            .is_ok_and(|count| &prefix[..count] == OWNER.as_bytes())
    {
        return true;
    }
    regular_file(&path.join("CACHEDIR.TAG"))
        .and_then(|mut file| {
            let count = file.read(&mut prefix)?;
            Ok(prefix[..count].starts_with(b"Signature: 8a477f597d28d172789f06886806bc55"))
        })
        .unwrap_or(false)
}

pub(crate) fn run_directory(out: &Path) -> &Path {
    out.parent()
        .filter(|parent| {
            out.file_name() == Some(OsStr::new("instrumentation")) && is_run_directory(parent)
        })
        .unwrap_or(out)
}

struct SourceScan<'a> {
    records: &'a mut BTreeMap<String, InputRecord>,
    excluded: &'a [PathBuf],
    active: BTreeSet<PathBuf>,
}

impl SourceScan<'_> {
    fn tree(&mut self, root: &Path, path: &Path, label: &str, exclude_state: bool) -> Result<()> {
        let actual = fs::canonicalize(path)
            .with_context(|| format!("Resolve package input {}", path.display()))?;
        if self
            .excluded
            .iter()
            .any(|excluded| actual.starts_with(excluded))
        {
            return Ok(());
        }
        let metadata = fs::metadata(&actual)?;
        if !metadata.is_dir() {
            let relative = path.strip_prefix(root)?;
            return record_file(
                self.records,
                format!("{label}/{}", relative.display()),
                path,
            );
        }
        if exclude_state && path != root && (is_run_directory(path) || is_cache_directory(path)) {
            return Ok(());
        }
        ensure!(
            self.active.insert(actual.clone()),
            "Source directory symlink cycle at {}",
            path.display()
        );
        self.records.insert(
            format!("{label}/{}/directory", path.strip_prefix(root)?.display()),
            InputRecord {
                path: path.to_path_buf(),
                kind: "directory".to_owned(),
                blake3: blake3::hash(b"directory").to_hex().to_string(),
                executable: false,
            },
        );
        if fs::symlink_metadata(path)?.file_type().is_symlink() {
            self.records.insert(
                format!(
                    "{label}/{}/directory-link",
                    path.strip_prefix(root)?.display()
                ),
                InputRecord {
                    path: path.to_path_buf(),
                    kind: "directory-link".to_owned(),
                    blake3: blake3::hash(actual.as_os_str().as_bytes())
                        .to_hex()
                        .to_string(),
                    executable: false,
                },
            );
        }
        let mut children = fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
        children.sort_by_key(|entry| entry.file_name());
        for child in children {
            if exclude_state && excluded_name(&child.file_name(), path == root) {
                continue;
            }
            self.tree(root, &child.path(), label, exclude_state)?;
        }
        self.active.remove(&actual);
        Ok(())
    }
}

fn relevant_environment(key: &str) -> bool {
    // Each Nix shell uses a new temporary path. Build commands remove it.
    if key == "NIX_BUILD_TOP" {
        return false;
    }
    [
        "CARGO",
        "RUST",
        "LLVM",
        "NIX",
        "DYLD_",
        "PKG_CONFIG",
        "CC_",
        "CXX_",
        "AR_",
        "CFLAGS_",
        "CXXFLAGS_",
        "LDFLAGS_",
        "DEP_",
        "HOST_",
        "TARGET_",
        "CMAKE_",
        "MESON_",
        "BINDGEN_",
        "LIBCLANG_",
    ]
    .iter()
    .any(|prefix| key.starts_with(prefix))
        || matches!(
            key,
            "PATH"
                | "HOME"
                | "CC"
                | "CXX"
                | "AR"
                | "AS"
                | "LD"
                | "NM"
                | "OBJCOPY"
                | "OBJDUMP"
                | "RANLIB"
                | "STRIP"
                | "CFLAGS"
                | "CXXFLAGS"
                | "CPPFLAGS"
                | "LDFLAGS"
                | "LIBRARY_PATH"
                | "LD_LIBRARY_PATH"
                | "CPATH"
                | "C_INCLUDE_PATH"
                | "CPLUS_INCLUDE_PATH"
                | "SDKROOT"
                | "DEVELOPER_DIR"
                | "MACOSX_DEPLOYMENT_TARGET"
                | "IPHONEOS_DEPLOYMENT_TARGET"
                | "SOURCE_DATE_EPOCH"
                | "IN_NIX_SHELL"
                | "stdenv"
                | "system"
                | "buildInputs"
                | "nativeBuildInputs"
                | "propagatedBuildInputs"
                | "propagatedNativeBuildInputs"
                | "target"
                | "host"
                | "build"
        )
}

fn effective_path(project: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let local = project.join(".tools/bin");
    if local.is_dir() {
        paths.push(local);
    }
    if let Some(path) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&path));
    }
    paths
}

fn resolve_program(name: &OsStr, project: &Path, paths: &[PathBuf]) -> Result<PathBuf> {
    let path = Path::new(name);
    let candidates = if path.components().count() > 1 {
        vec![if path.is_absolute() {
            path.to_path_buf()
        } else {
            project.join(path)
        }]
    } else {
        paths
            .iter()
            .map(|directory| {
                if directory.is_absolute() {
                    directory.join(path)
                } else {
                    project.join(directory).join(path)
                }
            })
            .collect()
    };
    candidates
        .into_iter()
        .find(|path| {
            fs::metadata(path).is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            })
        })
        .with_context(|| format!("Resolve build tool {}", name.to_string_lossy()))
}

fn config_files(project: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")));
    if let Some(home) = cargo_home {
        let home = if home.is_absolute() {
            home
        } else {
            project.join(home)
        };
        files.push(home.join("config.toml"));
        files.push(home.join("config"));
    }
    let mut ancestors = project.ancestors().collect::<Vec<_>>();
    ancestors.reverse();
    for directory in ancestors {
        files.push(directory.join(".cargo/config.toml"));
        files.push(directory.join(".cargo/config"));
    }
    files
}

fn configured_tools(
    value: &toml::Value,
    prefix: &str,
    base: &Path,
    tools: &mut Vec<(String, OsString)>,
) {
    if let Some(table) = value.as_table() {
        for (name, value) in table {
            let label = format!("{prefix}.{name}");
            if matches!(
                name.as_str(),
                "rustc"
                    | "rustdoc"
                    | "rustc-wrapper"
                    | "rustc-workspace-wrapper"
                    | "linker"
                    | "ar"
                    | "CC"
                    | "CXX"
                    | "AR"
                    | "LD"
                    | "RUSTC"
                    | "RUSTDOC"
                    | "RUSTC_WRAPPER"
                    | "RUSTC_WORKSPACE_WRAPPER"
            ) {
                let setting = value
                    .as_str()
                    .or_else(|| value.get("value").and_then(toml::Value::as_str));
                if let Some(program) = setting.and_then(|text| text.split_whitespace().next()) {
                    let path = Path::new(program);
                    let program = if path.components().count() > 1 && !path.is_absolute() {
                        base.join(path).into_os_string()
                    } else {
                        program.into()
                    };
                    tools.push((label.clone(), program));
                }
            }
            if name == "rustflags" {
                let flags = if let Some(array) = value.as_array() {
                    array
                        .iter()
                        .filter_map(toml::Value::as_str)
                        .collect::<Vec<_>>()
                } else {
                    value.as_str().into_iter().collect()
                };
                for flag in flags {
                    for word in flag.split_whitespace() {
                        if let Some(linker) = word
                            .strip_prefix("-Clinker=")
                            .or_else(|| word.strip_prefix("linker="))
                        {
                            tools.push((format!("{label}:linker"), linker.into()));
                        }
                    }
                }
            }
            configured_tools(value, &label, base, tools);
        }
    }
}

fn read_config(
    path: &Path,
    records: &mut BTreeMap<String, InputRecord>,
    active: &mut BTreeSet<PathBuf>,
    values: &mut Vec<(PathBuf, toml::Value)>,
) -> Result<()> {
    if !path.try_exists()? {
        records.insert(
            format!("cargo-config:{}", path.display()),
            InputRecord {
                path: path.to_path_buf(),
                kind: "absent".to_owned(),
                blake3: String::new(),
                executable: false,
            },
        );
        return Ok(());
    }
    let actual = fs::canonicalize(path)?;
    ensure!(
        active.insert(actual.clone()),
        "Cargo configuration include cycle: {}",
        path.display()
    );
    record_file(records, format!("cargo-config:{}", path.display()), path)?;
    let value: toml::Value = toml::from_str(&fs::read_to_string(path)?)
        .with_context(|| format!("Read Cargo configuration {}", path.display()))?;
    if let Some(include) = value.get("include") {
        let includes = if let Some(values) = include.as_array() {
            values.iter().collect::<Vec<_>>()
        } else {
            vec![include]
        };
        for include in includes {
            let name = include
                .as_str()
                .or_else(|| include.get("path").and_then(toml::Value::as_str))
                .context("Cargo include has no path")?;
            read_config(
                &path
                    .parent()
                    .context("Cargo configuration has no parent")?
                    .join(name),
                records,
                active,
                values,
            )?;
        }
    }
    active.remove(&actual);
    values.push((path.to_path_buf(), value));
    Ok(())
}

fn capture_command(
    command: &mut Command,
    name: &str,
    out: &Path,
    budget: &StorageBudget,
) -> Result<PathBuf> {
    let path = out.join(format!("{name}.stdout"));
    let result = run_command_to_file_with_budget(command, Duration::from_secs(120), &path, budget)?;
    write_json(&out.join(format!("{name}.json")), &result)?;
    if result.status == ProcessStatus::StorageLimit {
        return Err(crate::coverage::StorageCommandStop(result.stderr.clone()).into());
    }
    ensure!(
        result.status == ProcessStatus::Success,
        "Build input command failed: {name}\n{}",
        result.stderr
    );
    Ok(path)
}

impl InputIdentity {
    pub(crate) fn capture(
        manifest: &Path,
        out: &Path,
        cache_directory: &Path,
        budget: &StorageBudget,
        recheck: bool,
    ) -> Result<Self> {
        let project = manifest.parent().context("The manifest has no parent")?;
        let prefix = if recheck { "recheck-" } else { "" };
        let paths = effective_path(project);
        let cargo = resolve_program(OsStr::new("cargo"), project, &paths)?;
        let mut records = BTreeMap::new();
        let mut tools = vec![
            ("cargo".to_owned(), cargo.clone().into_os_string()),
            ("cargo-llvm-cov".to_owned(), "cargo-llvm-cov".into()),
        ];
        let mut config_rustc = None;
        let mut configs = Vec::new();
        for config in config_files(project) {
            read_config(&config, &mut records, &mut BTreeSet::new(), &mut configs)?;
        }
        for (config, value) in configs {
            let base = config
                .parent()
                .and_then(Path::parent)
                .context("Cargo config has no root")?;
            if let Some(rustc) = value
                .get("build")
                .and_then(|build| build.get("rustc"))
                .and_then(toml::Value::as_str)
            {
                let path = Path::new(rustc);
                config_rustc = Some(if path.components().count() > 1 && !path.is_absolute() {
                    base.join(path).into_os_string()
                } else {
                    rustc.into()
                });
            }
            configured_tools(
                &value,
                &format!("config:{}", config.display()),
                base,
                &mut tools,
            );
        }
        let rustc_name = std::env::var_os("RUSTC")
            .or_else(|| std::env::var_os("CARGO_BUILD_RUSTC"))
            .or(config_rustc)
            .unwrap_or_else(|| "rustc".into());
        let rustc = resolve_program(&rustc_name, project, &paths)?;
        tools.push(("rustc".to_owned(), rustc.clone().into_os_string()));
        let mut version = Command::new(&rustc);
        configure(&mut version, project, &out.join(".build"))?;
        version.arg("-vV");
        let version_path = capture_command(&mut version, &format!("{prefix}rustc"), out, budget)?;
        let version = fs::read_to_string(&version_path)
            .with_context(|| format!("Read the rustc version output {}", version_path.display()))?;
        let host = version
            .lines()
            .find_map(|line| line.strip_prefix("host: "))
            .context("Rustc did not report its host")?
            .to_owned();
        record_file(&mut records, "rustc-version".to_owned(), &version_path)?;
        // The path of probe output belongs to run evidence, not to build identity.
        records.get_mut("rustc-version").unwrap().path = PathBuf::from("rustc -vV");
        let mut sysroot = Command::new(&rustc);
        configure(&mut sysroot, project, &out.join(".build"))?;
        sysroot.args(["--print", "sysroot"]);
        let sysroot_path = capture_command(&mut sysroot, &format!("{prefix}sysroot"), out, budget)?;
        let sysroot = PathBuf::from(
            fs::read_to_string(&sysroot_path)
                .with_context(|| {
                    format!("Read the rustc sysroot output {}", sysroot_path.display())
                })?
                .trim(),
        );
        let sysroot = fs::canonicalize(sysroot)?;
        let llvm = sysroot.join("lib/rustlib").join(&host).join("bin");
        ensure!(
            llvm.join("llvm-cov").is_file() && llvm.join("llvm-profdata").is_file(),
            "Install llvm-tools-preview for the selected Rust toolchain"
        );
        for directory in [sysroot.join("bin"), sysroot.join("lib")] {
            SourceScan {
                records: &mut records,
                excluded: &[],
                active: BTreeSet::new(),
            }
            .tree(
                &directory,
                &directory,
                &format!("toolchain:{}", directory.display()),
                false,
            )?;
        }
        let mut cargo_version = Command::new(&cargo);
        configure(&mut cargo_version, project, &out.join(".build"))?;
        cargo_version.arg("-vV");
        let path = capture_command(
            &mut cargo_version,
            &format!("{prefix}cargo-version"),
            out,
            budget,
        )?;
        record_file(&mut records, "cargo-version".to_owned(), &path)?;
        records.get_mut("cargo-version").unwrap().path = PathBuf::from("cargo -vV");
        let mut metadata = Command::new(&cargo);
        configure(&mut metadata, project, &out.join(".build"))?;
        metadata
            .args([
                "metadata",
                "--locked",
                "--offline",
                "--format-version",
                "1",
                "--filter-platform",
                &host,
                "--manifest-path",
            ])
            .arg(manifest);
        let metadata_path = capture_command(
            &mut metadata,
            &format!("{prefix}cargo-metadata"),
            out,
            budget,
        )?;
        let mut metadata: serde_json::Value =
            serde_json::from_reader(File::open(&metadata_path).with_context(|| {
                format!(
                    "Open the Cargo package metadata {}",
                    metadata_path.display()
                )
            })?)
            .with_context(|| {
                format!(
                    "Decode the Cargo package metadata {}",
                    metadata_path.display()
                )
            })?;
        let mut excluded = vec![
            run_directory(out).to_path_buf(),
            cache_directory.to_path_buf(),
        ];
        if let Some(target) = metadata
            .get("target_directory")
            .and_then(serde_json::Value::as_str)
        {
            excluded.push(PathBuf::from(target));
        }
        for name in ["CARGO_HOME", "RUSTUP_HOME"] {
            if let Some(path) = std::env::var_os(name) {
                let path = PathBuf::from(path);
                let path = if path.is_absolute() {
                    path
                } else {
                    project.join(path)
                };
                if path.exists() {
                    excluded.push(fs::canonicalize(path)?);
                }
            }
        }
        // The metadata target directory does not form part of the build recipe.
        metadata
            .as_object_mut()
            .context("Cargo metadata is not an object")?
            .remove("target_directory");
        let metadata_bytes = serde_json::to_vec(&metadata)?;
        records.insert(
            "cargo-resolution".to_owned(),
            InputRecord {
                path: manifest.to_path_buf(),
                kind: "cargo-metadata".to_owned(),
                blake3: blake3::hash(&metadata_bytes).to_hex().to_string(),
                executable: false,
            },
        );
        let workspace = PathBuf::from(
            metadata["workspace_root"]
                .as_str()
                .context("Cargo metadata has no workspace root")?,
        );
        let packages = metadata["packages"]
            .as_array()
            .context("Cargo metadata has no package list")?;
        let mut roots = BTreeSet::from([workspace.clone(), project.to_path_buf()]);
        for package in packages {
            let package_manifest = Path::new(
                package["manifest_path"]
                    .as_str()
                    .context("Cargo package has no manifest")?,
            );
            roots.insert(
                package_manifest
                    .parent()
                    .context("Cargo package manifest has no parent")?
                    .to_path_buf(),
            );
        }
        for root in roots {
            let root = fs::canonicalize(root)?;
            // Each resolved dependency starts a new traversal, including dependencies in tool state.
            let dependency_exclusions = excluded
                .iter()
                .filter(|path| !root.starts_with(path))
                .cloned()
                .collect::<Vec<_>>();
            SourceScan {
                records: &mut records,
                excluded: &dependency_exclusions,
                active: BTreeSet::new(),
            }
            .tree(&root, &root, &format!("package:{}", root.display()), true)?;
        }
        for ancestor in project.ancestors() {
            for name in [
                "Cargo.toml",
                "Cargo.lock",
                "rust-toolchain",
                "rust-toolchain.toml",
            ] {
                let path = ancestor.join(name);
                if path.is_file() {
                    record_file(&mut records, format!("ancestor:{}", path.display()), &path)?;
                }
            }
        }
        let mut environment = BTreeMap::new();
        for (name, value) in std::env::vars_os() {
            let name = name
                .to_str()
                .context("Build environment name is not UTF-8")?;
            if !relevant_environment(name) {
                continue;
            }
            environment.insert(
                name.to_owned(),
                blake3::hash(value.as_bytes()).to_hex().to_string(),
            );
            if (name == "CARGO"
                || name == "RUSTDOC"
                || name == "LLVM_COV"
                || name == "LLVM_PROFDATA"
                || name == "LD"
                || name == "CC"
                || name == "CXX"
                || name == "AR"
                || name == "AS"
                || name == "RANLIB"
                || name.ends_with("_LINKER")
                || name.starts_with("CC_")
                || name.starts_with("CXX_")
                || name.starts_with("AR_"))
                && let Some(program) = value
                    .to_str()
                    .and_then(|text| text.split_whitespace().next())
            {
                tools.push((format!("environment:{name}"), program.into()));
            }
            if name.ends_with("RUSTFLAGS")
                && !matches!(name, "RUSTFLAGS" | "CARGO_ENCODED_RUSTFLAGS")
                && let Some(flags) = value.to_str()
            {
                for word in flags
                    .split(|character: char| character.is_whitespace() || character == '\u{1f}')
                {
                    if let Some(linker) = word
                        .strip_prefix("-Clinker=")
                        .or_else(|| word.strip_prefix("linker="))
                    {
                        tools.push((format!("environment:{name}:linker"), linker.into()));
                    }
                }
            }
        }
        #[cfg(target_vendor = "apple")]
        if let Ok(xcrun) = resolve_program(OsStr::new("xcrun"), project, &paths)
            && resolve_program(OsStr::new("cc"), project, &paths)
                .is_ok_and(|path| path.starts_with("/usr/bin"))
        {
            for name in ["clang", "clang++", "ld", "ar"] {
                let mut command = Command::new(&xcrun);
                configure(&mut command, project, &out.join(".build"))?;
                command.args(["--find", name]);
                let output =
                    capture_command(&mut command, &format!("{prefix}xcrun-{name}"), out, budget)?;
                tools.push((
                    format!("xcrun:{name}"),
                    fs::read_to_string(output)?.trim().into(),
                ));
            }
            let mut sdk = Command::new(&xcrun);
            configure(&mut sdk, project, &out.join(".build"))?;
            sdk.arg("--show-sdk-path");
            let sdk = capture_command(&mut sdk, &format!("{prefix}sdk"), out, budget)?;
            let sdk = PathBuf::from(fs::read_to_string(sdk)?.trim());
            for name in ["SDKSettings.json", "SDKSettings.plist"] {
                let path = sdk.join(name);
                if path.is_file() {
                    record_file(&mut records, format!("sdk:{}", path.display()), &path)?;
                }
            }
        }
        for name in ["cc", "c++", "ar", "ld", "rustdoc", "xcrun", "clang", "gcc"] {
            if let Ok(path) = resolve_program(OsStr::new(name), project, &paths) {
                tools.push((format!("default:{name}"), path.into_os_string()));
            }
        }
        for (label, program) in tools {
            match resolve_program(&program, project, &paths) {
                Ok(path) => record_file(&mut records, format!("tool:{label}"), &path)?,
                Err(_) if label.starts_with("config:") || label.starts_with("environment:") => {
                    records.insert(
                        format!("tool:{label}"),
                        InputRecord {
                            path: PathBuf::from("<unresolved-tool>"),
                            kind: "unresolved".to_owned(),
                            blake3: blake3::hash(program.as_bytes()).to_hex().to_string(),
                            executable: false,
                        },
                    );
                }
                Err(error) => return Err(error),
            }
        }
        record_file(
            &mut records,
            "controller-image".to_owned(),
            &std::env::current_exe()?,
        )?;
        for path in [
            Path::new("/etc/os-release"),
            Path::new("/System/Library/CoreServices/SystemVersion.plist"),
        ] {
            if path.is_file() {
                record_file(&mut records, format!("system:{}", path.display()), path)?;
            }
        }
        let mut hasher = blake3::Hasher::new();
        frame(&mut hasher, RECIPE.as_bytes());
        frame(&mut hasher, manifest.as_os_str().as_bytes());
        frame(&mut hasher, host.as_bytes());
        frame(&mut hasher, &(records.len() as u64).to_le_bytes());
        for (label, record) in &records {
            frame(&mut hasher, label.as_bytes());
            frame(&mut hasher, record.path.as_os_str().as_bytes());
            frame(&mut hasher, record.kind.as_bytes());
            frame(&mut hasher, record.blake3.as_bytes());
            frame(&mut hasher, &[u8::from(record.executable)]);
        }
        frame(&mut hasher, &(environment.len() as u64).to_le_bytes());
        for (name, digest) in &environment {
            frame(&mut hasher, name.as_bytes());
            frame(&mut hasher, digest.as_bytes());
        }
        let identity = Self {
            key: hasher.finalize().to_hex().to_string(),
            host,
            cargo,
            records,
            environment,
        };
        if recheck {
            write_json(
                &out.join("build-input-recheck.json"),
                &serde_json::json!({ "key": &identity.key }),
            )?;
        } else {
            write_json(&out.join("build-inputs.json"), &identity)?;
        }
        budget.check()?;
        Ok(identity)
    }
}

/// The normal cache path uses this zero-sized observer.
struct NoProbe;

impl CacheProbe for NoProbe {
    const ENABLED: bool = false;
    #[inline(always)]
    fn observe(&self, _: CacheEvent, _: &Path) -> Result<()> {
        Ok(())
    }
}

struct Lock(File);

impl Lock {
    fn acquire(path: &Path) -> Result<Self> {
        Self::acquire_observed(path, CacheEvent::GlobalBlocked, &NoProbe)
    }

    fn acquire_observed<P: CacheProbe>(
        path: &Path,
        blocked: CacheEvent,
        probe: &P,
    ) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?;
        ensure!(
            file.metadata()?.is_file(),
            "Cache lock is not a regular file"
        );
        if P::ENABLED {
            loop {
                if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                    return Ok(Self(file));
                }
                let error = std::io::Error::last_os_error();
                if error.kind() == std::io::ErrorKind::WouldBlock {
                    probe.observe(blocked, path)?;
                } else if error.kind() != std::io::ErrorKind::Interrupted {
                    return Err(error).context("Probe instrumented build cache lock");
                }
            }
        }
        loop {
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Ok(Self(file));
            }
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(error).context("Lock instrumented build cache");
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

#[derive(Serialize, Deserialize)]
struct Entry {
    version: u32,
    key: String,
    artifacts: BTreeMap<String, String>,
}

pub(crate) struct CachedBuild {
    pub binary: PathBuf,
    pub mapping: CoverageMap,
    pub install_ns: u64,
    pub mapping_ns: u64,
}

pub(crate) struct BuildCache {
    root: PathBuf,
    key: String,
    settings: CacheSettings,
    _key_lock: Lock,
}

fn path_present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("Read cache path {}", path.display())),
    }
}

fn plain_directory(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "Cache path is not a plain directory: {}",
        path.display()
    );
    Ok(())
}

fn owned_entry(path: &Path) -> bool {
    plain_directory(path).is_ok()
        && regular_file(&path.join("owner"))
            .and_then(|mut file| {
                let mut text = String::new();
                file.read_to_string(&mut text)?;
                Ok(text == OWNER)
            })
            .unwrap_or(false)
}

fn sync_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn copy_regular(source: &Path, destination: &Path, created: impl FnOnce()) -> Result<()> {
    let mut input = regular_file(source)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(destination)?;
    created();
    std::io::copy(&mut input, &mut output)?;
    output.set_permissions(input.metadata()?.permissions())?;
    output.sync_all()?;
    Ok(())
}

impl BuildCache {
    pub(crate) fn directory(settings: &CacheSettings, project: &Path) -> Result<PathBuf> {
        let directory = settings
            .directory
            .clone()
            .unwrap_or_else(|| project.join(".devenv/state/coverage-cache"));
        fs::create_dir_all(&directory).with_context(|| {
            format!(
                "Create the instrumented build cache at {}",
                directory.display()
            )
        })?;
        plain_directory(&directory)?;
        let directory = fs::canonicalize(&directory).with_context(|| {
            format!(
                "Resolve the instrumented build cache at {}",
                directory.display()
            )
        })?;
        let _global = Lock::acquire(&directory.join("global.lock"))?;
        let marker = directory.join("compiler-lab-cache-owner");
        if !marker.try_exists()? {
            sync_write(&marker, OWNER.as_bytes())?;
            File::open(&directory)?.sync_all()?;
        }
        let mut owner = String::new();
        regular_file(&marker)?.read_to_string(&mut owner)?;
        ensure!(owner == OWNER, "The cache owner marker differs");
        Ok(directory)
    }

    pub(crate) fn open(root: &Path, key: &str, settings: &CacheSettings) -> Result<Self> {
        Self::open_observed(root, key, settings, &NoProbe)
    }

    pub(crate) fn open_observed<P: CacheProbe>(
        root: &Path,
        key: &str,
        settings: &CacheSettings,
        probe: &P,
    ) -> Result<Self> {
        ensure!(
            key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "Invalid build cache key"
        );
        ensure!(
            settings.max_bytes > 0,
            "Maximum cache bytes must exceed zero"
        );
        plain_directory(root)?;
        let global =
            Lock::acquire_observed(&root.join("global.lock"), CacheEvent::GlobalBlocked, probe)?;
        for directory in [root.join("entries"), root.join("locks")] {
            match fs::create_dir(&directory) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    plain_directory(&directory)?
                }
                Err(error) => return Err(error.into()),
            }
        }
        drop(global);
        let key_lock = Lock::acquire_observed(
            &root.join("locks").join(format!("{key}.lock")),
            CacheEvent::KeyBlocked,
            probe,
        )?;
        Ok(Self {
            root: root.to_path_buf(),
            key: key.to_owned(),
            settings: settings.clone(),
            _key_lock: key_lock,
        })
    }

    pub(crate) fn report(&self) -> CacheReport {
        CacheReport {
            key: self.key.clone(),
            status: "miss".to_owned(),
            directory: self.root.clone(),
            binary_blake3: String::new(),
            publication: "not_attempted".to_owned(),
            corruption: None,
        }
    }

    #[cfg(test)]
    fn global_lock(&self) -> Result<Lock> {
        Lock::acquire(&self.root.join("global.lock"))
    }

    fn entries(&self) -> PathBuf {
        self.root.join("entries")
    }

    fn validate(&self, directory: &Path) -> Result<(Entry, CoverageMap, u64)> {
        ensure!(
            owned_entry(directory),
            "Cache entry has no valid owner marker"
        );
        let mut bytes = Vec::new();
        regular_file(&directory.join("entry.json"))?.read_to_end(&mut bytes)?;
        let mut seal = String::new();
        regular_file(&directory.join("seal.blake3"))?.read_to_string(&mut seal)?;
        ensure!(
            seal == blake3::hash(&bytes).to_hex().as_str(),
            "Cache entry seal differs"
        );
        let entry: Entry = serde_json::from_slice(&bytes)?;
        ensure!(
            entry.version == 1 && entry.key == self.key,
            "Cache entry identity differs"
        );
        let expected = [BINARY, MAPPING, "build.json", "build-inputs.json"];
        ensure!(
            entry.artifacts.len() == expected.len(),
            "Cache artifact list differs"
        );
        for name in expected {
            let digest = entry
                .artifacts
                .get(name)
                .context("Cache artifact is absent")?;
            ensure!(
                file_hash(&directory.join(name))? == *digest,
                "Cache artifact integrity differs: {name}"
            );
        }
        let mode = regular_file(&directory.join(BINARY))?
            .metadata()?
            .permissions()
            .mode();
        ensure!(
            mode & 0o111 != 0 && mode & 0o6000 == 0,
            "Cache executable permissions differ"
        );
        let inputs: InputIdentity =
            serde_json::from_reader(regular_file(&directory.join("build-inputs.json"))?)?;
        ensure!(inputs.key == self.key, "Cache input provenance differs");
        let mapping_start = Instant::now();
        let mapping = CoverageMap::read(&directory.join(MAPPING))?;
        ensure!(
            mapping.binary_hash() == entry.artifacts[BINARY],
            "Cache mapping and executable differ"
        );
        Ok((entry, mapping, elapsed_ns(mapping_start)))
    }

    pub(crate) fn lookup(
        &self,
        out: &Path,
        budget: &StorageBudget,
        report: &mut CacheReport,
        filters: &[&str],
    ) -> Result<Option<CachedBuild>> {
        self.lookup_observed(out, budget, report, &NoProbe, filters)
    }

    pub(crate) fn lookup_observed<P: CacheProbe>(
        &self,
        out: &Path,
        budget: &StorageBudget,
        report: &mut CacheReport,
        probe: &P,
        filters: &[&str],
    ) -> Result<Option<CachedBuild>> {
        let _global = Lock::acquire_observed(
            &self.root.join("global.lock"),
            CacheEvent::GlobalBlocked,
            probe,
        )?;
        self.clean_incomplete_observed(probe)?;
        self.reserve_observed(0, None, probe)?;
        let directory = self.entries().join(&self.key);
        if !path_present(&directory)? {
            return Ok(None);
        }
        let (entry, mapping, mapping_ns) = match self.validate(&directory) {
            Ok(valid) => valid,
            Err(error) => {
                report.status = "corrupt".to_owned();
                report.corruption = Some(format!("{error:#}"));
                if owned_entry(&directory) {
                    remove_owned_tree(&self.root, &directory)?;
                } else {
                    report.publication = "unowned_entry_skipped".to_owned();
                }
                return Ok(None);
            }
        };
        // The source set is part of the reused artifact identity.
        if mapping.filename_filters() != filters {
            report.status = "corrupt".to_owned();
            report.corruption = Some(format!(
                "Cache mapping filters {:?} do not match {filters:?}",
                mapping.filename_filters()
            ));
            if owned_entry(&directory) {
                remove_owned_tree(&self.root, &directory)?;
            } else {
                report.publication = "unowned_entry_skipped".to_owned();
            }
            return Ok(None);
        }
        probe.observe(CacheEvent::CopyValidated, &directory)?;
        let install_start = Instant::now();
        let binary = out.join(format!(
            "compiler-lab-instrumented{}",
            std::env::consts::EXE_SUFFIX
        ));
        let mapping_path = out.join(format!(
            "coverage-map-{}-v{}.bin",
            mapping.binary_hash(),
            mapping.profile_version()
        ));
        let mut created = [false; 3];
        let copied = (|| -> Result<()> {
            copy_regular(&directory.join(BINARY), &binary, || created[0] = true)?;
            probe.observe(CacheEvent::BinaryCopied, &binary)?;
            copy_regular(&directory.join(MAPPING), &mapping_path, || {
                created[1] = true
            })?;
            copy_regular(
                &directory.join("build.json"),
                &out.join("build-cached.json"),
                || created[2] = true,
            )?;
            ensure!(
                file_hash(&binary)? == entry.artifacts[BINARY],
                "Installed cache executable integrity differs"
            );
            ensure!(
                file_hash(&mapping_path)? == entry.artifacts[MAPPING],
                "Installed cache mapping integrity differs"
            );
            budget.check()?;
            Ok(())
        })();
        if let Err(error) = copied {
            for (path, created) in [&binary, &mapping_path, &out.join("build-cached.json")]
                .into_iter()
                .zip(created)
            {
                if created {
                    budget.remove_file(path)?;
                }
            }
            return Err(error);
        }
        // The small access record controls eviction without a write to sealed artifacts.
        let access = OpenOptions::new()
            .write(true)
            .truncate(true)
            .create(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(directory.join("access"))?;
        ensure!(
            access.metadata()?.is_file(),
            "Cache access record is not a regular file"
        );
        report.status = "hit".to_owned();
        report.publication = "reused".to_owned();
        report.binary_blake3 = entry.artifacts[BINARY].clone();
        Ok(Some(CachedBuild {
            binary,
            mapping,
            install_ns: elapsed_ns(install_start),
            mapping_ns,
        }))
    }

    #[cfg(test)]
    fn clean_incomplete(&self) -> Result<()> {
        self.clean_incomplete_observed(&NoProbe)
    }

    fn clean_incomplete_observed<P: CacheProbe>(&self, probe: &P) -> Result<()> {
        for child in fs::read_dir(self.entries())? {
            let child = child?;
            if child.file_name().to_string_lossy().starts_with(".install-")
                && owned_entry(&child.path())
            {
                remove_owned_tree(&self.root, &child.path())?;
                if P::ENABLED {
                    probe.observe(CacheEvent::Recovered, &child.path())?;
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    fn reserve(&self, incoming: u64, protected: Option<&Path>) -> Result<bool> {
        self.reserve_observed(incoming, protected, &NoProbe)
    }

    fn reserve_observed<P: CacheProbe>(
        &self,
        incoming: u64,
        protected: Option<&Path>,
        probe: &P,
    ) -> Result<bool> {
        let budget = StorageBudget::new(
            &self.root,
            StorageLimits {
                max_bytes: self.settings.max_bytes,
                min_free_bytes: self.settings.min_free_bytes,
            },
        )?;
        let mut candidates = Vec::new();
        for child in fs::read_dir(self.entries())? {
            let child = child?;
            if protected.is_some_and(|protected| child.path() == protected)
                || !owned_entry(&child.path())
            {
                continue;
            }
            let name = child.file_name();
            let name = name.to_string_lossy();
            if name.len() != 64 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                continue;
            }
            let modified = fs::symlink_metadata(child.path().join("access"))
                .and_then(|metadata| metadata.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            candidates.push((modified, child.path()));
        }
        candidates.sort();
        let mut candidates = candidates.into_iter();
        loop {
            let usage = budget.usage()?;
            if usage.used_bytes.saturating_add(incoming) <= self.settings.max_bytes
                && usage.free_bytes >= self.settings.min_free_bytes.saturating_add(incoming)
            {
                return Ok(true);
            }
            let Some((_, directory)) = candidates.next() else {
                return Ok(false);
            };
            remove_owned_tree(&self.root, &directory)?;
            probe.observe(CacheEvent::Evicted, &directory)?;
        }
    }

    pub(crate) fn publish(
        &self,
        out: &Path,
        binary: &Path,
        mapping: &Path,
        report: &mut CacheReport,
    ) -> Result<()> {
        self.publish_observed(out, binary, mapping, report, &NoProbe)
    }

    pub(crate) fn publish_observed<P: CacheProbe>(
        &self,
        out: &Path,
        binary: &Path,
        mapping: &Path,
        report: &mut CacheReport,
        probe: &P,
    ) -> Result<()> {
        let _global = Lock::acquire_observed(
            &self.root.join("global.lock"),
            CacheEvent::GlobalBlocked,
            probe,
        )?;
        if report.publication == "unowned_entry_skipped" {
            report.binary_blake3 = file_hash(binary)?;
            return Ok(());
        }
        let sources = [
            (BINARY, binary.to_path_buf()),
            (MAPPING, mapping.to_path_buf()),
            ("build.json", out.join("build.json")),
            ("build-inputs.json", out.join("build-inputs.json")),
        ];
        let mut artifacts = BTreeMap::new();
        let mut incoming = 0_u64;
        for (name, source) in &sources {
            incoming = incoming
                .checked_add(regular_file(source)?.metadata()?.len())
                .context("Cache entry size overflow")?;
            artifacts.insert((*name).to_owned(), file_hash(source)?);
        }
        report.binary_blake3 = artifacts[BINARY].clone();
        let entry = Entry {
            version: 1,
            key: self.key.clone(),
            artifacts,
        };
        let bytes = serde_json::to_vec_pretty(&entry)?;
        incoming = incoming
            .saturating_add(bytes.len() as u64)
            .saturating_add(OWNER.len() as u64)
            .saturating_add(64);
        if !self.reserve_observed(incoming, None, probe)? {
            report.publication = "quota_skipped".to_owned();
            return Ok(());
        }
        let temporary = self.entries().join(format!(
            ".install-{}-{}",
            std::process::id(),
            INSTALL_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&temporary)?;
        let result = (|| -> Result<bool> {
            sync_write(&temporary.join("owner"), OWNER.as_bytes())?;
            for (name, source) in &sources {
                copy_regular(source, &temporary.join(name), || {})?;
            }
            probe.observe(CacheEvent::TemporaryWritten, &temporary)?;
            sync_write(&temporary.join("entry.json"), &bytes)?;
            sync_write(
                &temporary.join("seal.blake3"),
                blake3::hash(&bytes).to_hex().as_bytes(),
            )?;
            sync_write(&temporary.join("access"), &[])?;
            self.validate(&temporary)?;
            probe.observe(CacheEvent::Sealed, &temporary)?;
            if !self.reserve_observed(0, Some(&temporary), probe)? {
                return Ok(false);
            }
            File::open(&temporary)?.sync_all()?;
            let destination = self.entries().join(&self.key);
            ensure!(
                !path_present(&destination)?,
                "Cache entry exists during publication"
            );
            fs::rename(&temporary, &destination)?;
            File::open(self.entries())?.sync_all()?;
            probe.observe(CacheEvent::Published, &destination)?;
            Ok(true)
        })();
        if !matches!(result, Ok(true)) {
            remove_owned_tree(&self.root, &temporary)?;
        }
        report.publication = if result? {
            "published"
        } else {
            "quota_skipped"
        }
        .to_owned();
        Ok(())
    }
}

// These synthetic inputs test the real cache protocol, not compiler output.
const FIXTURE_FILTER: &[&str] = &["native-cache-fixture"];

fn protocol_fixture(out: &Path) -> Result<(PathBuf, PathBuf)> {
    fs::create_dir_all(out)?;
    let binary = out.join(BINARY);
    fs::write(&binary, b"#!/bin/sh\nexit 0\n")?;
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700))?;
    let binary_hash = file_hash(&binary)?;
    let includes = FIXTURE_FILTER;
    #[derive(Serialize)]
    struct Function {
        name: u64,
        hash: u64,
        counters: usize,
    }
    #[derive(Serialize)]
    struct MappingEntry {
        file: usize,
        location: (u32, u32),
        alternatives: [usize; 1],
    }
    let functions = [Function {
        name: 1,
        hash: 2,
        counters: 1,
    }];
    let nodes = serde_json::json!(["Zero", { "Counter": { "function": 0, "index": 0 } }]);
    let files = serde_json::json!(["/native-cache-fixture.rs"]);
    let entries = [MappingEntry {
        file: 0,
        location: (1, 1),
        alternatives: [1],
    }];
    let empty = serde_json::json!([]);
    let payload = serde_json::to_vec(&(
        &binary_hash,
        includes,
        11u64,
        &functions,
        &nodes,
        &files,
        &entries,
        &empty,
    ))?;
    let mut hash = blake3::Hasher::new();
    hash.update(b"CLCMAP04");
    hash.update(&payload);
    let mapping: CoverageMap = serde_json::from_value(serde_json::json!({
        "binary_hash": binary_hash, "includes": includes, "profile_version": 11,
        "functions": functions, "nodes": nodes, "files": files, "entries": entries, "dynamic_files": [],
        "identity": *hash.finalize().as_bytes(),
    }))?;
    let mapping_path = out.join(MAPPING);
    mapping.write(&mapping_path)?;
    fs::write(out.join("build.json"), b"{\"native_cache_fixture\":true}\n")?;
    fs::write(
        out.join("build-inputs.json"),
        serde_json::to_vec(&serde_json::json!({
            "key": "a".repeat(64), "host": "native-cache-fixture", "cargo": "unused", "records": {}, "environment": {},
        }))?,
    )?;
    Ok((binary, mapping_path))
}

pub(crate) fn run_protocol_actor(
    request: compiler_lab::validation::cache_protocol::NativeActorRequest,
) -> Result<bool> {
    use compiler_lab::validation::cache_protocol::{NativeActorGate, NativeActorRole};
    let gate = NativeActorGate::connect(&request.control)?;
    let directory = request
        .out
        .parent()
        .context("The native actor has no directory")?;
    fs::create_dir_all(directory)?;
    let eviction = matches!(request.role, NativeActorRole::Evict);
    let key = if eviction { "b" } else { "a" }.repeat(64);
    let settings = CacheSettings {
        directory: Some(request.root.clone()),
        max_bytes: if eviction { 1 } else { 16 * 1024 * 1024 },
        min_free_bytes: 0,
    };
    let budget = StorageBudget::new(
        directory,
        StorageLimits {
            max_bytes: 16 * 1024 * 1024,
            min_free_bytes: 0,
        },
    )?;
    let cache = BuildCache::open_observed(&request.root, &key, &settings, &gate)?;
    gate.ready(directory)?;
    let mut report = cache.report();
    let mut identities = None;
    match request.role {
        NativeActorRole::Publish | NativeActorRole::Recover => {
            if matches!(request.role, NativeActorRole::Recover) {
                ensure!(
                    cache
                        .lookup_observed(directory, &budget, &mut report, &gate, FIXTURE_FILTER)?
                        .is_none(),
                    "Recovery observed an unpublished entry"
                );
            }
            let source = request
                .root
                .parent()
                .context("The native cache has no parent")?
                .join("fixture");
            let (binary, mapping) = protocol_fixture(&source)?;
            cache.publish_observed(&source, &binary, &mapping, &mut report, &gate)?;
            ensure!(
                report.publication == "published",
                "The native publication did not complete"
            );
        }
        NativeActorRole::Copy => {
            let copied = cache
                .lookup_observed(directory, &budget, &mut report, &gate, FIXTURE_FILTER)?
                .context("The native reader did not obtain the sealed entry")?;
            copied.mapping.verify_binary(&copied.binary)?;
            let binary_hash = file_hash(&copied.binary)?;
            ensure!(
                binary_hash == copied.mapping.binary_hash(),
                "The copied identities differ"
            );
            identities = Some((binary_hash, copied.mapping.binary_hash().into()));
        }
        NativeActorRole::Evict => {
            ensure!(
                cache
                    .lookup_observed(directory, &budget, &mut report, &gate, FIXTURE_FILTER)?
                    .is_none(),
                "The eviction actor obtained an unexpected entry"
            );
            ensure!(
                !request
                    .root
                    .join("entries")
                    .join("a".repeat(64))
                    .try_exists()?,
                "The native eviction did not remove the entry"
            );
        }
    }
    drop(cache);
    gate.finish(&request.out, request.role, report.publication, identities)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn settings(directory: &Path, max_bytes: u64) -> CacheSettings {
        CacheSettings {
            directory: Some(directory.to_path_buf()),
            max_bytes,
            min_free_bytes: 0,
        }
    }

    fn scan(root: &Path) -> BTreeMap<String, InputRecord> {
        let mut records = BTreeMap::new();
        SourceScan {
            records: &mut records,
            excluded: &[],
            active: BTreeSet::new(),
        }
        .tree(root, root, "package", true)
        .unwrap();
        records
    }

    #[test]
    fn included_cargo_config_and_selected_tool_content_change_identity() {
        let temporary = tempfile::tempdir().unwrap();
        let config = temporary.path().join("config.toml");
        let included = temporary.path().join("included.toml");
        fs::write(&config, "include = 'included.toml'\n").unwrap();
        fs::write(&included, "[build]\nrustflags = ['-Copt-level=1']\n").unwrap();
        let mut before = BTreeMap::new();
        read_config(&config, &mut before, &mut BTreeSet::new(), &mut Vec::new()).unwrap();
        fs::write(&included, "[build]\nrustflags = ['-Copt-level=2']\n").unwrap();
        let mut after = BTreeMap::new();
        read_config(&config, &mut after, &mut BTreeSet::new(), &mut Vec::new()).unwrap();
        assert_ne!(
            serde_json::to_vec(&before).unwrap(),
            serde_json::to_vec(&after).unwrap()
        );
        let tool = temporary.path().join("selected-linker");
        fs::write(&tool, [1_u8, 2, 3]).unwrap();
        record_file(&mut before, "tool".to_owned(), &tool).unwrap();
        fs::write(&tool, [1_u8, 2, 4]).unwrap();
        record_file(&mut after, "tool".to_owned(), &tool).unwrap();
        assert_ne!(before["tool"].blake3, after["tool"].blake3);
    }

    #[test]
    fn package_content_changes_but_generated_state_does_not_change_identity() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        fs::create_dir_all(root.join("src/target")).unwrap();
        fs::write(
            root.join("src/target/native.rs"),
            b"pub const TARGET: u8 = 1;",
        )
        .unwrap();
        fs::write(root.join("Cargo.toml"), b"[package]\nname = 'fixture'\n").unwrap();
        let before = serde_json::to_vec(&scan(root)).unwrap();
        for directory in ["target", "runs", ".devenv", ".tools", ".git"] {
            fs::create_dir(root.join(directory)).unwrap();
            fs::write(
                root.join(directory).join("generated"),
                b"not a package input",
            )
            .unwrap();
        }
        let archived = root.join("custom-campaign");
        fs::create_dir(&archived).unwrap();
        fs::create_dir(archived.join("instrumentation")).unwrap();
        fs::write(archived.join("guided.json"), b"{}").unwrap();
        fs::write(archived.join("config.json"), b"{}").unwrap();
        assert_eq!(run_directory(&archived.join("instrumentation")), archived);
        let cache_directory = root.join("custom-build-cache");
        BuildCache::directory(&settings(&cache_directory, 1024), root).unwrap();
        let old_target = root.join("custom-target");
        fs::create_dir(&old_target).unwrap();
        fs::write(
            old_target.join("CACHEDIR.TAG"),
            b"Signature: 8a477f597d28d172789f06886806bc55\n",
        )
        .unwrap();
        assert_eq!(before, serde_json::to_vec(&scan(root)).unwrap());
        fs::write(
            root.join("src/target/native.rs"),
            b"pub const TARGET: u8 = 2;",
        )
        .unwrap();
        assert_ne!(before, serde_json::to_vec(&scan(root)).unwrap());
        let dependency = root.join(".tools/dependency");
        fs::create_dir(&dependency).unwrap();
        fs::write(dependency.join("lib.rs"), b"pub const DEPENDENCY: u8 = 1;").unwrap();
        let dependency_before = serde_json::to_vec(&scan(&dependency)).unwrap();
        fs::write(dependency.join("lib.rs"), b"pub const DEPENDENCY: u8 = 2;").unwrap();
        assert_ne!(
            dependency_before,
            serde_json::to_vec(&scan(&dependency)).unwrap()
        );
    }

    #[test]
    fn corrupt_entry_causes_a_rebuild_without_an_executable_install() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("cache");
        fs::create_dir(&root).unwrap();
        let key = "a".repeat(64);
        let cache = BuildCache::open(&root, &key, &settings(&root, 1024 * 1024)).unwrap();
        let entry = root.join("entries").join(&key);
        fs::create_dir(&entry).unwrap();
        fs::write(entry.join("owner"), OWNER).unwrap();
        fs::write(entry.join("entry.json"), b"corrupt").unwrap();
        let out = temporary.path().join("run");
        fs::create_dir(&out).unwrap();
        let budget = StorageBudget::new(
            &out,
            StorageLimits {
                max_bytes: 1024 * 1024,
                min_free_bytes: 0,
            },
        )
        .unwrap();
        let mut report = cache.report();
        assert!(
            cache
                .lookup(&out, &budget, &mut report, FIXTURE_FILTER)
                .unwrap()
                .is_none()
        );
        assert_eq!(report.status, "corrupt");
        assert!(!entry.exists());
        assert!(!out.join(BINARY).exists());
        symlink(temporary.path().join("absent-external-entry"), &entry).unwrap();
        let mut linked_report = cache.report();
        assert!(
            cache
                .lookup(&out, &budget, &mut linked_report, FIXTURE_FILTER)
                .unwrap()
                .is_none()
        );
        assert_eq!(linked_report.status, "corrupt");
        assert_eq!(linked_report.publication, "unowned_entry_skipped");
        assert!(entry.is_symlink());
        assert!(!out.join(BINARY).exists());
    }

    #[test]
    fn quota_removes_only_owned_entries_and_preserves_run_copies() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("cache");
        fs::create_dir(&root).unwrap();
        let key = "b".repeat(64);
        let cache = BuildCache::open(&root, &key, &settings(&root, 64)).unwrap();
        let entry = root.join("entries").join("c".repeat(64));
        fs::create_dir(&entry).unwrap();
        fs::write(entry.join("owner"), OWNER).unwrap();
        fs::write(entry.join("binary"), [7_u8; 256]).unwrap();
        let archived = temporary.path().join("archived-binary");
        fs::copy(entry.join("binary"), &archived).unwrap();
        let evidence_hash = file_hash(&archived).unwrap();
        let external = temporary.path().join("external");
        fs::create_dir(&external).unwrap();
        fs::write(external.join("evidence"), b"preserve").unwrap();
        symlink(&external, root.join("entries").join("d".repeat(64))).unwrap();
        let unowned = root.join("entries").join("e".repeat(64));
        fs::create_dir(&unowned).unwrap();
        fs::write(unowned.join("evidence"), b"preserve").unwrap();
        let _global = cache.global_lock().unwrap();
        assert!(cache.reserve(0, None).unwrap());
        assert!(!entry.exists());
        assert_eq!(file_hash(&archived).unwrap(), evidence_hash);
        assert_eq!(fs::read(external.join("evidence")).unwrap(), b"preserve");
        assert_eq!(fs::read(unowned.join("evidence")).unwrap(), b"preserve");
        assert!(!cache.reserve(65, None).unwrap());
    }

    #[test]
    fn incomplete_cleanup_does_not_follow_directory_links() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("cache");
        fs::create_dir(&root).unwrap();
        let cache = BuildCache::open(&root, &"f".repeat(64), &settings(&root, 1024)).unwrap();
        let incomplete = root.join("entries/.install-interrupted");
        fs::create_dir(&incomplete).unwrap();
        fs::write(incomplete.join("owner"), OWNER).unwrap();
        let external = temporary.path().join("external");
        fs::create_dir(&external).unwrap();
        fs::write(external.join("owner"), OWNER).unwrap();
        fs::write(external.join("evidence"), b"preserve").unwrap();
        symlink(&external, incomplete.join("link")).unwrap();
        symlink(&external, root.join("entries/.install-link")).unwrap();
        let _global = cache.global_lock().unwrap();
        cache.clean_incomplete().unwrap();
        assert!(!incomplete.exists());
        assert_eq!(fs::read(external.join("evidence")).unwrap(), b"preserve");
        assert!(root.join("entries/.install-link").is_symlink());
    }

    #[test]
    fn key_lock_serializes_publishers() {
        struct Blocked(std::sync::mpsc::Sender<()>);
        impl CacheProbe for Blocked {
            fn observe(&self, event: CacheEvent, _: &Path) -> Result<()> {
                if event == CacheEvent::KeyBlocked {
                    self.0.send(())?;
                }
                Ok(())
            }
        }
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().to_path_buf();
        let key = "1".repeat(64);
        let configuration = settings(&root, 1024);
        let first = BuildCache::open(&root, &key, &configuration).unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let second = std::thread::spawn(move || {
            let cache =
                BuildCache::open_observed(&root, &key, &configuration, &Blocked(entered_tx))
                    .unwrap();
            locked_tx.send(()).unwrap();
            drop(cache);
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(first);
        locked_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        second.join().unwrap();
    }
    #[test]
    fn publication_and_lookup_bind_the_copied_binary_to_its_mapping() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("cache");
        fs::create_dir(&root).unwrap();
        let source = temporary.path().join("fixture");
        let (binary, mapping) = protocol_fixture(&source).unwrap();
        let cache =
            BuildCache::open(&root, &"a".repeat(64), &settings(&root, 1024 * 1024)).unwrap();
        let mut report = cache.report();
        cache
            .publish(&source, &binary, &mapping, &mut report)
            .unwrap();
        assert_eq!(report.publication, "published");
        let out = temporary.path().join("copy");
        fs::create_dir(&out).unwrap();
        let budget = StorageBudget::new(
            &out,
            StorageLimits {
                max_bytes: 1024 * 1024,
                min_free_bytes: 0,
            },
        )
        .unwrap();
        let copied = cache
            .lookup(&out, &budget, &mut cache.report(), FIXTURE_FILTER)
            .unwrap()
            .unwrap();
        copied.mapping.verify_binary(&copied.binary).unwrap();
        assert_eq!(
            file_hash(&copied.binary).unwrap(),
            copied.mapping.binary_hash()
        );
    }

    #[test]
    fn a_mapping_filter_mismatch_removes_the_entry_without_an_install() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("cache");
        fs::create_dir(&root).unwrap();
        let source = temporary.path().join("fixture");
        let (binary, mapping) = protocol_fixture(&source).unwrap();
        let cache =
            BuildCache::open(&root, &"a".repeat(64), &settings(&root, 1024 * 1024)).unwrap();
        cache
            .publish(&source, &binary, &mapping, &mut cache.report())
            .unwrap();
        let out = temporary.path().join("copy");
        fs::create_dir(&out).unwrap();
        let budget = StorageBudget::new(
            &out,
            StorageLimits {
                max_bytes: 1024 * 1024,
                min_free_bytes: 0,
            },
        )
        .unwrap();
        let mut report = cache.report();
        assert!(
            cache
                .lookup(&out, &budget, &mut report, &["/cranelift-codegen-0.137.0/"])
                .unwrap()
                .is_none()
        );
        assert_eq!(report.status, "corrupt");
        assert!(report.corruption.unwrap().contains("do not match"));
        assert!(!root.join("entries").join("a".repeat(64)).exists());
        assert!(!out.join(BINARY).exists());
    }

    #[test]
    fn a_copy_error_removes_only_files_created_by_that_attempt() {
        struct FailAfterBinary;
        impl CacheProbe for FailAfterBinary {
            fn observe(&self, event: CacheEvent, _: &Path) -> Result<()> {
                ensure!(event != CacheEvent::BinaryCopied, "Deliberate copy failure");
                Ok(())
            }
        }
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("cache");
        fs::create_dir(&root).unwrap();
        let source = temporary.path().join("fixture");
        let (binary, mapping) = protocol_fixture(&source).unwrap();
        let cache =
            BuildCache::open(&root, &"a".repeat(64), &settings(&root, 1024 * 1024)).unwrap();
        cache
            .publish(&source, &binary, &mapping, &mut cache.report())
            .unwrap();
        let out = temporary.path().join("copy");
        fs::create_dir(&out).unwrap();
        let budget = StorageBudget::new(
            &out,
            StorageLimits {
                max_bytes: 1024 * 1024,
                min_free_bytes: 0,
            },
        )
        .unwrap();
        assert!(
            cache
                .lookup_observed(
                    &out,
                    &budget,
                    &mut cache.report(),
                    &FailAfterBinary,
                    FIXTURE_FILTER
                )
                .is_err()
        );
        assert!(fs::read_dir(&out).unwrap().next().is_none());
        assert!(root.join("entries").join("a".repeat(64)).is_dir());
        let retained = out.join(BINARY);
        fs::write(&retained, b"retained executable").unwrap();
        assert!(
            cache
                .lookup(&out, &budget, &mut cache.report(), FIXTURE_FILTER)
                .is_err()
        );
        assert_eq!(fs::read(&retained).unwrap(), b"retained executable");
    }
}
