//! Real `rustc --emit=mir` exporter producing Vein's native MIR JSON schema
//! (`vein-core::extract::mir_bridge::parse_mir_json`, `schema_version = 1`).

use super::{Outcome, Session, process_passed, sentence};
use crate::process::ProcessOutput;
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Schema version matching `vein-core::extract::mir_bridge::MIR_BRIDGE_SCHEMA_VERSION`.
pub const MIR_BRIDGE_SCHEMA_VERSION: u32 = 1;

/// Pure summary of one MIR function matching `vein-core::extract::mir_bridge::MirFunctionSummary`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MirFunctionSummary {
    pub repo: String,
    pub crate_name: String,
    pub symbol: String,
    pub path: String,
    pub line: usize,
    pub param_types: Vec<String>,
    pub return_type: String,
    pub is_pure: bool,
    pub has_mut_ref: bool,
    pub normalized_mir_ops: Vec<String>,
    pub resolved_adt_fields: BTreeMap<String, Vec<(String, String)>>,
}

/// Top-level JSON wrapper accepted directly by `vein-core::extract::mir_bridge::parse_mir_json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MirExportPayload {
    pub schema_version: u32,
    pub functions: Vec<MirFunctionSummary>,
}

/// Result of running `--emit-mir` inside a validation session.
#[derive(Debug, Clone, Serialize)]
pub struct MirExportOutcome {
    pub outcome: Outcome,
    pub passed: bool,
    pub source_path: PathBuf,
    pub mir_json_path: PathBuf,
    pub function_count: usize,
    pub pure_function_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rustc_bin: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cargo_bin: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Substrings in MIR ops or call targets that immediately mark a function as impure,
/// matching `vein-core::extract::mir_bridge::IMPURE_OP_MARKERS`.
const IMPURE_OP_MARKERS: &[&str] = &[
    "std::io",
    "std::fs",
    "std::net",
    "std::env",
    "std::process",
    "std::time",
    "std::thread",
    "std::sync::atomic",
    "core::sync::atomic",
    "core::ptr::write",
    "core::ptr::read",
    "std::ptr::write",
    "std::ptr::read",
    "core::mem::transmute",
    "std::mem::transmute",
    "transmute",
    "println",
    "eprintln",
    "print!",
    "eprint!",
    "dbg!",
    "write_all",
    "read_to_string",
    "syscall",
    "static_mut",
    "global_mut",
    "raw_ptr",
    "rawptr",
    "extern",
    "ffi",
    "unsafe",
    "unreachable_unchecked",
];

fn ops_contain_impure_effect(ops: &[String]) -> bool {
    ops.iter().any(|op| {
        let lower = op.to_ascii_lowercase();
        IMPURE_OP_MARKERS
            .iter()
            .any(|marker| lower.contains(marker))
    })
}

fn type_contains_impure_marker(ty: &str) -> bool {
    let lower = ty.to_ascii_lowercase();
    lower.contains("*const")
        || lower.contains("*mut")
        || lower.contains("rawptr")
        || lower.contains("std::io")
        || lower.contains("std::fs")
        || lower.contains("std::net")
}

/// Resolve either a direct `.rs` file or a crate directory (`src/lib.rs` / `src/main.rs`).
pub fn resolve_rust_entry(input: &Path) -> Result<(PathBuf, String, String)> {
    if input.is_file() {
        let crate_name = sanitize_crate_name(
            input
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("vein_mir_crate"),
        );
        let repo = input
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("local")
            .to_owned();
        return Ok((input.to_path_buf(), repo, crate_name));
    }

    if input.is_dir() {
        let lib_rs = input.join("src/lib.rs");
        let main_rs = input.join("src/main.rs");
        let entry = if lib_rs.is_file() {
            lib_rs
        } else if main_rs.is_file() {
            main_rs
        } else {
            anyhow::bail!(
                "Crate directory {} contains neither src/lib.rs nor src/main.rs",
                input.display()
            );
        };
        let dir_name = input
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("vein_mir_crate");
        let crate_name = sanitize_crate_name(dir_name);
        return Ok((entry, dir_name.to_owned(), crate_name));
    }

    anyhow::bail!(
        "Rust source or crate path does not exist: {}",
        input.display()
    )
}

fn sanitize_crate_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for (idx, ch) in raw.chars().enumerate() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if idx == 0 && ch.is_ascii_digit() {
                out.push('_');
            }
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "vein_mir_crate".to_owned()
    } else {
        out
    }
}

