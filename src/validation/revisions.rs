use super::daemon::{DaemonKind, IsolatedDaemon, compiler_proof};
use super::{
    Backend, CommonOptions, Compiler, CompilerOptions, Outcome, Session, Toolchain, hash_file,
    process_passed, safe_relative,
};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(flatten)]
    pub compiler: CompilerOptions,
    /// Read a schema 1 JSON sequence. Replay always starts with empty caches.
    #[arg(long)]
    pub sequence: Option<PathBuf>,
    /// Also compare each revision with these private persistent daemons.
    #[arg(long, value_enum)]
    pub daemon: Vec<DaemonKind>,
    #[arg(long, default_value = ".tools/bin")]
    pub daemon_tools: PathBuf,
    /// Run internal query assertions with an exact dated nightly toolchain.
    #[arg(long)]
    pub internal_toolchain: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sequence {
    pub schema: u32,
    /// Crates occur in dependency order. The final crate is the only binary.
    pub crates: Vec<CrateSpec>,
    pub revisions: Vec<Revision>,
    #[serde(default)]
    pub arguments: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrateSpec {
    pub name: String,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub binary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    pub name: String,
    /// Each revision contains a complete source snapshot, not a patch.
    pub sources: BTreeMap<String, String>,
    pub expected: Expected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

#[derive(Serialize)]
struct Observation {
    revision: usize,
    mode: String,
    outcome: Outcome,
    builds: Vec<ProcessOutput>,
    execution: Option<ProcessOutput>,
    executable_blake3: Option<String>,
    cache_files_before: usize,
    cache_files_after: usize,
    compiler_verified: bool,
    detail: Option<String>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("request.json", &serde_json::json!({
        "sequence": options.sequence, "daemon": options.daemon, "daemon_tools": options.daemon_tools,
        "toolchain": options.common.toolchain, "internal_toolchain": options.internal_toolchain,
        "backend": options.compiler.backend,
        "timeout_ms": options.common.timeout_ms, "max_storage_mib": options.common.max_storage_mib,
        "min_free_mib": options.common.min_free_mib,
    }))?;
    let mut observations = Vec::new();
    let result = campaign(&mut session, &options, &mut observations);
    let (passed, error, outcome) = match result {
        Ok(passed) => (
            passed,
            None,
            if passed { Outcome::Pass } else { Outcome::Fail },
        ),
        Err(error) => (
            false,
            Some(format!("{error:#}")),
            Outcome::from_error(&error),
        ),
    };
    session.finish(&serde_json::json!({
        "schema": 1, "kind": "revisions", "passed": passed, "outcome": outcome,
        "error": error, "observations": observations,
        "history": "sequence.json", "reference": "non-incremental observations",
        "flags": base_flags(), "compiler_execution": "Direct rustc executes for every crate at every revision",
        "protocol_sources": [
            "https://github.com/indexable-inc/ra-jit/blob/main/docs/cargo.md",
            "https://github.com/DioxusLabs/rustd/blob/main/docs/cargo.md",
            "https://github.com/indexable-inc/ra-jit/blob/main/docs/cache.md",
            "https://github.com/rust-lang/rust/blob/main/compiler/rustc_incremental/src/persist/clean.rs"
        ],
    }), passed)
}

fn campaign(
    session: &mut Session,
    options: &Options,
    observations: &mut Vec<Observation>,
) -> Result<bool> {
    let sequence = if let Some(path) = &options.sequence {
        let metadata = fs::symlink_metadata(path)?;
        ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "Sequence must be a regular file"
        );
        let bytes = fs::read(path)?;
        session.write(
            "source-origin.json",
            &serde_json::json!({"path": path, "blake3": blake3::hash(&bytes).to_hex().to_string()}),
        )?;
        serde_json::from_slice(&bytes).context("Decode revision sequence")?
    } else {
        builtin_sequence()
    };
    session.write("sequence.json", &sequence)?;
    validate_sequence(&sequence)?;
    let compiler = Compiler::resolve(session, &options.common.toolchain, &options.compiler)?;
    let toolchain = &compiler.toolchain;
    session.write("compiler.json", &toolchain)?;
    session.write(
        "backend.json",
        &serde_json::json!({"backend": options.compiler.backend}),
    )?;
    ensure!(
        options.daemon.is_empty() || options.compiler.backend == Backend::Rustc,
        "Persistent daemons need the rustc backend"
    );
    let workspace = session.root.join("workspace");
    fs::create_dir(&workspace)?;
    write_manifests(&workspace, &sequence)?;
    let mut passed = true;
    let mut previous = BTreeMap::new();
    for (index, revision) in sequence.revisions.iter().enumerate() {
        let history = session.root.join("history").join(format!("{index:04}"));
        fs::create_dir_all(&history)?;
        apply_snapshot(&history, &BTreeMap::new(), &revision.sources)?;
        apply_snapshot(&workspace, &previous, &revision.sources)?;
        previous = revision.sources.clone();
        for mode in ["non-incremental", "fresh-incremental", "reused-incremental"] {
            let target = session
                .root
                .join("targets")
                .join(if mode == "reused-incremental" {
                    mode.to_owned()
                } else {
                    format!("{index:04}-{mode}")
                });
            let observation = compile_revision(
                session, &compiler, &sequence, revision, index, mode, &workspace, &target,
            )?;
            passed &= observation.outcome == Outcome::Pass;
            session.write(&format!("results/{index:04}-{mode}.json"), &observation)?;
            observations.push(observation);
        }
    }
    let mut selected = BTreeSet::new();
    for &kind in &options.daemon {
        ensure!(
            selected.insert(kind.name()),
            "Daemon selection contains a duplicate"
        );
        let daemon = match IsolatedDaemon::create(session, kind, &options.daemon_tools) {
            Ok(daemon) => daemon,
            Err(error) => {
                observations.push(Observation {
                    revision: 0,
                    mode: kind.name().into(),
                    outcome: Outcome::Unavailable,
                    builds: Vec::new(),
                    execution: None,
                    executable_blake3: None,
                    cache_files_before: 0,
                    cache_files_after: 0,
                    compiler_verified: false,
                    detail: Some(format!("{error:#}")),
                });
                passed = false;
                continue;
            }
        };
        let workspace = session.root.join(format!("{}-workspace", kind.name()));
        fs::create_dir(&workspace)?;
        write_manifests(&workspace, &sequence)?;
        let result = daemon_sequence(
            session,
            &daemon,
            toolchain,
            &sequence,
            &workspace,
            observations,
        );
        // Shutdown runs after each error. It never addresses the user's daemon home.
        let shutdown = daemon.finish(session, toolchain, &workspace);
        match result {
            Ok(ok) => passed &= ok,
            Err(error) => {
                session.write(
                    &format!("{}-sequence-error.json", kind.name()),
                    &format!("{error:#}"),
                )?;
                passed = false;
            }
        }
        passed &= shutdown?;
    }
    if let Some(name) = &options.internal_toolchain {
        passed &= internal_assertions(session, name)?;
    }
    Ok(passed)
}

fn base_flags() -> [&'static str; 5] {
    [
        "--edition=2021",
        "-Copt-level=0",
        "-Cdebuginfo=0",
        "-Ccodegen-units=1",
        "-Cpanic=abort",
    ]
}

#[allow(clippy::too_many_arguments)]
fn compile_revision(
    session: &mut Session,
    compiler: &Compiler,
    sequence: &Sequence,
    revision: &Revision,
    index: usize,
    mode: &str,
    workspace: &Path,
    target: &Path,
) -> Result<Observation> {
    fs::create_dir_all(target)?;
    let incremental = mode != "non-incremental";
    let cache = target.join("incremental");
    let before = count_files(&cache)?;
    let mut builds = Vec::new();
    let mut outcome = Outcome::Pass;
    let mut executable = None;
    for krate in &sequence.crates {
        let artifact = if krate.binary {
            target.join(&krate.name)
        } else {
            target.join(format!("lib{}.rlib", krate.name))
        };
        if artifact.exists() {
            fs::remove_file(&artifact)?;
        }
        let mut command = compiler.command(0)?;
        command
            .current_dir(workspace)
            .args(base_flags())
            .arg("--crate-name")
            .arg(&krate.name)
            .arg("--crate-type")
            .arg(if krate.binary { "bin" } else { "rlib" })
            .arg(crate_source(krate))
            .arg("-o")
            .arg(&artifact)
            .arg("-L")
            .arg(format!("dependency={}", target.display()));
        if incremental {
            command.arg(format!(
                "-Cincremental={}",
                cache.join(&krate.name).display()
            ));
        }
        for dependency in &krate.dependencies {
            command.arg("--extern").arg(format!(
                "{dependency}={}",
                target.join(format!("lib{dependency}.rlib")).display()
            ));
        }
        let build = session.run(
            &format!("revision-{index:04}-{mode}-{}", krate.name),
            &mut command,
        )?;
        let ok = process_passed(&build);
        if !ok {
            outcome = Outcome::from_process(&build);
        }
        builds.push(build);
        if !ok {
            break;
        }
        if krate.binary {
            executable = Some(artifact);
        }
    }
    let after = count_files(&cache)?;
    let verified = builds.len() == sequence.crates.len() && builds.iter().all(process_passed);
    let (execution, executable_blake3) = if let Some(executable) = executable {
        let digest = hash_file(&executable)?;
        let mut command = Command::new(&executable);
        command.current_dir(workspace).args(&sequence.arguments);
        let execution =
            session.run(&format!("revision-{index:04}-{mode}-execute"), &mut command)?;
        if !matches_expected(&execution, &revision.expected) {
            outcome = execution_outcome(&execution);
        }
        (Some(execution), Some(digest))
    } else {
        (None, None)
    };
    let reuse_proved =
        !incremental || (after > 0 && (mode != "reused-incremental" || index == 0 || before > 0));
    if !reuse_proved && outcome == Outcome::Pass {
        outcome = Outcome::Unverified;
    }
    Ok(Observation {
        revision: index,
        mode: mode.into(),
        outcome,
        builds,
        execution,
        executable_blake3,
        cache_files_before: before,
        cache_files_after: after,
        compiler_verified: verified && reuse_proved,
        detail: (!reuse_proved).then(|| "Incremental cache state lacks evidence".into()),
    })
}

fn execution_outcome(output: &ProcessOutput) -> Outcome {
    match output.status {
        ProcessStatus::Timeout | ProcessStatus::StorageLimit => Outcome::from_process(output),
        _ => Outcome::Fail,
    }
}

fn matches_expected(output: &ProcessOutput, expected: &Expected) -> bool {
    matches!(
        output.status,
        ProcessStatus::Success | ProcessStatus::Failure
    ) && output.exit_code == Some(expected.exit_code)
        && output.stdout == expected.stdout
        && output.stderr == expected.stderr
}

fn count_files(root: &Path) -> Result<usize> {
    if !root.exists() {
        return Ok(0);
    }
    let mut count = 0;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            count += count_files(&entry.path())?;
        } else if kind.is_file() {
            count += 1;
        }
    }
    Ok(count)
}

