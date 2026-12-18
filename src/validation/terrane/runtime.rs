use super::super::{Outcome, Session, hash_file, process_passed};
use super::{Artifact, Setup, artifact, write_bytes};
use crate::integer::{Op, apply};
use crate::process::ProcessOutput;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Command;

const PROTOCOL_LIMIT: u64 = 64 * 1024 * 1024;
const OPERATIONS: [(Op, u8); 6] = [
    (Op::Add, 1),
    (Op::Sub, 2),
    (Op::Mul, 3),
    (Op::And, 5),
    (Op::Or, 6),
    (Op::Xor, 7),
];

#[derive(Serialize)]
pub(super) struct RuntimeReport {
    pub outcome: Outcome,
    pub comparisons: u64,
    pub expected_comparisons: u64,
    pub mismatches: u64,
    pub detail: String,
    pub evidence: Vec<Artifact>,
    pub failures: Vec<RuntimeFailure>,
    pub build: Option<ProcessOutput>,
    pub compile: Option<ProcessOutput>,
    pub execution: Option<ProcessOutput>,
    pub scope: &'static str,
}

#[derive(Serialize)]
pub(super) struct RuntimeFailure {
    record: Option<InputRecord>,
    expected_value: Option<u64>,
    observed: String,
    detail: String,
}

#[derive(Clone, Copy, Serialize)]
struct InputRecord {
    id: u64,
    case: u32,
    pair: usize,
    opcode: u8,
    a: u64,
    b: u64,
    operation: Op,
}

impl InputRecord {
    fn fields(self) -> [u64; 6] {
        [
            self.id,
            u64::from(self.case),
            self.pair as u64,
            u64::from(self.opcode),
            self.a,
            self.b,
        ]
    }
}

fn records(seed: u64, cases: u32) -> impl Iterator<Item = InputRecord> {
    (0..cases)
        .flat_map(move |case| {
            crate::case::generate(seed.wrapping_add(u64::from(case)), 3)
                .inputs
                .into_iter()
                .enumerate()
                .flat_map(move |(pair, [a, b])| {
                    OPERATIONS
                        .into_iter()
                        .map(move |(operation, opcode)| InputRecord {
                            id: 0,
                            case,
                            pair,
                            opcode,
                            a,
                            b,
                            operation,
                        })
                })
        })
        .enumerate()
        .map(|(id, mut record)| {
            record.id = id as u64;
            record
        })
}

pub(super) fn run(
    session: &mut Session,
    source: &Path,
    setup: &Setup,
    seed: u64,
    cases: u32,
) -> Result<RuntimeReport> {
    let mut report = RuntimeReport {
        outcome: Outcome::HarnessError,
        comparisons: 0,
        expected_comparisons: 0,
        mismatches: 0,
        detail: String::new(),
        evidence: Vec::new(),
        failures: Vec::new(),
        build: None,
        compile: None,
        execution: None,
        scope: "Sampled agreement for ADD, SUB, MUL, AND, OR, and XOR over u64 operands. This result is not a proof.",
    };
    match execute(session, source, setup, seed, cases, &mut report) {
        Ok(outcome) => report.outcome = outcome,
        Err(error) => {
            report.outcome = Outcome::from_error(&error);
            report.detail = format!("{error:#}");
        }
    }
    Ok(report)
}