/// Invoke `rustc --edition 2024 --crate-type lib --emit=mir` and emit Vein MIR JSON.
pub fn export_mir_with_rustc(
    session: &mut Session,
    rustc_bin: &Path,
    input_path: &Path,
    repo_override: Option<&str>,
    crate_override: Option<&str>,
    mir_out_override: Option<&Path>,
) -> Result<(MirExportOutcome, Option<MirExportPayload>)> {
    let default_mir_json = mir_out_override
        .map(Path::to_path_buf)
        .unwrap_or_else(|| session.root.join("vein-mir.json"));

    let (source_path, inferred_repo, inferred_crate) = match resolve_rust_entry(input_path) {
        Ok(resolved) => resolved,
        Err(error) => {
            return Ok((
                MirExportOutcome {
                    outcome: Outcome::Unavailable,
                    passed: false,
                    source_path: input_path.to_path_buf(),
                    mir_json_path: default_mir_json,
                    function_count: 0,
                    pure_function_count: 0,
                    rustc_bin: Some(rustc_bin.to_path_buf()),
                    cargo_bin: None,
                    detail: Some(sentence(format!("{error:#}"))),
                },
                None,
            ));
        }
    };

    let repo = repo_override.unwrap_or(&inferred_repo).to_owned();
    let crate_name = crate_override
        .map(sanitize_crate_name)
        .unwrap_or(inferred_crate);

    let source_text = fs::read_to_string(&source_path).with_context(|| {
        format!(
            "Failed to read Rust source file at {}",
            source_path.display()
        )
    })?;
    let canonical_src = source_path
        .canonicalize()
        .unwrap_or_else(|_| source_path.clone());

    let mir_file = session.root.join(format!("{crate_name}.mir"));
    let mut cmd = Command::new(rustc_bin);
    cmd.env("RUSTC_WRAPPER", "")
        .env("CARGO_BUILD_RUSTC_WRAPPER", "")
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--crate-name",
            &crate_name,
            "--emit=mir",
            "-A",
            "warnings",
            "-o",
        ])
        .arg(&mir_file)
        .arg(&canonical_src);

    let output = match session.run("rustc-emit-mir", &mut cmd) {
        Ok(out) => out,
        Err(error) => {
            return Ok((
                MirExportOutcome {
                    outcome: Outcome::from_error(&error),
                    passed: false,
                    source_path,
                    mir_json_path: default_mir_json,
                    function_count: 0,
                    pure_function_count: 0,
                    rustc_bin: Some(rustc_bin.to_path_buf()),
                    cargo_bin: None,
                    detail: Some(sentence(format!(
                        "rustc --emit=mir failed to launch: {error:#}"
                    ))),
                },
                None,
            ));
        }
    };

    if !process_passed(&output) {
        return Ok((
            MirExportOutcome {
                outcome: Outcome::from_process(&output),
                passed: false,
                source_path,
                mir_json_path: default_mir_json,
                function_count: 0,
                pure_function_count: 0,
                rustc_bin: Some(rustc_bin.to_path_buf()),
                cargo_bin: None,
                detail: Some(sentence(format!(
                    "rustc --emit=mir failed: {}",
                    first_rustc_diagnostic(&output)
                ))),
            },
            None,
        ));
    }

    let mir_text = fs::read_to_string(&mir_file).with_context(|| {
        format!(
            "rustc --emit=mir succeeded but MIR file is missing at {}",
            mir_file.display()
        )
    })?;

    let display_path = source_path.to_string_lossy().replace('\\', "/");
    let payload = parse_rustc_textual_mir(
        &mir_text,
        &source_text,
        &repo,
        &crate_name,
        &display_path,
    );

    // Always write canonical `<out>/vein-mir.json`, and also `--mir-out` if specified.
    session.write("vein-mir.json", &payload)?;
    if let Some(explicit_out) = mir_out_override {
        if let Some(parent) = explicit_out.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let mut encoded = serde_json::to_vec_pretty(&payload)?;
        encoded.push(b'\n');
        fs::write(explicit_out, encoded)?;
    }

    let function_count = payload.functions.len();
    let pure_function_count = payload.functions.iter().filter(|f| f.is_pure).count();

    Ok((
        MirExportOutcome {
            outcome: Outcome::Pass,
            passed: true,
            source_path,
            mir_json_path: default_mir_json,
            function_count,
            pure_function_count,
            rustc_bin: Some(rustc_bin.to_path_buf()),
            cargo_bin: None,
            detail: None,
        },
        Some(payload),
    ))
}