fn crate_source(krate: &CrateSpec) -> String {
    format!(
        "{}/src/{}.rs",
        krate.name,
        if krate.binary { "main" } else { "lib" }
    )
}

fn validate_sequence(sequence: &Sequence) -> Result<()> {
    ensure!(sequence.schema == 1, "Unsupported revision sequence schema");
    ensure!(
        !sequence.crates.is_empty() && !sequence.revisions.is_empty(),
        "Sequence must contain crates and revisions"
    );
    let mut names = BTreeSet::new();
    for (index, krate) in sequence.crates.iter().enumerate() {
        ensure!(
            !krate.name.is_empty()
                && krate
                    .name
                    .bytes()
                    .enumerate()
                    .all(|(i, byte)| byte.is_ascii_alphabetic()
                        || byte == b'_'
                        || (i > 0 && byte.is_ascii_digit())),
            "Invalid crate name"
        );
        ensure!(
            krate.binary == (index + 1 == sequence.crates.len()),
            "The final crate must be the only binary"
        );
        ensure!(
            krate.dependencies.iter().all(|name| names.contains(name)),
            "Dependencies must precede their users"
        );
        ensure!(names.insert(krate.name.clone()), "Duplicate crate name");
    }
    let mut revisions = BTreeSet::new();
    for revision in &sequence.revisions {
        ensure!(
            !revision.name.is_empty() && revisions.insert(&revision.name),
            "Revision names must be nonempty and unique"
        );
        for path in revision.sources.keys() {
            let path = Path::new(path);
            safe_relative(path)?;
            ensure!(
                path.extension().is_some_and(|ext| ext == "rs"),
                "Snapshots contain Rust source files only"
            );
            let first = path
                .components()
                .next()
                .context("Empty source path")?
                .as_os_str();
            ensure!(
                sequence
                    .crates
                    .iter()
                    .any(|krate| first == std::ffi::OsStr::new(&krate.name)),
                "Source lies outside declared crates"
            );
        }
        for krate in &sequence.crates {
            ensure!(
                revision.sources.contains_key(&crate_source(krate)),
                "Revision omits a crate root"
            );
        }
    }
    Ok(())
}