fn execute(
    session: &mut Session,
    source: &Path,
    setup: &Setup,
    seed: u64,
    cases: u32,
    report: &mut RuntimeReport,
) -> Result<Outcome> {
    ensure!(
        (1..=64).contains(&cases),
        "The runtime case count must be 1 through 64"
    );
    let workspace = session.root.join("runtime");
    fs::create_dir(&workspace)?;
    for relative in ["home", "tmp"] {
        fs::create_dir(workspace.join(relative))?;
    }
    // Cargo must not read configuration from the caller's source ancestors.
    reject_cargo_configuration(Path::new("/"), &setup.cargo_home)?;
    let rustc = setup.rust_root.join("bin/rustc");
    let cargo = setup.rust_root.join("bin/cargo");
    report.evidence.push(artifact(&rustc)?);
    report.evidence.push(artifact(&cargo)?);
    for (label, tool, argument) in [
        ("runtime-rustc-version", &rustc, "-vV"),
        ("runtime-cargo-version", &cargo, "-V"),
    ] {
        let mut command = command(tool, setup, &workspace)?;
        command.arg(argument);
        let process = session.run(label, &mut command)?;
        let bytes = serde_json::to_vec_pretty(&process)?;
        report.evidence.push(write_bytes(
            session,
            &format!("runtime/{label}.json"),
            &bytes,
        )?);
        if !process_passed(&process) {
            report.detail = format!("The {label} command failed");
            return Ok(Outcome::from_process(&process));
        }
    }
    for relative in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        "LICENSE",
        ".cargo/config.toml",
        "src/lib.rs",
        "src/constant_folding.rs",
        "src/fetch_add.rs",
    ] {
        let path = source.join(relative);
        ensure!(
            fs::metadata(&path)?.len() <= PROTOCOL_LIMIT,
            "A source evidence file exceeds 64 MiB"
        );
        report.evidence.push(write_bytes(
            session,
            &format!("runtime/source/{relative}"),
            &fs::read(&path)?,
        )?);
    }
    report.evidence.push(write_bytes(
        session,
        "runtime/driver.rs",
        include_bytes!("driver.rs"),
    )?);
    let mut input = String::new();
    for record in records(seed, cases) {
        writeln!(
            input,
            "{} {} {} {} {} {}",
            record.id, record.case, record.pair, record.opcode, record.a, record.b
        )?;
        report.expected_comparisons += 1;
    }
    ensure!(
        input.len() as u64 <= PROTOCOL_LIMIT,
        "The input protocol exceeds 64 MiB"
    );
    report
        .evidence
        .push(write_bytes(session, "runtime/input.txt", input.as_bytes())?);
    drop(input);
    let input_path = workspace.join("input.txt");
    let input_hash = hash_file(&input_path)?;
    let lock_hash = hash_file(&source.join("Cargo.lock"))?;
    let target = workspace.join("target");
    let build_stdout = workspace.join("build-stdout.jsonl");
    let mut build = command(&cargo, setup, &workspace)?;
    build.current_dir("/");
    build
        .args([
            "build",
            "--frozen",
            "--offline",
            "--lib",
            "--message-format=json-render-diagnostics",
        ])
        .arg("--config")
        .arg(source.join(".cargo/config.toml"))
        .arg("--manifest-path")
        .arg(source.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target);
    let process = session.run_to_file("terrane-library-build", &mut build, &build_stdout)?;
    let passed = process_passed(&process);
    let outcome = Outcome::from_process(&process);
    report.build = Some(process);
    if build_stdout.try_exists()? {
        report.evidence.push(artifact(&build_stdout)?);
    }
    ensure!(
        hash_file(&source.join("Cargo.lock"))? == lock_hash,
        "The source Cargo.lock changed"
    );
    if !passed {
        report.detail = format!(
            "The original Terrane library build ended with {}. Build evidence remains in the report.",
            outcome.label()
        );
        return Ok(outcome);
    }
    let library = library_outputs(&build_stdout, &target, source)?;
    let library_evidence = report.evidence.len();
    report.evidence.push(artifact(&library.code)?);
    report.evidence.push(artifact(&library.metadata)?);
    let binary = workspace.join("terrane-driver");
    let mut compile = command(&rustc, setup, &workspace)?;
    compile
        .arg(workspace.join("driver.rs"))
        .args([
            "--edition=2024",
            "--crate-name",
            "terrane_lab_driver",
            "-C",
            "debuginfo=0",
        ])
        .arg("--extern")
        .arg(format!("verified_logic={}", library.code.display()))
        .arg("--extern")
        .arg(format!("verified_logic={}", library.metadata.display()));
    for directory in &library.dependency_directories {
        compile
            .arg("-L")
            .arg(format!("dependency={}", directory.display()));
    }
    compile.arg("-o").arg(&binary);
    let process = session.run("terrane-driver-compile", &mut compile)?;
    let passed = process_passed(&process);
    let outcome = Outcome::from_process(&process);
    report.compile = Some(process);
    if !passed {
        report.detail =
            "The std-only driver compile failed. Compile evidence remains in the report.".into();
        return Ok(outcome);
    }
    report.evidence.push(artifact(&binary)?);
    let binary_hash = hash_file(&binary)?;
    let output_path = workspace.join("output.txt");
    let mut driver = command(&binary, setup, &workspace)?;
    driver.arg(&input_path);
    let process = session.run_to_file("terrane-driver-execute", &mut driver, &output_path)?;
    let passed = process_passed(&process);
    let outcome = Outcome::from_process(&process);
    report.execution = Some(process);
    if output_path.try_exists()? {
        report.evidence.push(artifact(&output_path)?);
    }
    ensure!(
        hash_file(&input_path)? == input_hash,
        "The runtime input changed"
    );
    ensure!(
        hash_file(&binary)? == binary_hash,
        "The runtime driver changed"
    );
    for evidence in &report.evidence[library_evidence..library_evidence + 2] {
        ensure!(
            hash_file(&evidence.path)? == evidence.blake3,
            "A Terrane library code or metadata artifact changed"
        );
    }
    if !output_path.try_exists()? {
        ensure!(!passed, "A successful runtime execution has no output");
        report.detail = "The driver stopped before it created output. Execution evidence remains in the report.".into();
        return Ok(outcome);
    }
    if fs::metadata(&output_path)?.len() > PROTOCOL_LIMIT {
        report.detail =
            "The output protocol exceeds 64 MiB. Output evidence remains in the report.".into();
        return Ok(if passed { Outcome::Fail } else { outcome });
    }
    let output_hash = hash_file(&output_path)?;
    compare(&output_path, seed, cases, report)?;
    ensure!(
        hash_file(&output_path)? == output_hash,
        "The runtime output changed"
    );
    let results = serde_json::to_vec_pretty(&serde_json::json!({
        "expected_comparisons": report.expected_comparisons,
        "comparisons": report.comparisons,
        "mismatches": report.mismatches,
        "failures": report.failures,
        "input_blake3": input_hash,
        "output_blake3": output_hash,
    }))?;
    report
        .evidence
        .push(write_bytes(session, "runtime/comparisons.json", &results)?);
    if !passed {
        report.detail = "The Terrane driver execution failed. Partial comparisons and execution evidence remain in the report.".into();
        return Ok(outcome);
    }
    if report.mismatches != 0 || report.comparisons != report.expected_comparisons {
        report.detail = "The arithmetic sample differs or lacks complete valid records. Failure evidence remains in the report.".into();
        return Ok(Outcome::Fail);
    }
    report.detail = format!(
        "All {} concrete comparisons agree across {} generated cases. This result establishes sampled agreement only.",
        report.comparisons, cases,
    );
    Ok(Outcome::Pass)
}