/// Parameters for whole-crate Cargo MIR extraction via `cargo rustc --lib -- --emit=mir`.
pub struct CargoMirRequest<'a> {
    pub cargo_bin: &'a Path,
    pub manifest_path: &'a Path,
    pub package: Option<&'a str>,
    pub repo_override: Option<&'a str>,
    pub crate_override: Option<&'a str>,
    pub mir_out_override: Option<&'a Path>,
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("{prefix}-{pid}-{seq}"));
        if path.exists() {
            let _ = fs::remove_dir_all(&path);
        }
        fs::create_dir_all(&path)
            .with_context(|| format!("Failed to create temporary directory {}", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct ResolvedManifest {
    manifest_path: PathBuf,
    crate_root: PathBuf,
    inferred_repo: String,
    inferred_crate: String,
}

fn resolve_cargo_manifest(
    input: &Path,
    package_override: Option<&str>,
) -> Result<ResolvedManifest> {
    let manifest_path = if input.is_dir() {
        let candidate = input.join("Cargo.toml");
        if candidate.is_file() {
            candidate
        } else {
            anyhow::bail!(
                "Directory {} does not contain a Cargo.toml manifest",
                input.display()
            );
        }
    } else if input.is_file() {
        input.to_path_buf()
    } else {
        anyhow::bail!("Cargo manifest does not exist: {}", input.display());
    };

    let toml_text = fs::read_to_string(&manifest_path).with_context(|| {
        format!(
            "Failed to read Cargo manifest at {}",
            manifest_path.display()
        )
    })?;
    let parsed: toml::Value = toml::from_str(&toml_text).with_context(|| {
        format!(
            "Failed to parse Cargo manifest at {}",
            manifest_path.display()
        )
    })?;

    let manifest_dir = manifest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let pkg_name_from_toml = parsed
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned);
    let lib_name_from_toml = parsed
        .get("lib")
        .and_then(|l| l.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned);

    let dir_name = manifest_dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("local")
        .to_owned();

    let (crate_root, inferred_crate) = if let Some(pkg) = package_override {
        let same_as_manifest = pkg_name_from_toml.as_deref() == Some(pkg);
        if same_as_manifest {
            let cname = lib_name_from_toml
                .as_deref()
                .map(sanitize_crate_name)
                .unwrap_or_else(|| sanitize_crate_name(pkg));
            (manifest_dir.clone(), cname)
        } else if let Some((member_dir, member_crate)) =
            find_workspace_member(&manifest_dir, &parsed, pkg)
        {
            (member_dir, member_crate)
        } else {
            (manifest_dir.clone(), sanitize_crate_name(pkg))
        }
    } else {
        let cname = lib_name_from_toml
            .as_deref()
            .or(pkg_name_from_toml.as_deref())
            .map(sanitize_crate_name)
            .unwrap_or_else(|| sanitize_crate_name(&dir_name));
        (manifest_dir.clone(), cname)
    };

    Ok(ResolvedManifest {
        manifest_path,
        crate_root,
        inferred_repo: dir_name,
        inferred_crate,
    })
}

fn find_workspace_member(
    workspace_root: &Path,
    parsed_workspace: &toml::Value,
    target_package: &str,
) -> Option<(PathBuf, String)> {
    let members = parsed_workspace
        .get("workspace")
        .and_then(|w| w.get("members"))
        .and_then(toml::Value::as_array)?;
    for entry in members {
        let Some(rel) = entry.as_str() else {
            continue;
        };
        if rel.contains('*') {
            continue;
        }
        let member_dir = workspace_root.join(rel);
        let member_toml = member_dir.join("Cargo.toml");
        let Ok(text) = fs::read_to_string(&member_toml) else {
            continue;
        };
        let Ok(val) = toml::from_str::<toml::Value>(&text) else {
            continue;
        };
        let pkg = val
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(toml::Value::as_str);
        if pkg == Some(target_package) {
            let cname = val
                .get("lib")
                .and_then(|l| l.get("name"))
                .and_then(toml::Value::as_str)
                .map(sanitize_crate_name)
                .unwrap_or_else(|| sanitize_crate_name(target_package));
            return Some((member_dir, cname));
        }
    }
    None
}

/// Invoke `cargo rustc --manifest-path <PATH> [-p <CRATE>] --lib -- --emit=mir` in a
/// private temporary `CARGO_TARGET_DIR` and parse the emitted `.mir` file(s) into Vein MIR JSON.
pub fn export_mir_with_cargo_manifest(
    session: &mut Session,
    request: &CargoMirRequest<'_>,
) -> Result<(MirExportOutcome, Option<MirExportPayload>)> {
    let default_mir_json = request
        .mir_out_override
        .map(Path::to_path_buf)
        .unwrap_or_else(|| session.root.join("vein-mir.json"));

    let resolved = match resolve_cargo_manifest(request.manifest_path, request.package) {
        Ok(r) => r,
        Err(error) => {
            return Ok((
                MirExportOutcome {
                    outcome: Outcome::Unavailable,
                    passed: false,
                    source_path: request.manifest_path.to_path_buf(),
                    mir_json_path: default_mir_json,
                    function_count: 0,
                    pure_function_count: 0,
                    rustc_bin: None,
                    cargo_bin: Some(request.cargo_bin.to_path_buf()),
                    detail: Some(sentence(format!("{error:#}"))),
                },
                None,
            ));
        }
    };

    let repo = request
        .repo_override
        .unwrap_or(&resolved.inferred_repo)
        .to_owned();
    let crate_name = request
        .crate_override
        .map(sanitize_crate_name)
        .unwrap_or_else(|| resolved.inferred_crate.clone());

    let canonical_manifest = resolved
        .manifest_path
        .canonicalize()
        .unwrap_or_else(|_| resolved.manifest_path.clone());

    let temp_target = TempDirGuard::new("compiler-lab-vein-mir")?;
    let mut cmd = Command::new(request.cargo_bin);
    cmd.env("RUSTC_WRAPPER", "")
        .env("CARGO_BUILD_RUSTC_WRAPPER", "")
        .env("CARGO_TARGET_DIR", &temp_target.path)
        .arg("rustc")
        .arg("--manifest-path")
        .arg(&canonical_manifest);
    if let Some(pkg) = request.package {
        cmd.arg("-p").arg(pkg);
    }
    cmd.args(["--lib", "--", "--emit=mir", "-A", "warnings"]);

    let output = match session.run("cargo-rustc-emit-mir", &mut cmd) {
        Ok(out) => out,
        Err(error) => {
            return Ok((
                MirExportOutcome {
                    outcome: Outcome::from_error(&error),
                    passed: false,
                    source_path: resolved.manifest_path,
                    mir_json_path: default_mir_json,
                    function_count: 0,
                    pure_function_count: 0,
                    rustc_bin: None,
                    cargo_bin: Some(request.cargo_bin.to_path_buf()),
                    detail: Some(sentence(format!(
                        "cargo rustc --lib -- --emit=mir failed to launch: {error:#}"
                    ))),
                },
                None,
            ));
        }
    };

    if !process_passed(&output) {
        return Ok((
            MirExportOutcome {
                outcome: Outcome::from_process(&output),
                passed: false,
                source_path: resolved.manifest_path,
                mir_json_path: default_mir_json,
                function_count: 0,
                pure_function_count: 0,
                rustc_bin: None,
                cargo_bin: Some(request.cargo_bin.to_path_buf()),
                detail: Some(sentence(format!(
                    "cargo rustc --lib -- --emit=mir failed: {}",
                    first_rustc_diagnostic(&output)
                ))),
            },
            None,
        ));
    }

    let deps_dir = temp_target.path.join("debug/deps");
    let mir_files = locate_emitted_mir_files(&deps_dir, &resolved.inferred_crate)?;
    if mir_files.is_empty() {
        return Ok((
            MirExportOutcome {
                outcome: Outcome::Fail,
                passed: false,
                source_path: resolved.manifest_path,
                mir_json_path: default_mir_json,
                function_count: 0,
                pure_function_count: 0,
                rustc_bin: None,
                cargo_bin: Some(request.cargo_bin.to_path_buf()),
                detail: Some(sentence(format!(
                    "cargo rustc --lib -- --emit=mir succeeded but no .mir files were found under {}",
                    deps_dir.display()
                ))),
            },
            None,
        ));
    }

    let fn_index = SourceFnIndex::from_crate_root(&resolved.crate_root);
    let mut combined_functions = Vec::new();
    for mir_file in &mir_files {
        let mir_text = fs::read_to_string(mir_file).with_context(|| {
            format!("Failed to read emitted MIR file at {}", mir_file.display())
        })?;
        let partial = parse_rustc_textual_mir_with_index(&mir_text, &fn_index, &repo, &crate_name);
        combined_functions.extend(partial.functions);
    }
    sort_mir_functions(&mut combined_functions);

    let payload = MirExportPayload {
        schema_version: MIR_BRIDGE_SCHEMA_VERSION,
        functions: combined_functions,
    };

    session.write("vein-mir.json", &payload)?;
    if let Some(explicit_out) = request.mir_out_override {
        if let Some(parent) = explicit_out.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let mut encoded = serde_json::to_vec_pretty(&payload)?;
        encoded.push(b'\n');
        fs::write(explicit_out, encoded)?;
    }

    let function_count = payload.functions.len();
    let pure_function_count = payload.functions.iter().filter(|f| f.is_pure).count();

    Ok((
        MirExportOutcome {
            outcome: Outcome::Pass,
            passed: true,
            source_path: resolved.manifest_path,
            mir_json_path: default_mir_json,
            function_count,
            pure_function_count,
            rustc_bin: None,
            cargo_bin: Some(request.cargo_bin.to_path_buf()),
            detail: None,
        },
        Some(payload),
    ))
}

fn locate_emitted_mir_files(deps_dir: &Path, crate_stem: &str) -> Result<Vec<PathBuf>> {
    if !deps_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut all_mir = Vec::new();
    for entry in fs::read_dir(deps_dir)
        .with_context(|| format!("Failed to read Cargo deps directory {}", deps_dir.display()))?
    {
        let path = entry?.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("mir") {
            all_mir.push(path);
        }
    }
    all_mir.sort();

    let dash_prefix = format!("{crate_stem}-");
    let matching: Vec<PathBuf> = all_mir
        .iter()
        .filter(|path| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|stem| stem == crate_stem || stem.starts_with(&dash_prefix))
        })
        .cloned()
        .collect();

    if matching.is_empty() {
        Ok(all_mir)
    } else {
        Ok(matching)
    }
}