fn apply_snapshot(
    root: &Path,
    previous: &BTreeMap<String, String>,
    next: &BTreeMap<String, String>,
) -> Result<()> {
    for path in previous.keys().filter(|path| !next.contains_key(*path)) {
        safe_relative(Path::new(path))?;
        let target = root.join(path);
        reject_links(root, &target)?;
        fs::remove_file(target)?;
    }
    for (path, source) in next {
        safe_relative(Path::new(path))?;
        let target = root.join(path);
        reject_links(root, &target)?;
        if previous.get(path) == Some(source) {
            continue;
        }
        fs::create_dir_all(target.parent().context("Source has no directory")?)?;
        fs::write(target, source)?;
    }
    Ok(())
}

fn reject_links(root: &Path, target: &Path) -> Result<()> {
    let relative = target.strip_prefix(root)?;
    let mut current = root.to_owned();
    for part in relative.components() {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => ensure!(
                !metadata.file_type().is_symlink(),
                "Source path contains a symbolic link"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn write_manifests(root: &Path, sequence: &Sequence) -> Result<()> {
    let members: Vec<_> = sequence
        .crates
        .iter()
        .map(|krate| krate.name.as_str())
        .collect();
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[workspace]\nresolver = \"2\"\nmembers = {}\n[profile.dev]\nopt-level = 0\ndebug = 0\ncodegen-units = 1\npanic = \"abort\"\n",
            serde_json::to_string(&members)?
        ),
    )?;
    for krate in &sequence.crates {
        let directory = root.join(&krate.name);
        fs::create_dir_all(&directory)?;
        let mut manifest = format!(
            "[package]\nname = {:?}\nversion = \"0.0.0\"\nedition = \"2021\"\n[dependencies]\n",
            krate.name
        );
        for dependency in &krate.dependencies {
            manifest.push_str(&format!(
                "{dependency} = {{ path = \"../{dependency}\" }}\n"
            ));
        }
        fs::write(directory.join("Cargo.toml"), manifest)?;
    }
    Ok(())
}

fn daemon_build(
    daemon: &IsolatedDaemon,
    toolchain: &Toolchain,
    workspace: &Path,
) -> Result<Command> {
    let mut command = daemon.command(toolchain, workspace)?;
    command
        .args(["build", "--offline"])
        .env("CARGO_ENCODED_RUSTFLAGS", base_flags()[1..].join("\x1f"));
    Ok(command)
}

fn daemon_sequence(
    session: &mut Session,
    daemon: &IsolatedDaemon,
    toolchain: &Toolchain,
    sequence: &Sequence,
    workspace: &Path,
    observations: &mut Vec<Observation>,
) -> Result<bool> {
    let mut previous = BTreeMap::new();
    let mut passed = true;
    for (index, revision) in sequence.revisions.iter().enumerate() {
        apply_snapshot(workspace, &previous, &revision.sources)?;
        previous = revision.sources.clone();
        if index == 0 {
            let preparation = session.run(
                &format!("{}-prepare", daemon.kind.name()),
                &mut daemon_build(daemon, toolchain, workspace)?,
            )?;
            ensure!(process_passed(&preparation), "Daemon preparation failed");
            let started = Instant::now();
            let mut ready = false;
            let mut attempt = 0;
            while started.elapsed() < session.timeout {
                let status = daemon.status(
                    session,
                    toolchain,
                    workspace,
                    &format!("{}-ready-{attempt:04}", daemon.kind.name()),
                )?;
                let marker = format!("{}: ready", workspace.display());
                ready = process_passed(&status)
                    && status
                        .stdout
                        .lines()
                        .chain(status.stderr.lines())
                        .any(|line| line.trim() == marker);
                if ready {
                    break;
                }
                if !process_passed(&status) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
                attempt += 1;
            }
            ensure!(
                ready,
                "Daemon workspace did not become ready before the deadline"
            );
            daemon.verify_private_state()?;
        }
        let build = session.run(
            &format!("revision-{index:04}-{}-build", daemon.kind.name()),
            &mut daemon_build(daemon, toolchain, workspace)?,
        )?;
        let verified = compiler_proof(&build, daemon.kind);
        let mut outcome = if !process_passed(&build) {
            Outcome::from_process(&build)
        } else if !verified {
            Outcome::Unverified
        } else {
            Outcome::Pass
        };
        let binary = &sequence.crates.last().context("No binary crate")?.name;
        let executable = workspace.join("target/debug").join(binary);
        let (execution, digest) = if process_passed(&build) && executable.is_file() {
            let digest = hash_file(&executable)?;
            let mut command = Command::new(&executable);
            command.current_dir(workspace).args(&sequence.arguments);
            let execution = session.run(
                &format!("revision-{index:04}-{}-execute", daemon.kind.name()),
                &mut command,
            )?;
            if !matches_expected(&execution, &revision.expected) {
                outcome = execution_outcome(&execution);
            }
            (Some(execution), Some(digest))
        } else {
            if process_passed(&build) {
                outcome = Outcome::Fail;
            }
            (None, None)
        };
        let status = daemon.status(
            session,
            toolchain,
            workspace,
            &format!("revision-{index:04}-{}-status", daemon.kind.name()),
        )?;
        if !process_passed(&status) {
            outcome = Outcome::from_process(&status);
        }
        daemon.verify_private_state()?;
        let observation = Observation {
            revision: index,
            mode: daemon.kind.name().into(),
            outcome,
            builds: vec![build],
            execution,
            executable_blake3: digest,
            cache_files_before: 0,
            cache_files_after: count_files(&daemon.root)?,
            compiler_verified: verified,
            detail: (!verified).then(|| "No daemon compiler marker proves this revision".into()),
        };
        passed &= observation.outcome == Outcome::Pass;
        session.write(
            &format!("results/{index:04}-{}.json", daemon.kind.name()),
            &observation,
        )?;
        observations.push(observation);
    }
    Ok(passed)
}

pub fn builtin_sequence() -> Sequence {
    let crates = vec![
        CrateSpec {
            name: "value".into(),
            dependencies: vec![],
            binary: false,
        },
        CrateSpec {
            name: "logic".into(),
            dependencies: vec!["value".into()],
            binary: false,
        },
        CrateSpec {
            name: "probe".into(),
            dependencies: vec!["logic".into()],
            binary: true,
        },
    ];
    let base: BTreeMap<String, String> = [
        (
            "value/src/lib.rs".into(),
            "pub fn value() -> i64 { 7 }\n".into(),
        ),
        (
            "logic/src/lib.rs".into(),
            "pub fn result() -> i64 { value::value() * 3 }\n".into(),
        ),
        (
            "probe/src/main.rs".into(),
            "fn main() { println!(\"{}\", logic::result()); }\n".into(),
        ),
    ]
    .into();
    let mut edited = base.clone();
    edited.insert(
        "logic/src/lib.rs".into(),
        "pub fn result() -> i64 { value::value() * 3 + 1 }\n".into(),
    );
    let mut inserted = edited.clone();
    inserted.insert(
        "logic/src/lib.rs".into(),
        "pub fn unrelated() -> i64 { 99 }\npub fn result() -> i64 { value::value() * 3 + 1 }\n"
            .into(),
    );
    let mut dependency = edited.clone();
    dependency.insert(
        "value/src/lib.rs".into(),
        "pub fn value() -> i64 { 11 }\n".into(),
    );
    let revisions = [
        ("initial", base.clone(), 21),
        ("unchanged", base.clone(), 21),
        ("function-edit", edited.clone(), 22),
        ("unrelated-item-insertion", inserted, 22),
        ("unrelated-item-removal", edited, 22),
        ("dependency-edit", dependency, 34),
        ("revert", base, 21),
    ]
    .into_iter()
    .map(|(name, sources, output)| Revision {
        name: name.into(),
        sources,
        expected: Expected {
            stdout: format!("{output}\n"),
            stderr: String::new(),
            exit_code: 0,
        },
    })
    .collect();
    Sequence {
        schema: 1,
        crates,
        revisions,
        arguments: vec![],
    }
}

fn internal_assertions(session: &mut Session, name: &str) -> Result<bool> {
    ensure!(
        name.starts_with("nightly-") && name.len() == "nightly-2026-10-19".len(),
        "Internal assertions need an exact dated nightly"
    );
    let toolchain = Toolchain::resolve(session, name)?;
    session.write("internal-compiler.json", &toolchain)?;
    let root = session.root.join("internal");
    fs::create_dir(&root)?;
    let source = include_str!("revision_fixtures/query_load.rs");
    fs::write(root.join("fixture.rs"), source)?;
    let mut outputs = Vec::new();
    let mut supported = true;
    for revision in ["bpass1", "bpass2"] {
        let mut command = toolchain.rustc_command();
        command
            .current_dir(&root)
            .args([
                "fixture.rs",
                "--crate-name",
                "struct_point",
                "--crate-type",
                "rlib",
                "--edition=2021",
                "-Zquery-dep-graph",
                "-Zincremental-verify-ich",
                "-Zhuman-readable-cgu-names",
                "-Ccodegen-units=16",
                "--cfg",
                revision,
            ])
            .arg(format!("-Cincremental={}", root.join("cache").display()))
            .arg("-o")
            .arg(root.join("fixture.rlib"));
        let output = session.run(&format!("internal-{revision}"), &mut command)?;
        supported &= process_passed(&output);
        outputs.push(output);
        if !supported {
            break;
        }
    }
    let mut negative = None;
    let mut negative_preparation = None;
    if supported {
        // The control must reject a false dirty assertion on unchanged source.
        let control = source.replace(
            "loaded_from_disk = \"typeck_root\"",
            "except = \"typeck_root\"",
        );
        fs::write(root.join("negative-control.rs"), &control)?;
        for revision in ["bpass1", "bpass2"] {
            let mut command = toolchain.rustc_command();
            command
                .current_dir(&root)
                .args([
                    "negative-control.rs",
                    "--crate-name",
                    "struct_point",
                    "--crate-type",
                    "rlib",
                    "--edition=2021",
                    "-Zquery-dep-graph",
                    "-Zincremental-verify-ich",
                    "-Zhuman-readable-cgu-names",
                    "-Ccodegen-units=16",
                    "--cfg",
                    revision,
                ])
                .arg(format!(
                    "-Cincremental={}",
                    root.join("control-cache").display()
                ))
                .arg("-o")
                .arg(root.join("control.rlib"));
            let output = session.run(&format!("internal-control-{revision}"), &mut command)?;
            if revision == "bpass1" {
                let ok = process_passed(&output);
                negative_preparation = Some(output);
                if !ok {
                    break;
                }
            } else {
                negative = Some(output);
            }
        }
    }
    let control_proved = negative.as_ref().is_some_and(|output| {
        output.status == ProcessStatus::Failure
            && output.stderr.contains("should be dirty but is not")
            && !output.stderr.contains("internal compiler error")
    });
    let passed = supported && control_proved;
    let outcome = if passed {
        Outcome::Pass
    } else if let Some(output) = outputs.iter().find(|output| !process_passed(output)) {
        if output.stderr.contains("unknown unstable option")
            || output.stderr.contains("unknown feature")
            || output.stderr.contains("unrecognized attribute")
        {
            Outcome::Unsupported
        } else {
            Outcome::from_process(output)
        }
    } else {
        Outcome::Unverified
    };
    session.write("internal-assertions.json", &serde_json::json!({"toolchain": toolchain, "outputs": outputs,
        "negative_control": negative, "negative_preparation": negative_preparation, "passed": passed,
        "outcome": outcome,
        "assertions": ["rustc_clean", "loaded_from_disk=typeck_root", "rustc_partition_reused", "rustc_partition_codegened"], "source": source,
    }))?;
    Ok(passed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_preserve_unchanged_remove_and_revert_states() {
        let sequence = builtin_sequence();
        validate_sequence(&sequence).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let mut previous = BTreeMap::new();
        for revision in &sequence.revisions {
            apply_snapshot(temp.path(), &previous, &revision.sources).unwrap();
            for (path, source) in &revision.sources {
                assert_eq!(fs::read_to_string(temp.path().join(path)).unwrap(), *source);
            }
            previous = revision.sources.clone();
        }
        assert_eq!(
            sequence.revisions.first().unwrap().sources,
            sequence.revisions.last().unwrap().sources
        );
        let initial = &sequence.revisions[0].sources;
        assert_eq!(*initial, sequence.revisions[1].sources);
        assert_ne!(*initial, sequence.revisions[2].sources);
    }

    #[test]
    fn removed_source_does_not_survive_replay() {
        let temp = tempfile::tempdir().unwrap();
        let initial = BTreeMap::from([
            ("a.rs".into(), "fn a() {}".into()),
            ("b.rs".into(), "fn b() {}".into()),
        ]);
        let next = BTreeMap::from([("a.rs".into(), "fn a() {}".into())]);
        apply_snapshot(temp.path(), &BTreeMap::new(), &initial).unwrap();
        apply_snapshot(temp.path(), &initial, &next).unwrap();
        assert!(!temp.path().join("b.rs").exists());
        apply_snapshot(temp.path(), &next, &initial).unwrap();
        assert!(temp.path().join("b.rs").is_file());
    }

    #[test]
    fn forward_dependencies_and_source_escape_are_rejected() {
        let mut sequence = builtin_sequence();
        sequence.crates[0].dependencies.push("logic".into());
        assert!(validate_sequence(&sequence).is_err());
        let mut sequence = builtin_sequence();
        sequence.revisions[0]
            .sources
            .insert("../escape.rs".into(), String::new());
        assert!(validate_sequence(&sequence).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_link_cannot_redirect_a_snapshot() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        symlink(external.path(), temp.path().join("crate")).unwrap();
        let sources = BTreeMap::from([("crate/lib.rs".into(), "pub fn value() {}".into())]);
        assert!(apply_snapshot(temp.path(), &BTreeMap::new(), &sources).is_err());
        assert!(!external.path().join("lib.rs").exists());
    }
}