fn command(program: &Path, setup: &Setup, workspace: &Path) -> Result<Command> {
    let mut path = vec![setup.rust_root.join("bin")];
    if let Some(inherited) = std::env::var_os("PATH") {
        path.extend(std::env::split_paths(&inherited));
    }
    let mut command = Command::new(program);
    command
        .env_clear()
        .current_dir(workspace)
        .env("PATH", std::env::join_paths(path)?)
        .env("HOME", workspace.join("home"))
        .env("TMPDIR", workspace.join("tmp"))
        .env("CARGO_HOME", &setup.cargo_home)
        .env("RUSTC", setup.rust_root.join("bin/rustc"))
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_PROFILE_DEV_INCREMENTAL", "false")
        .env("CARGO_PROFILE_DEV_DEBUG", "0")
        .env("CARGO_BUILD_JOBS", "1");
    Ok(command)
}

fn reject_cargo_configuration(workspace: &Path, cargo_home: &Path) -> Result<()> {
    for ancestor in workspace.ancestors() {
        for name in ["config", "config.toml"] {
            let path = ancestor.join(".cargo").join(name);
            ensure!(
                !path.try_exists()?,
                "External Cargo configuration is not permitted: {}",
                path.display()
            );
        }
    }
    for name in ["config", "config.toml"] {
        let path = cargo_home.join(name);
        ensure!(
            !path.try_exists()?,
            "Cargo home configuration is not permitted: {}",
            path.display()
        );
    }
    Ok(())
}