struct SourceFnIndex {
    qualified: HashMap<(String, String), (String, usize)>,
    by_short_name: HashMap<String, (String, usize)>,
    default_path: String,
}

impl SourceFnIndex {
    fn from_single_file(source_text: &str, path: &str) -> Self {
        let mut by_short_name = HashMap::new();
        for (name, line) in index_source_fn_lines(source_text) {
            by_short_name.insert(name, (path.to_owned(), line));
        }
        Self {
            qualified: HashMap::new(),
            by_short_name,
            default_path: path.to_owned(),
        }
    }

    fn from_crate_root(crate_root: &Path) -> Self {
        let mut rs_files = Vec::new();
        let src_dir = crate_root.join("src");
        if src_dir.is_dir() {
            collect_rs_files(&src_dir, &mut rs_files);
        }
        rs_files.sort();

        let mut qualified = HashMap::new();
        let mut by_short_name = HashMap::new();
        for file in &rs_files {
            let Ok(text) = fs::read_to_string(file) else {
                continue;
            };
            let rel = file
                .strip_prefix(crate_root)
                .unwrap_or(file)
                .to_string_lossy()
                .replace('\\', "/");
            let mod_prefix = module_prefix_from_rel_path(&rel);
            for (name, line) in index_source_fn_lines(&text) {
                qualified
                    .entry((mod_prefix.clone(), name.clone()))
                    .or_insert_with(|| (rel.clone(), line));
                by_short_name.entry(name).or_insert((rel.clone(), line));
            }
        }

        let default_path = if crate_root.join("src/lib.rs").is_file() {
            "src/lib.rs".to_owned()
        } else if crate_root.join("src/main.rs").is_file() {
            "src/main.rs".to_owned()
        } else {
            "Cargo.toml".to_owned()
        };

        Self {
            qualified,
            by_short_name,
            default_path,
        }
    }