fn compare(output: &Path, seed: u64, cases: u32, report: &mut RuntimeReport) -> Result<()> {
    let mut lines = BufReader::new(fs::File::open(output)?).lines();
    for record in records(seed, cases) {
        let expected = apply(record.operation, record.a, record.b);
        let Some(line) = lines.next() else {
            report.mismatches += 1;
            report.failures.push(RuntimeFailure {
                record: Some(record),
                expected_value: Some(expected),
                observed: String::new(),
                detail: "The output record is absent".into(),
            });
            continue;
        };
        let line = line?;
        let fields = parse_record(&line);
        let detail = match fields {
            None => Some("The output record does not contain eight u64 fields"),
            Some(fields) if fields[..6] != record.fields() => {
                Some("The record identity, order, opcode, or operands differ")
            }
            Some(fields) => match fields[6] {
                0 => {
                    report.comparisons += 1;
                    if fields[7] == expected {
                        None
                    } else {
                        Some("The constant differs from crate::integer::apply")
                    }
                }
                1 => Some("Terrane returned ConstLat::Top instead of a constant"),
                2 => Some("Terrane returned ConstLat::Bottom instead of a constant"),
                3 => Some("The driver rejected an unsupported opcode"),
                _ => Some("The output status is invalid"),
            },
        };
        if let Some(detail) = detail {
            report.mismatches += 1;
            report.failures.push(RuntimeFailure {
                record: Some(record),
                expected_value: Some(expected),
                observed: line.chars().take(512).collect(),
                detail: detail.into(),
            });
        }
    }
    let mut extra_records = 0_u64;
    let mut first_extra = String::new();
    for line in lines {
        let line = line?;
        if extra_records == 0 {
            first_extra = line.chars().take(512).collect();
        }
        extra_records += 1;
    }
    if extra_records != 0 {
        report.mismatches += extra_records;
        report.failures.push(RuntimeFailure {
            record: None, expected_value: None, observed: first_extra,
            detail: format!("The output contains {extra_records} extra records. Complete records remain in output.txt."),
        });
    }
    Ok(())
}

fn parse_record(line: &str) -> Option<[u64; 8]> {
    if line.len() > 512 {
        return None;
    }
    let mut fields = line.split_ascii_whitespace();
    let mut record = [0; 8];
    for value in &mut record {
        *value = fields.next()?.parse().ok()?;
    }
    if fields.next().is_some() {
        None
    } else {
        Some(record)
    }
}

#[derive(Deserialize)]
struct CargoRecord {
    reason: String,
    target: Option<CargoTarget>,
    #[serde(default)]
    filenames: Vec<PathBuf>,
}

#[derive(Deserialize)]
struct CargoTarget {
    name: String,
    src_path: PathBuf,
}

struct LibraryOutputs {
    code: PathBuf,
    metadata: PathBuf,
    dependency_directories: BTreeSet<PathBuf>,
}

fn library_outputs(messages: &Path, target: &Path, source: &Path) -> Result<LibraryOutputs> {
    ensure!(
        fs::metadata(messages)?.len() <= PROTOCOL_LIMIT,
        "The Cargo artifact records exceed their size bound"
    );
    let target = target.canonicalize()?;
    let expected_source = source.join("src/lib.rs");
    let mut dependency_directories = BTreeSet::new();
    let mut library = None;
    for line in BufReader::new(fs::File::open(messages)?).lines() {
        let record: CargoRecord = serde_json::from_str(&line?)?;
        if record.reason != "compiler-artifact" {
            continue;
        }
        let is_library = record.target.as_ref().is_some_and(|artifact| {
            artifact.name == "verified_logic" && artifact.src_path == expected_source
        });
        let mut code = None;
        let mut metadata = None;
        for filename in record.filenames {
            let extension = filename.extension().and_then(|value| value.to_str());
            if !matches!(extension, Some("rlib" | "rmeta" | "dylib" | "so")) {
                continue;
            }
            let filename = filename.canonicalize().with_context(|| {
                format!("Resolve a Cargo library artifact at {}", filename.display())
            })?;
            ensure!(
                filename.starts_with(&target),
                "A Cargo library artifact is outside the owned target"
            );
            let directory = filename
                .parent()
                .context("The Cargo artifact has no parent")?;
            if !dependency_directories.contains(directory) {
                dependency_directories.insert(directory.to_owned());
            }
            if is_library {
                if filename.extension().is_some_and(|value| value == "rlib") {
                    ensure!(
                        code.replace(filename).is_none(),
                        "Cargo reported duplicate Terrane code artifacts"
                    );
                } else if filename.extension().is_some_and(|value| value == "rmeta") {
                    ensure!(
                        metadata.replace(filename).is_none(),
                        "Cargo reported duplicate Terrane metadata artifacts"
                    );
                }
            }
        }
        if is_library {
            ensure!(
                library.is_none(),
                "Cargo reported multiple Terrane library builds"
            );
            library = Some((
                code.context("Cargo reported no Terrane library code")?,
                metadata.context("Cargo reported no full Terrane library metadata")?,
            ));
        }
    }
    let (code, metadata) = library.context("Cargo reported no Terrane library")?;
    Ok(LibraryOutputs {
        code,
        metadata,
        dependency_directories,
    })
}