    fn resolve(&self, symbol: &str) -> (String, usize) {
        let segments: Vec<&str> = symbol.split("::").collect();
        let short_name = segments.last().copied().unwrap_or(symbol);
        if segments.len() > 1 {
            let mod_prefix: String = segments[..segments.len() - 1]
                .iter()
                .copied()
                .filter(|seg| !seg.starts_with('<'))
                .collect::<Vec<_>>()
                .join("::");
            if let Some(hit) = self
                .qualified
                .get(&(mod_prefix, short_name.to_owned()))
                .cloned()
            {
                return hit;
            }
        } else if let Some(hit) = self
            .qualified
            .get(&(String::new(), short_name.to_owned()))
            .cloned()
        {
            return hit;
        }
        self.by_short_name
            .get(short_name)
            .cloned()
            .unwrap_or_else(|| (self.default_path.clone(), 1))
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn module_prefix_from_rel_path(rel: &str) -> String {
    let stripped = rel.strip_prefix("src/").unwrap_or(rel);
    if stripped == "lib.rs" || stripped == "main.rs" {
        return String::new();
    }
    let without_ext = stripped.strip_suffix(".rs").unwrap_or(stripped);
    let without_mod = without_ext.strip_suffix("/mod").unwrap_or(without_ext);
    without_mod.replace('/', "::")
}

fn first_rustc_diagnostic(output: &ProcessOutput) -> String {
    for stream in [&output.stderr, &output.stdout] {
        let lines: Vec<&str> = stream
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(4)
            .collect();
        if !lines.is_empty() {
            return lines.join(" | ");
        }
    }
    format!(
        "process exited with status {:?} (code {:?})",
        output.status, output.exit_code
    )
}

/// Parse `rustc --emit=mir` textual MIR into deterministic Vein MIR JSON summaries.
pub fn parse_rustc_textual_mir(
    mir_text: &str,
    source_text: &str,
    repo: &str,
    crate_name: &str,
    path: &str,
) -> MirExportPayload {
    let fn_index = SourceFnIndex::from_single_file(source_text, path);
    parse_rustc_textual_mir_with_index(mir_text, &fn_index, repo, crate_name)
}

fn parse_rustc_textual_mir_with_index(
    mir_text: &str,
    fn_index: &SourceFnIndex,
    repo: &str,
    crate_name: &str,
) -> MirExportPayload {
    let mut functions = Vec::new();
    let lines: Vec<&str> = mir_text.lines().collect();
    let mut idx = 0usize;

    while idx < lines.len() {
        let raw_line = lines[idx];
        if let Some(header) = parse_mir_fn_header(raw_line) {
            // Collect full function body using brace depth.
            let mut depth = brace_delta(raw_line);
            let mut body_lines = Vec::new();
            idx += 1;
            while idx < lines.len() && depth > 0 {
                let line = lines[idx];
                depth += brace_delta(line);
                if depth > 0 {
                    body_lines.push(line);
                }
                idx += 1;
            }

            let normalized_mir_ops = extract_normalized_mir_ops(&body_lines);
            let has_mut_ref = header.param_types.iter().any(|t| t.contains("&mut"))
                || header.return_type.contains("&mut");
            let is_pure = !header.is_unsafe
                && !header
                    .param_types
                    .iter()
                    .any(|t| type_contains_impure_marker(t))
                && !type_contains_impure_marker(&header.return_type)
                && !ops_contain_impure_effect(&normalized_mir_ops);

            let (path, line) = fn_index.resolve(&header.symbol);

            functions.push(MirFunctionSummary {
                repo: repo.to_owned(),
                crate_name: crate_name.to_owned(),
                symbol: header.symbol,
                path,
                line,
                param_types: header.param_types,
                return_type: header.return_type,
                is_pure,
                has_mut_ref,
                normalized_mir_ops,
                resolved_adt_fields: BTreeMap::new(),
            });
        } else {
            idx += 1;
        }
    }

    sort_mir_functions(&mut functions);

    MirExportPayload {
        schema_version: MIR_BRIDGE_SCHEMA_VERSION,
        functions,
    }
}

fn sort_mir_functions(functions: &mut [MirFunctionSummary]) {
    functions.sort_by(|a, b| {
        (
            a.repo.as_str(),
            a.crate_name.as_str(),
            a.path.as_str(),
            a.line,
            a.symbol.as_str(),
        )
            .cmp(&(
                b.repo.as_str(),
                b.crate_name.as_str(),
                b.path.as_str(),
                b.line,
                b.symbol.as_str(),
            ))
    });
}

struct MirFnHeader {
    symbol: String,
    param_types: Vec<String>,
    return_type: String,
    is_unsafe: bool,
}

fn parse_mir_fn_header(line: &str) -> Option<MirFnHeader> {
    // Only match top-level MIR function definitions (column 0, ending with `{`).
    if line.starts_with(char::is_whitespace) || !line.trim_end().ends_with('{') {
        return None;
    }
    let trimmed = line.trim_end().strip_suffix('{')?.trim_end();

    let mut rest = trimmed;
    let mut is_unsafe = false;
    loop {
        if let Some(after) = rest.strip_prefix("const ") {
            rest = after.trim_start();
        } else if let Some(after) = rest.strip_prefix("unsafe ") {
            is_unsafe = true;
            rest = after.trim_start();
        } else {
            break;
        }
    }
    let rest = rest.strip_prefix("fn ")?;

    // Find parameter list `(` at angle-bracket depth 0 (handles `<impl Foo>::bar(...)`).
    let open_paren = find_top_level_char(rest, '(')?;
    let symbol = rest[..open_paren].trim().to_owned();
    if symbol.is_empty() {
        return None;
    }
    let after_open = &rest[open_paren + 1..];
    let close_paren = find_matching_paren(after_open)?;
    let params_str = &after_open[..close_paren];
    let tail = after_open[close_paren + 1..].trim();

    let return_type = if let Some(ret) = tail.strip_prefix("->") {
        let r = ret.trim();
        if r.is_empty() {
            "()".to_owned()
        } else {
            r.to_owned()
        }
    } else {
        "()".to_owned()
    };

    let param_types = split_top_level_commas(params_str)
        .into_iter()
        .filter_map(|param| {
            let p = param.trim();
            if p.is_empty() {
                return None;
            }
            if let Some((_, ty)) = p.split_once(':') {
                Some(ty.trim().to_owned())
            } else {
                Some(p.to_owned())
            }
        })
        .collect();

    Some(MirFnHeader {
        symbol,
        param_types,
        return_type,
        is_unsafe,
    })
}

fn find_top_level_char(s: &str, needle: char) -> Option<usize> {
    let mut angle = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            c if c == needle && angle == 0 => return Some(idx),
            _ => {}
        }
    }
    None
}

fn find_matching_paren(s: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut paren = 0usize;
    let mut angle = 0usize;
    let mut bracket = 0usize;
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            ',' if paren == 0 && angle == 0 && bracket == 0 => {
                out.push(&s[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start <= s.len() {
        out.push(&s[start..]);
    }
    out
}

fn brace_delta(line: &str) -> isize {
    let mut delta = 0isize;
    let mut in_string = false;
    let mut escaped = false;
    for ch in line.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

fn extract_normalized_mir_ops(body_lines: &[&str]) -> Vec<String> {
    let mut ops = Vec::new();
    let mut in_bb = false;
    let mut skip_cleanup = false;

    for raw in body_lines {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if !in_bb {
            if trimmed.starts_with("bb") && trimmed.ends_with('{') {
                in_bb = true;
                skip_cleanup = trimmed.contains("(cleanup)");
            }
            continue;
        }
        if trimmed == "}" {
            in_bb = false;
            skip_cleanup = false;
            continue;
        }
        if skip_cleanup {
            continue;
        }
        if let Some(op) = normalize_mir_statement(trimmed) {
            ops.push(op);
        }
    }

    ops
}

fn normalize_mir_statement(raw: &str) -> Option<String> {
    let stmt = raw.trim().trim_end_matches(';').trim();
    if stmt.is_empty() {
        return None;
    }
    if stmt.starts_with("StorageLive(")
        || stmt.starts_with("StorageDead(")
        || stmt.starts_with("FakeRead(")
        || stmt.starts_with("AscribeUserType(")
        || stmt == "nop"
        || stmt == "Nop"
    {
        return None;
    }

    if stmt == "return" {
        return Some("Return".to_owned());
    }
    if let Some(target) = stmt.strip_prefix("goto -> ") {
        return Some(format!("Goto({})", target.trim()));
    }
    if stmt.starts_with("switchInt(") {
        return Some(format!("SwitchInt({})", strip_copy_move(stmt)));
    }
    if stmt.starts_with("assert(") {
        let head = stmt.split(" -> ").next().unwrap_or(stmt).trim();
        return Some(format!("Assert({})", strip_copy_move(head)));
    }
    if stmt.starts_with("drop(") {
        let head = stmt.split(" -> ").next().unwrap_or(stmt).trim();
        return Some(format!("Drop({})", strip_copy_move(head)));
    }
    if let Some((lhs, rhs)) = stmt.split_once(" = ") {
        if let Some((call_expr, _targets)) = rhs.split_once(" -> [") {
            return Some(format!(
                "Call({} = {})",
                lhs.trim(),
                strip_copy_move(call_expr.trim())
            ));
        }
        return Some(format!(
            "Assign({} = {})",
            lhs.trim(),
            strip_copy_move(rhs.trim())
        ));
    }

    Some(strip_copy_move(stmt))
}

fn strip_copy_move(expr: &str) -> String {
    expr.replace("copy ", "").replace("move ", "")
}

fn index_source_fn_lines(source_text: &str) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    for (idx, line) in source_text.lines().enumerate() {
        let trimmed = line.trim();
        if let Some(pos) = trimmed.find("fn ") {
            let before = trimmed[..pos].trim();
            let valid_prefix = before.is_empty()
                || before.ends_with("pub")
                || before.ends_with(')')
                || before.ends_with("const")
                || before.ends_with("async")
                || before.ends_with("unsafe");
            if valid_prefix {
                let after = trimmed[pos + 3..].trim_start();
                let name: String = after
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() {
                    map.entry(name).or_insert(idx + 1);
                }
            }
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rustc_textual_mir_into_vein_schema_and_flags_impure_functions() {
        let sample_src = r#"
pub fn add_u32(a: u32, b: u32) -> u32 {
    a.wrapping_add(b)
}

pub fn inc_mut(x: &mut u32) {
    *x = x.wrapping_add(1);
}

pub fn impure_print(x: u32) -> u32 {
    println!("{x}");
    x
}
"#;
        let sample_mir = r#"
// WARNING: This output format is intended for human consumers only
fn add_u32(_1: u32, _2: u32) -> u32 {
    debug a => _1;
    let mut _0: u32;

    bb0: {
        _0 = core::num::<impl u32>::wrapping_add(copy _1, copy _2) -> [return: bb1, unwind continue];
    }

    bb1: {
        return;
    }
}

fn inc_mut(_1: &mut u32) -> () {
    let mut _0: ();
    let mut _2: u32;

    bb0: {
        _2 = core::num::<impl u32>::wrapping_add(copy (*_1), const 1_u32) -> [return: bb1, unwind continue];
    }

    bb1: {
        (*_1) = move _2;
        return;
    }
}

fn impure_print(_1: u32) -> u32 {
    let mut _0: u32;
    let _2: ();

    bb0: {
        _2 = std::io::_print(move _3) -> [return: bb1, unwind continue];
    }

    bb1: {
        _0 = copy _1;
        return;
    }
}
"#;
        let payload = parse_rustc_textual_mir(
            sample_mir,
            sample_src,
            "demo-repo",
            "demo_crate",
            "src/lib.rs",
        );
        assert_eq!(payload.schema_version, 1);
        assert_eq!(payload.functions.len(), 3);

        let add = payload
            .functions
            .iter()
            .find(|f| f.symbol == "add_u32")
            .unwrap();
        assert_eq!(add.param_types, vec!["u32", "u32"]);
        assert_eq!(add.return_type, "u32");
        assert!(add.is_pure);
        assert!(!add.has_mut_ref);
        assert_eq!(add.line, 2);
        assert!(
            add.normalized_mir_ops
                .iter()
                .any(|op| op.contains("wrapping_add"))
        );
        assert_eq!(add.normalized_mir_ops.last().unwrap(), "Return");

        let inc = payload
            .functions
            .iter()
            .find(|f| f.symbol == "inc_mut")
            .unwrap();
        assert!(inc.is_pure);
        assert!(inc.has_mut_ref);

        let impure = payload
            .functions
            .iter()
            .find(|f| f.symbol == "impure_print")
            .unwrap();
        assert!(!impure.is_pure);
    }

    #[test]
    fn module_prefix_and_source_fn_index_resolve_multi_module_paths() {
        assert_eq!(module_prefix_from_rel_path("src/lib.rs"), "");
        assert_eq!(module_prefix_from_rel_path("src/math.rs"), "math");
        assert_eq!(module_prefix_from_rel_path("src/nested/mod.rs"), "nested");
        assert_eq!(module_prefix_from_rel_path("src/a/b.rs"), "a::b");

        let work = tempfile::tempdir().unwrap();
        fs::create_dir_all(work.path().join("src/nested")).unwrap();
        fs::write(
            work.path().join("src/lib.rs"),
            "pub mod math;\npub mod nested;\npub fn top_fn(x: u32) -> u32 { x }\n",
        )
        .unwrap();
        fs::write(
            work.path().join("src/math.rs"),
            "\npub fn helper(x: u32) -> u32 { x.wrapping_add(1) }\n",
        )
        .unwrap();
        fs::write(
            work.path().join("src/nested/mod.rs"),
            "pub fn helper(x: u32) -> u32 { x.wrapping_add(2) }\n",
        )
        .unwrap();

        let index = SourceFnIndex::from_crate_root(work.path());
        assert_eq!(index.resolve("top_fn"), ("src/lib.rs".to_owned(), 3));
        assert_eq!(index.resolve("math::helper"), ("src/math.rs".to_owned(), 2));
        assert_eq!(
            index.resolve("nested::helper"),
            ("src/nested/mod.rs".to_owned(), 1)
        );
    }
}
