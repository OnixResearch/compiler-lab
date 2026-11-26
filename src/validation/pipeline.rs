//! Differential checks for the reused Charon and Eurydice translation pipeline.

pub mod aeneas;

use super::{
    CommonOptions, Outcome, Session, Toolchain, hash_file, process_passed, snapshots, tools,
};
use crate::case::{Case, generate};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const ENTRY: &str = "compiler_lab_probe";
const C_ENTRY: &str = "source_compiler_lab_probe";

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Number of generated probe cases.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=16))]
    pub cases: u32,
    /// First generated case seed.
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    /// Number of generated steps.
    #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u32).range(3..=256))]
    pub size: u32,
    /// Charon binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub charon: Option<PathBuf>,
    /// Eurydice binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub eurydice: Option<PathBuf>,
    /// Aeneas binary. This option enables the Lean translation stages.
    #[arg(long)]
    pub aeneas: Option<PathBuf>,
    /// Prepared Aeneas Lean library project.
    #[arg(long, requires = "aeneas")]
    pub aeneas_project: Option<PathBuf>,
    /// Lake binary for the Aeneas Lean toolchain.
    #[arg(long, requires = "aeneas")]
    pub aeneas_lake: Option<PathBuf>,
    /// Path to the Eurydice glue header.
    #[arg(long)]
    pub glue_header: Option<PathBuf>,
    /// C compiler for generated C.
    #[arg(long, default_value = "cc")]
    pub c_compiler: String,
    /// Retained pipeline report to replay.
    #[arg(long)]
    pub recheck: Option<PathBuf>,
    /// Retained pipeline report to reduce.
    #[arg(long)]
    pub reduce: Option<PathBuf>,
    /// Maximum number of reduction proposals.
    #[arg(long, default_value_t = 64, value_parser = clap::value_parser!(u64).range(1..=1024))]
    pub reduce_budget: u64,
    /// Retained per-case bundle to replay.
    #[arg(long)]
    pub replay_bundle: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct Stage {
    name: String,
    status: String,
    detail: String,
}

#[derive(Debug, Serialize)]
struct Observation {
    case: u64,
    optimization: u8,
    expected: usize,
    observed: Option<usize>,
    matched: bool,
    backend: String,
    mismatch: Option<Mismatch>,
}

#[derive(Debug, Serialize)]
struct Mismatch {
    index: usize,
    input: [u64; 2],
    expected: u64,
    observed: Option<u64>,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    charon_version: String,
    charon_blake3: String,
    eurydice_blake3: String,
    rust_blake3: Option<String>,
    generated_c_blake3: Option<String>,
    aeneas: Vec<aeneas::CaseReport>,
    stages: Vec<Stage>,
    observations: Vec<Observation>,
    failures: Vec<StageFailure>,
    provenance: Vec<CaseProvenance>,
}

#[derive(Debug, Serialize)]
struct CaseProvenance {
    case: u64,
    source: String,
    source_blake3: String,
    llbc: String,
    llbc_blake3: String,
    c: Vec<String>,
    c_blake3: String,
    span_count: usize,
    mapping_status: String,
    mappings: Vec<SpanMapping>,
    rust: Option<FileArtifact>,
    c_binaries: Vec<FileArtifact>,
    headers: Vec<FileArtifact>,
    c_libraries: Vec<FileArtifact>,
    support: Vec<FileArtifact>,
    commands: Vec<FileArtifact>,
}

#[derive(Debug, Serialize)]
struct FileArtifact {
    path: String,
    sha256: String,
}

#[derive(Debug, Serialize)]
struct SpanMapping {
    artifact: String,
    path: String,
    file: Option<String>,
    start: Option<u64>,
    end: Option<u64>,
    origin: String,
    verified: bool,
    source_blake3: Option<String>,
    stale: Option<bool>,
    relationship: String,
}

#[derive(Debug, Serialize)]
struct StageFailure {
    stage: String,
    category: String,
    attribution: String,
    diagnostic: String,
    seed: u64,
    source: String,
    input_blake3: String,
    input: Option<[u64; 2]>,
    expected: Option<u64>,
    observed: Option<u64>,
    tool: String,
    tool_blake3: String,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write(
        "request.json",
        &serde_json::json!({
            "out": options.common.out,
            "toolchain": options.common.toolchain,
            "cases": options.cases,
            "seed": options.seed,
            "size": options.size,
            "charon": options.charon,
            "eurydice": options.eurydice,
            "aeneas": options.aeneas,
            "aeneas_project": options.aeneas_project,
            "aeneas_lake": options.aeneas_lake,
            "glue_header": options.glue_header,
            "c_compiler": options.c_compiler,
            "recheck": options.recheck,
            "reduce": options.reduce,
            "reduce_budget": options.reduce_budget,
            "replay_bundle": options.replay_bundle,
        }),
    )?;
    if let Some(bundle) = &options.replay_bundle {
        return replay_bundle(&mut session, bundle);
    }
    if options.recheck.is_some() && options.reduce.is_some() {
        anyhow::bail!("Use either --recheck or --reduce, not both");
    }
    if let Some(retained) = &options.recheck {
        return replay_pipeline(&mut session, retained, &options);
    }
    if let Some(retained) = &options.reduce {
        return reduce_pipeline(&mut session, retained, &options);
    }
    let charon = tools::locate(options.charon.as_deref(), "charon");
    let eurydice = tools::locate(options.eurydice.as_deref(), "eurydice");
    let c_compiler = resolve_c_compiler(&options.c_compiler);
    let (charon, eurydice, c_compiler) = match (charon, eurydice, c_compiler) {
        (Ok(charon), Ok(eurydice), Ok(c_compiler)) => (charon, eurydice, c_compiler),
        (charon, eurydice, c_compiler) => {
            let errors = [charon.err(), eurydice.err(), c_compiler.err()]
                .into_iter()
                .flatten()
                .map(|error| format!("{error:#}"))
                .collect::<Vec<_>>();
            let detail = errors.first().map(|error| super::sentence(error.clone()));
            session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "outcome": Outcome::Unavailable,
                    "detail": detail,
                    "errors": errors,
                }),
                false,
            )?;
            return Ok(false);
        }
    };
    let charon_version = match tools::version(&mut session, "charon", &charon) {
        Ok(version) => version,
        Err(error) => {
            session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "outcome": Outcome::Unavailable,
                    "detail": super::sentence(format!("{error:#}")),
                    "errors": [format!("{error:#}")],
                }),
                false,
            )?;
            return Ok(false);
        }
    };
    ensure!(
        snapshots::supported_charon(&charon_version),
        "The Charon version {} is not supported",
        charon_version
    );
    let charon_blake3 = hash_file(&charon)?;
    let eurydice_blake3 = hash_file(&eurydice)?;
    let glue_header = match resolve_glue(&eurydice, &options.glue_header) {
        Ok(header) => header,
        Err(error) => {
            session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "outcome": Outcome::Unverified,
                    "error": format!("{error:#}"),
                }),
                false,
            )?;
            return Ok(false);
        }
    };
    let toolchain = Toolchain::resolve(&mut session, &options.common.toolchain)?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Pass,
        charon_version,
        charon_blake3,
        eurydice_blake3,
        rust_blake3: None,
        generated_c_blake3: None,
        aeneas: Vec::new(),
        stages: Vec::new(),
        observations: Vec::new(),
        failures: Vec::new(),
        provenance: Vec::new(),
    };
    let mut passed = true;
    let aeneas = aeneas::Lane::prepare(&mut session, &options);
    for index in 0..options.cases {
        let seed = options
            .seed
            .checked_add(u64::from(index))
            .context("The pipeline seed range is too large")?;
        let case = generate(seed, options.size as usize);
        let expected = case.expected();
        let work = session.root.join("cases").join(format!("{seed:016x}"));
        fs::create_dir_all(&work)?;
        match run_case(
            &mut session,
            &mut report,
            &case,
            &expected,
            &work,
            &charon,
            &eurydice,
            &glue_header,
            &c_compiler,
            &toolchain,
            aeneas.as_ref(),
        ) {
            Ok(true) => {}
            Ok(false) => passed = false,
            Err(error) => {
                report
                    .stages
                    .push(stage("error", "pipeline", &format!("{error:#}")));
                passed = false;
            }
        }
    }
    if !passed {
        report.outcome = Outcome::Fail;
    } else if let Some(outcome) = report
        .aeneas
        .iter()
        .map(|item| item.outcome)
        .find(|outcome| *outcome != Outcome::Pass)
    {
        report.outcome = outcome;
        passed = false;
    }
    session.write("pipeline.json", &report)?;
    session.finish(
        &serde_json::json!({
            "schema": 1,
            "outcome": report.outcome,
            "pipeline": "pipeline.json",
            "observations": report.observations.len(),
        }),
        passed,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_case(
    session: &mut Session,
    report: &mut Report,
    case: &Case,
    expected: &[u64],
    work: &Path,
    charon: &Path,
    eurydice: &Path,
    glue_header: &Path,
    c_compiler: &Path,
    toolchain: &Toolchain,
    aeneas: Option<&std::result::Result<aeneas::Lane, String>>,
) -> Result<bool> {
    let seed = case.seed;
    let probe = case.to_rust_probe(ENTRY);
    let support = work.join("support");
    fs::create_dir_all(&support)?;
    let glue_copy = support.join("eurydice_glue.h");
    fs::copy(glue_header, &glue_copy)
        .with_context(|| format!("Copy the glue header {}", glue_header.display()))?;
    let charon_arguments = if aeneas.is_some() {
        aeneas::CHARON_ARGUMENTS
    } else {
        &["--rustc-arg=--crate-type=lib", "--preset=eurydice"]
    };
    let (llbc_path, root) = match snapshots::write_charon_llbc(
        session,
        charon,
        &report.charon_version,
        probe.as_bytes(),
        &work.join("charon"),
        &format!("pipeline-{seed:016x}-charon"),
        charon_arguments,
    ) {
        Ok(value) => value,
        Err(error) => {
            let error_text = error.to_string();
            report.failures.push(StageFailure {
                stage: "charon".to_owned(),
                category: charon_failure_category(&error_text).to_owned(),
                attribution: "localized".to_owned(),
                diagnostic: first_line(&error_text),
                seed,
                source: work
                    .join("charon/source.rs")
                    .strip_prefix(&session.root)
                    .map(|path| path.display().to_string())
                    .unwrap_or_default(),
                input_blake3: blake3::hash(probe.as_bytes()).to_hex().to_string(),
                input: None,
                expected: None,
                observed: None,
                tool: report.charon_version.clone(),
                tool_blake3: report.charon_blake3.clone(),
            });
            return Ok(false);
        }
    };
    let llbc = root
        .get("charon_version")
        .and_then(|version| version.as_str())
        .context("Charon output has no version")?;
    report.stages.push(stage(
        "pass",
        "charon",
        &format!("Charon {llbc} produced LLBC"),
    ));
    if let Some(lane) = aeneas {
        let result = aeneas::run(session, lane, case, expected, work);
        for item in &result.stages {
            report
                .stages
                .push(stage(&item.status, &item.name, &item.detail));
        }
        for item in &result.observations {
            report.observations.push(Observation {
                case: seed,
                optimization: 0,
                expected: expected.len(),
                observed: item.values.as_ref().map(Vec::len),
                matched: item.matched,
                backend: item.backend.clone(),
                mismatch: None,
            });
        }
        report.aeneas.push(result);
    }
    let c_output = work.join("c");
    fs::create_dir_all(&c_output)?;
    let mut command = Command::new(eurydice);
    command
        .arg(work.join("charon/input.llbc"))
        .arg("--output")
        .arg(&c_output);
    let output = session.run(&format!("pipeline-{seed:016x}-eurydice"), &mut command)?;
    ensure!(
        process_passed(&output),
        "Eurydice failed: {}",
        first_stderr(&output)
    );
    report.stages.push(stage(
        "pass",
        "eurydice",
        &format!("Eurydice {} produced C", eurydice.display()),
    ));
    let mut generated = Vec::new();
    collect_c(&c_output, &mut generated)?;
    generated.sort();
    ensure!(!generated.is_empty(), "Eurydice produced no C files");
    let mut headers = Vec::new();
    collect_headers(&c_output, &mut headers)?;
    headers.sort();
    let mut generated_hashes = String::new();
    for path in &generated {
        generated_hashes.push_str(&hash_file(path)?);
    }
    report.generated_c_blake3 = Some(
        blake3::hash(generated_hashes.as_bytes())
            .to_hex()
            .to_string(),
    );
    report.stages.push(stage(
        "pass",
        "c-output",
        &format!("{} generated C files", generated.len()),
    ));
    let session_root = session.root.clone();
    let relative = |path: &Path| {
        path.strip_prefix(&session_root)
            .map(|path| path.display().to_string())
            .unwrap_or_default()
    };
    let source_blake3 = blake3::hash(probe.as_bytes()).to_hex().to_string();
    let mut mappings = Vec::new();
    collect_spans(&root, "", &source_blake3, &mut mappings);
    for path in &generated {
        collect_c_lines(path, &relative(path), &mut mappings)?;
    }
    classify_mappings(&mut mappings);
    let span_count = mappings.len();
    report.provenance.push(CaseProvenance {
        case: seed,
        source: relative(&work.join("charon/source.rs")),
        source_blake3,
        llbc: relative(&llbc_path),
        llbc_blake3: hash_file(&llbc_path)?,
        c: generated.iter().map(|path| relative(path)).collect(),
        c_blake3: report.generated_c_blake3.clone().unwrap_or_default(),
        span_count,
        rust: None,
        c_binaries: Vec::new(),
        headers: Vec::new(),
        c_libraries: Vec::new(),
        support: vec![FileArtifact {
            path: relative(&glue_copy),
            sha256: hash_file(&glue_copy)?,
        }],
        commands: Vec::new(),
        mapping_status: if mappings.iter().any(|mapping| mapping.stale == Some(true)) {
            "stale".to_owned()
        } else if mappings
            .iter()
            .any(|mapping| mapping.relationship == "ambiguous")
        {
            "ambiguous".to_owned()
        } else if mappings
            .iter()
            .any(|mapping| mapping.relationship == "merged")
        {
            "merged".to_owned()
        } else if span_count == 0 {
            "unavailable".to_owned()
        } else {
            "tool_supplied".to_owned()
        },
        mappings,
    });
    let rust = rust_observation(session, toolchain, case, work, &probe, expected, seed)?;
    report.rust_blake3 = rust.blake3.clone();
    if let Some(entry) = report
        .provenance
        .iter_mut()
        .find(|entry| entry.case == seed)
    {
        entry.rust = rust.blake3.as_ref().map(|hash| FileArtifact {
            path: relative(&work.join("rust-program")),
            sha256: hash.clone(),
        });
    }
    if !rust.observation.matched {
        let detail = rust
            .observation
            .mismatch
            .as_ref()
            .map(|mismatch| {
                format!(
                    "Rust reference expected {} observed {} at input [{}, {}]",
                    mismatch.expected,
                    mismatch.observed.unwrap_or(0),
                    mismatch.input[0],
                    mismatch.input[1]
                )
            })
            .unwrap_or_else(|| "Rust reference output length mismatch".to_owned());
        report.failures.push(StageFailure {
            stage: "reference".to_owned(),
            category: "reference_disagreement".to_owned(),
            attribution: "localized".to_owned(),
            diagnostic: detail,
            seed,
            source: relative(&work.join("charon/source.rs")),
            input_blake3: blake3::hash(probe.as_bytes()).to_hex().to_string(),
            input: rust
                .observation
                .mismatch
                .as_ref()
                .map(|mismatch| mismatch.input),
            expected: rust
                .observation
                .mismatch
                .as_ref()
                .map(|mismatch| mismatch.expected),
            observed: rust
                .observation
                .mismatch
                .as_ref()
                .and_then(|mismatch| mismatch.observed),
            tool: toolchain.rustc.display().to_string(),
            tool_blake3: toolchain.rustc_blake3.clone(),
        });
        report.observations.push(rust.observation);
        return Ok(false);
    }
    report.observations.push(rust.observation);
    let harness = work.join("compiler_lab_harness.c");
    fs::write(&harness, c_harness(case))?;
    let mut matched = true;
    for optimization in [0_u8, 2] {
        let observation = match c_observation(
            session,
            c_compiler,
            optimization,
            work,
            &harness,
            &generated,
            glue_header,
            case,
            expected,
        ) {
            Ok(observation) => observation,
            Err(error) => {
                let error_text = error.to_string();
                report.failures.push(StageFailure {
                    stage: "c-execution".to_owned(),
                    category: c_failure_category(&error_text).to_owned(),
                    attribution: "localized".to_owned(),
                    diagnostic: first_line(&error_text),
                    seed,
                    source: relative(&work.join("charon/source.rs")),
                    input_blake3: blake3::hash(probe.as_bytes()).to_hex().to_string(),
                    input: None,
                    expected: None,
                    observed: None,
                    tool: c_compiler.display().to_string(),
                    tool_blake3: hash_file(c_compiler)?,
                });
                return Ok(false);
            }
        };
        matched &= observation.matched;
        if !observation.matched {
            let detail = observation
                .mismatch
                .as_ref()
                .map(|mismatch| {
                    format!(
                        "C O{} expected {} observed {} at input [{}, {}]",
                        optimization,
                        mismatch.expected,
                        mismatch.observed.unwrap_or(0),
                        mismatch.input[0],
                        mismatch.input[1]
                    )
                })
                .unwrap_or_else(|| format!("C O{optimization} output length mismatch"));
            report.failures.push(StageFailure {
                stage: "c-execution".to_owned(),
                category: "execution_disagreement".to_owned(),
                attribution: "localized".to_owned(),
                diagnostic: detail,
                seed,
                source: work
                    .join("charon/source.rs")
                    .strip_prefix(&session.root)
                    .map(|path| path.display().to_string())
                    .unwrap_or_default(),
                input_blake3: blake3::hash(probe.as_bytes()).to_hex().to_string(),
                input: observation.mismatch.as_ref().map(|mismatch| mismatch.input),
                expected: observation
                    .mismatch
                    .as_ref()
                    .map(|mismatch| mismatch.expected),
                observed: observation
                    .mismatch
                    .as_ref()
                    .and_then(|mismatch| mismatch.observed),
                tool: c_compiler.display().to_string(),
                tool_blake3: hash_file(c_compiler)?,
            });
        }
        report.observations.push(observation);
    }
    if let Some(entry) = report
        .provenance
        .iter_mut()
        .find(|entry| entry.case == seed)
    {
        let prefix = format!("pipeline-{seed:016x}");
        let mut command_paths = Vec::new();
        if let Ok(entries) = fs::read_dir(session.root.join("commands")) {
            for item in entries {
                let item = item?;
                let name = item.file_name().to_string_lossy().to_string();
                if name.contains(&prefix) {
                    for file in ["command.json", "process.json"] {
                        let path = item.path().join(file);
                        if path.is_file() {
                            command_paths.push(path);
                        }
                    }
                }
            }
        }
        command_paths.sort();
        for path in command_paths {
            entry.commands.push(FileArtifact {
                path: relative(&path),
                sha256: hash_file(&path)?,
            });
        }
        for optimization in [0_u8, 2] {
            let binary = work.join(format!("c-program-o{optimization}"));
            if binary.is_file() {
                entry.c_binaries.push(FileArtifact {
                    path: relative(&binary),
                    sha256: hash_file(&binary)?,
                });
            }
            let library = work.join(format!("libcase-o{optimization}.a"));
            if library.is_file() {
                entry.c_libraries.push(FileArtifact {
                    path: relative(&library),
                    sha256: hash_file(&library)?,
                });
            }
        }
        for header in &headers {
            entry.headers.push(FileArtifact {
                path: relative(header),
                sha256: hash_file(header)?,
            });
        }
    }
    if let Some(entry) = report.provenance.iter().find(|entry| entry.case == seed) {
        let bundle = serde_json::json!({
            "schema": 1,
            "case": seed,
            "charon_version": report.charon_version,
            "charon_blake3": report.charon_blake3,
            "eurydice_blake3": report.eurydice_blake3,
            "rustc_version": toolchain.version,
            "rustc_blake3": toolchain.rustc_blake3,
            "c_compiler": c_compiler.display().to_string(),
            "c_compiler_blake3": hash_file(c_compiler)?,
            "entry": C_ENTRY,
            "abi": "u64,u64->u64",
            "seed": seed,
            "steps": case.steps.len(),
            "inputs": case.inputs,
            "expected": expected,
            "artifacts": entry,
        });
        fs::write(
            work.join("bundle.json"),
            serde_json::to_vec_pretty(&bundle)?,
        )?;
    }
    Ok(matched && rust_matched(&report.observations, seed))
}

struct RustObservation {
    observation: Observation,
    blake3: Option<String>,
}

fn rust_observation(
    session: &mut Session,
    toolchain: &Toolchain,
    case: &Case,
    work: &Path,
    probe: &str,
    expected: &[u64],
    seed: u64,
) -> Result<RustObservation> {
    let probe_path = work.join("probe.rs");
    fs::write(&probe_path, probe)?;
    let harness = work.join("rust_harness.rs");
    fs::write(
        &harness,
        format!(
            "include!(\"probe.rs\");\nfn main() {{\n    let inputs: &[[u64; 2]] = &[\n{}    ];\n    for &[a, b] in inputs {{\n        println!(\"{{}}\", {ENTRY}(std::hint::black_box(a), std::hint::black_box(b)));\n    }}\n}}\n",
            case.inputs
                .iter()
                .map(|[a, b]| format!("        [{a}u64, {b}u64],\n"))
                .collect::<String>()
        ),
    )?;
    let binary = work.join("rust-program");
    let mut build = toolchain.rustc_command();
    build
        .args(["--edition=2021", "-O", "-o"])
        .arg(&binary)
        .arg(&harness);
    let output = session.run(&format!("pipeline-{seed:016x}-rust-build"), &mut build)?;
    ensure!(
        process_passed(&output),
        "The Rust harness did not compile: {}",
        first_stderr(&output)
    );
    let mut run = Command::new(&binary);
    let output = session.run(&format!("pipeline-{seed:016x}-rust-run"), &mut run)?;
    ensure!(
        process_passed(&output),
        "The Rust harness did not execute: {}",
        first_stderr(&output)
    );
    let observed = parse_values(&output.stdout)?;
    let matched = observed.as_deref() == Some(expected);
    Ok(RustObservation {
        observation: Observation {
            case: seed,
            optimization: 0,
            expected: expected.len(),
            observed: observed.as_ref().map(Vec::len),
            matched,
            backend: "rustc-o".to_owned(),
            mismatch: observed
                .as_deref()
                .and_then(|values| observation_mismatch(case, expected, values)),
        },
        blake3: Some(hash_file(&binary)?),
    })
}

#[allow(clippy::too_many_arguments)]
fn c_observation(
    session: &mut Session,
    compiler: &Path,
    optimization: u8,
    work: &Path,
    harness: &Path,
    generated: &[PathBuf],
    glue_header: &Path,
    case: &Case,
    expected: &[u64],
) -> Result<Observation> {
    let binary = work.join(format!("c-program-o{optimization}"));
    let include = glue_header
        .parent()
        .context("The glue header has no parent")?;
    let library = work.join(format!("libcase-o{optimization}.a"));
    let mut objects = Vec::new();
    for (index, source) in generated.iter().enumerate() {
        let object = work.join(format!("case-o{optimization}-{index}.o"));
        let mut build = Command::new(compiler);
        build
            .current_dir(work)
            .args(["-std=c11"])
            .arg(format!("-O{optimization}"))
            .arg("-I")
            .arg(include)
            .arg("-c")
            .arg(source)
            .arg("-o")
            .arg(&object);
        let output = session.run(
            &format!(
                "pipeline-{:016x}-c-object-o{optimization}-{index}",
                case.seed
            ),
            &mut build,
        )?;
        ensure!(
            process_passed(&output),
            "The generated C did not compile at O{optimization}: {} ({})",
            first_stderr(&output),
            output.status.label()
        );
        objects.push(object);
    }
    let mut archive = Command::new("ar");
    archive
        .current_dir(work)
        .arg("rcs")
        .arg(&library)
        .args(&objects);
    let output = session.run(
        &format!("pipeline-{:016x}-c-archive-o{optimization}", case.seed),
        &mut archive,
    )?;
    ensure!(
        process_passed(&output),
        "The generated C did not archive at O{optimization}: {} ({})",
        first_stderr(&output),
        output.status.label()
    );
    let mut command = Command::new(compiler);
    command
        .current_dir(work)
        .args(["-std=c11"])
        .arg(format!("-O{optimization}"))
        .arg("-I")
        .arg(include)
        .arg(harness)
        .arg(&library)
        .arg("-o")
        .arg(&binary);
    let output = session.run(
        &format!("pipeline-{:016x}-c-link-o{optimization}", case.seed),
        &mut command,
    )?;
    ensure!(
        process_passed(&output),
        "The generated C did not link at O{optimization}: {} ({})",
        first_stderr(&output),
        output.status.label()
    );
    let mut run = Command::new(&binary);
    let output = session.run(
        &format!("pipeline-{:016x}-c-run-o{optimization}", case.seed),
        &mut run,
    )?;
    ensure!(
        process_passed(&output),
        "The generated C did not execute at O{optimization}: {} ({})",
        first_stderr(&output),
        output.status.label()
    );
    let observed = parse_values(&output.stdout)?;
    let matched = observed.as_deref() == Some(expected);
    let mismatch = observed
        .as_deref()
        .and_then(|values| observation_mismatch(case, expected, values));
    Ok(Observation {
        case: case.seed,
        optimization,
        expected: expected.len(),
        matched,
        observed: observed.as_ref().map(Vec::len),
        backend: format!("eurydice-c-o{optimization}"),
        mismatch,
    })
}

fn observation_mismatch(case: &Case, expected: &[u64], observed: &[u64]) -> Option<Mismatch> {
    expected
        .iter()
        .zip(observed.iter())
        .enumerate()
        .find_map(|(index, (expected, observed))| {
            (expected != observed).then(|| Mismatch {
                index,
                input: case.inputs.get(index).copied().unwrap_or([0, 0]),
                expected: *expected,
                observed: Some(*observed),
            })
        })
}

fn rust_matched(observations: &[Observation], seed: u64) -> bool {
    observations
        .iter()
        .find(|item| item.case == seed && item.backend == "rustc-o")
        .is_some_and(|item| item.matched)
}

fn stage(status: &str, name: &str, detail: &str) -> Stage {
    Stage {
        name: name.to_owned(),
        status: status.to_owned(),
        detail: detail.to_owned(),
    }
}

fn resolve_c_compiler(name: &str) -> Result<PathBuf> {
    ensure!(!name.is_empty(), "The C compiler name is empty");
    if name.contains(['/', '\\']) {
        tools::locate(Some(Path::new(name)), "C compiler")
    } else {
        tools::locate(None, name)
    }
}

fn resolve_glue(eurydice: &Path, explicit: &Option<PathBuf>) -> Result<PathBuf> {
    if let Some(header) = explicit {
        ensure!(header.is_file(), "The glue header does not exist");
        return Ok(header.clone());
    }
    let mut candidates = Vec::new();
    if let Some(parent) = eurydice.parent() {
        candidates.push(parent.join("include/eurydice_glue.h"));
        candidates.push(parent.join("../include/eurydice_glue.h"));
        candidates.push(parent.join("eurydice_glue.h"));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    anyhow::bail!("The glue header is not available. Use --glue-header")
}

fn collect_headers(directory: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(directory)
        .with_context(|| format!("Read the generated headers at {}", directory.display()))?
    {
        let path = entry?.path();
        if path.is_dir() {
            collect_headers(&path, files)?;
        } else if path.extension().is_some_and(|extension| extension == "h") {
            files.push(path);
        }
    }
    Ok(())
}

fn collect_c(directory: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(directory)
        .with_context(|| format!("Read the generated C at {}", directory.display()))?
    {
        let path = entry?.path();
        if path.is_dir() {
            collect_c(&path, files)?;
        } else if path.extension().is_some_and(|extension| extension == "c") {
            files.push(path);
        }
    }
    Ok(())
}

fn parse_values(stdout: &str) -> Result<Option<Vec<u64>>> {
    let values = stdout
        .split_whitespace()
        .map(str::parse::<u64>)
        .collect::<std::result::Result<Vec<_>, _>>();
    Ok(values.ok())
}

fn fresh_report(charon_version: &str, charon_blake3: &str, eurydice_blake3: &str) -> Report {
    Report {
        schema: 1,
        outcome: Outcome::Pass,
        charon_version: charon_version.to_owned(),
        charon_blake3: charon_blake3.to_owned(),
        eurydice_blake3: eurydice_blake3.to_owned(),
        rust_blake3: None,
        generated_c_blake3: None,
        aeneas: Vec::new(),
        stages: Vec::new(),
        observations: Vec::new(),
        failures: Vec::new(),
        provenance: Vec::new(),
    }
}

fn reduce_c_execution(
    session: &mut Session,
    options: &Options,
    retained: &serde_json::Value,
    failure: &serde_json::Value,
    seed: u64,
    original_size: usize,
) -> Result<bool> {
    ensure!(
        failure.get("category").and_then(serde_json::Value::as_str)
            == Some("execution_disagreement"),
        "The retained C failure is not an execution disagreement"
    );
    let input: [u64; 2] = serde_json::from_value(
        failure
            .get("input")
            .cloned()
            .context("The retained C failure has no input")?,
    )
    .context("Decode the retained C failure input")?;
    let expected = failure
        .get("expected")
        .and_then(serde_json::Value::as_u64)
        .context("The retained C failure has no expected value")?;
    let observed = failure
        .get("observed")
        .and_then(serde_json::Value::as_u64)
        .context("The retained C failure has no observed value")?;
    let mut case = generate(seed, original_size);
    case.inputs = vec![input];
    let expected_values = case.expected();
    ensure!(
        expected_values.first() == Some(&expected),
        "The reduced input does not keep the original expected value"
    );
    let changed_probe = case.to_rust_probe(ENTRY);
    let original_source_matches = blake3::hash(changed_probe.as_bytes()).to_hex().to_string()
        == failure
            .get("input_blake3")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
    let charon = tools::locate(options.charon.as_deref(), "charon")?;
    let charon_version = tools::version(session, "charon", &charon)?;
    ensure!(
        snapshots::supported_charon(&charon_version),
        "The Charon version {} is not supported",
        charon_version
    );
    let charon_blake3 = hash_file(&charon)?;
    let eurydice = tools::locate(options.eurydice.as_deref(), "eurydice")?;
    let eurydice_blake3 = hash_file(&eurydice)?;
    let c_compiler = resolve_c_compiler(&options.c_compiler)?;
    let c_blake3 = hash_file(&c_compiler)?;
    let glue = resolve_glue(&eurydice, &options.glue_header)?;
    let toolchain = Toolchain::resolve(session, &options.common.toolchain)?;
    let tool_matches = failure
        .get("tool_blake3")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|hash| hash == c_blake3)
        && retained
            .get("charon_blake3")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|hash| hash == charon_blake3)
        && retained
            .get("eurydice_blake3")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|hash| hash == eurydice_blake3);
    let matches = |item: &StageFailure| {
        item.input == Some(input)
            && item.expected == Some(expected)
            && item.observed == Some(observed)
    };
    let mut first = fresh_report(&charon_version, &charon_blake3, &eurydice_blake3);
    run_case(
        session,
        &mut first,
        &case,
        &expected_values,
        &session.root.join("reduced/input"),
        &charon,
        &eurydice,
        &glue,
        &c_compiler,
        &toolchain,
        None,
    )?;
    let first_failure = first
        .failures
        .iter()
        .find(|item| item.stage == "c-execution");
    let first_match = first_failure.is_some_and(matches);
    let source = first_failure.map(|item| item.source.clone());
    let mut final_report = fresh_report(&charon_version, &charon_blake3, &eurydice_blake3);
    run_case(
        session,
        &mut final_report,
        &case,
        &expected_values,
        &session.root.join("reduced/final"),
        &charon,
        &eurydice,
        &glue,
        &c_compiler,
        &toolchain,
        None,
    )?;
    let final_failure = final_report
        .failures
        .iter()
        .find(|item| item.stage == "c-execution");
    let final_match = final_failure.is_some_and(matches);
    let passed = tool_matches && original_source_matches && first_match && final_match;
    let outcome = if passed {
        Outcome::Pass
    } else {
        Outcome::Unverified
    };
    let source_blake3 = blake3::hash(changed_probe.as_bytes()).to_hex().to_string();
    let reduction = serde_json::json!({
        "schema": 1,
        "outcome": outcome,
        "stage": "c-execution",
        "seed": seed,
        "original_size": original_size,
        "input": input,
        "expected": expected,
        "observed": observed,
        "reduced_inputs": [input],
        "proposals": [{"inputs": [input], "matched": first_match}],
        "tool_matches": tool_matches,
        "attribution": if passed { "reproduced" } else { "unverified" },
        "original_source_matches": original_source_matches,
        "source": source,
        "source_blake3": source_blake3,
        "final_mismatch": final_failure.map(|item| serde_json::json!({
            "input": item.input,
            "expected": item.expected,
            "observed": item.observed,
        })),
        "final_matches": final_match,
        "detail": if passed {
            "The reduced C disagreement replayed"
        } else {
            "The reduced C disagreement did not replay"
        },
    });
    session.write("reduction.json", &reduction)?;
    session.finish(
        &serde_json::json!({
            "schema": 1,
            "outcome": outcome,
            "reduction": "reduction.json",
        }),
        passed,
    )
}

fn reduce_pipeline(session: &mut Session, retained: &Path, options: &Options) -> Result<bool> {
    let report: serde_json::Value = serde_json::from_slice(
        &fs::read(retained.join("pipeline.json"))
            .with_context(|| format!("Read the retained pipeline at {}", retained.display()))?,
    )
    .context("Decode the retained pipeline report")?;
    let failure = report
        .get("failures")
        .and_then(serde_json::Value::as_array)
        .and_then(|items| items.first())
        .context("The retained pipeline has no stage failure")?;
    let stage = failure
        .get("stage")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let seed = failure
        .get("seed")
        .and_then(serde_json::Value::as_u64)
        .context("The retained failure has no seed")?;
    let original = failure
        .get("diagnostic")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let target = diagnostic_signature(original);
    let request: serde_json::Value = serde_json::from_slice(
        &fs::read(retained.join("request.json"))
            .with_context(|| format!("Read the retained request at {}", retained.display()))?,
    )
    .context("Decode the retained request")?;
    let original_size = request
        .get("size")
        .and_then(serde_json::Value::as_u64)
        .context("The retained request has no size")? as usize;
    if stage == "c-execution" {
        return reduce_c_execution(session, options, &report, failure, seed, original_size);
    }
    ensure!(
        stage == "charon",
        "The retained failure is not a supported stage"
    );
    ensure!(
        failure.get("category").and_then(serde_json::Value::as_str) == Some("translator_crash"),
        "The retained Charon failure is not a translator crash"
    );
    let original_probe = generate(seed, original_size).to_rust_probe(ENTRY);
    let original_hash = blake3::hash(original_probe.as_bytes()).to_hex().to_string();
    let original_source_matches = original_hash
        == failure
            .get("input_blake3")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
    let charon = tools::locate(options.charon.as_deref(), "charon")?;
    let charon_version = tools::version(session, "charon", &charon)?;
    ensure!(
        snapshots::supported_charon(&charon_version),
        "The Charon version {} is not supported",
        charon_version
    );
    let charon_blake3 = hash_file(&charon)?;
    let recorded_tool = failure
        .get("tool")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let recorded_tool_hash = failure
        .get("tool_blake3")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let tool_matches = recorded_tool == charon_version && recorded_tool_hash == charon_blake3;
    let mut proposals = Vec::new();
    let mut reduced = None;
    for size in 3..original_size {
        if proposals.len() as u64 >= options.reduce_budget {
            break;
        }
        let case = generate(seed, size);
        let probe = case.to_rust_probe(ENTRY);
        let work = session.root.join(format!("reduced/proposal-{size}"));
        let diagnostic =
            charon_failure(session, &charon, &charon_version, probe.as_bytes(), &work)?;
        let crashed = diagnostic.is_some();
        let matches = diagnostic
            .as_deref()
            .map(diagnostic_signature)
            .is_some_and(|signature| signature == target);
        proposals.push(serde_json::json!({
            "size": size,
            "crashed": crashed,
            "matches": matches,
            "diagnostic": diagnostic,
        }));
        if matches {
            reduced = Some((size, probe, diagnostic.unwrap_or_default()));
            break;
        }
    }
    let mut final_match = false;
    let mut replayed = String::new();
    let mut reduced_size = None;
    let mut source_blake3 = String::new();
    if let Some((size, probe, diagnostic)) = reduced {
        reduced_size = Some(size);
        source_blake3 = blake3::hash(probe.as_bytes()).to_hex().to_string();
        let source = session.root.join("reduced/source.rs");
        if let Some(parent) = source.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&source, &probe)?;
        let replay = charon_failure(
            session,
            &charon,
            &charon_version,
            probe.as_bytes(),
            &session.root.join("reduced/replay"),
        )?;
        replayed = replay
            .clone()
            .unwrap_or_else(|| "Charon produced LLBC".to_owned());
        final_match = replay
            .as_deref()
            .map(diagnostic_signature)
            .is_some_and(|signature| signature == target);
        let _ = diagnostic;
    }
    let passed = tool_matches && original_source_matches && final_match;
    let outcome = if passed {
        Outcome::Pass
    } else {
        Outcome::Unverified
    };
    let reduction = serde_json::json!({
        "schema": 1,
        "outcome": outcome,
        "stage": "charon",
        "seed": seed,
        "original_size": original_size,
        "reduced_size": reduced_size,
        "budget": options.reduce_budget,
        "tool_matches": tool_matches,
        "attribution": if passed { "reproduced" } else { "unverified" },
        "original_source_matches": original_source_matches,
        "source": reduced_size.map(|_| "reduced/source.rs"),
        "source_blake3": if reduced_size.is_some() { Some(source_blake3) } else { None },
        "original_diagnostic": original,
        "replayed_diagnostic": replayed,
        "tool": charon_version,
        "tool_blake3": charon_blake3,
        "final_replay_matches": final_match,
        "proposals": proposals,
        "detail": if passed {
            "The reduced Charon failure replayed"
        } else {
            "The reduced Charon failure did not replay"
        },
    });
    session.write("reduction.json", &reduction)?;
    session.finish(
        &serde_json::json!({
            "schema": 1,
            "outcome": outcome,
            "reduction": "reduction.json",
        }),
        passed,
    )
}

fn charon_failure(
    session: &mut Session,
    charon: &Path,
    version: &str,
    bytes: &[u8],
    work: &Path,
) -> Result<Option<String>> {
    match snapshots::write_charon_llbc(
        session,
        charon,
        version,
        bytes,
        work,
        "pipeline-reduce-charon",
        &["--rustc-arg=--crate-type=lib", "--preset=eurydice"],
    ) {
        Ok(_) => Ok(None),
        Err(error) => Ok(Some(first_line(&error.to_string()))),
    }
}

fn verify_bundle_artifact(
    root: &Path,
    label: &str,
    path: &str,
    recorded: &str,
    checks: &mut Vec<serde_json::Value>,
) -> Result<()> {
    let full = root.join(path);
    let actual = if full.is_file() {
        hash_file(&full)?
    } else {
        String::new()
    };
    let matches = actual == recorded;
    checks.push(serde_json::json!({
        "label": label,
        "path": path,
        "matches": matches,
        "recorded_sha256": recorded,
        "actual_sha256": actual,
    }));
    Ok(())
}

fn replay_bundle(session: &mut Session, bundle_path: &Path) -> Result<bool> {
    let bundle: serde_json::Value = serde_json::from_slice(
        &fs::read(bundle_path)
            .with_context(|| format!("Read the retained bundle {}", bundle_path.display()))?,
    )
    .context("Decode the retained bundle")?;
    let root = bundle_path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .context("The bundle has no case root")?;
    let artifacts = bundle
        .get("artifacts")
        .context("The bundle has no artifacts")?;
    let expected: Vec<u64> = serde_json::from_value(
        bundle
            .get("expected")
            .cloned()
            .context("The bundle has no expected values")?,
    )
    .context("Decode the bundle expected values")?;
    let mut checks = Vec::new();
    for (label, path_field, hash_field) in [
        ("source", "source", "source_blake3"),
        ("llbc", "llbc", "llbc_blake3"),
    ] {
        if let (Some(path), Some(hash)) = (
            artifacts
                .get(path_field)
                .and_then(serde_json::Value::as_str),
            artifacts
                .get(hash_field)
                .and_then(serde_json::Value::as_str),
        ) {
            verify_bundle_artifact(root, label, path, hash, &mut checks)?;
        }
    }
    if let Some(rust) = artifacts.get("rust") {
        if let (Some(path), Some(hash)) = (
            rust.get("path").and_then(serde_json::Value::as_str),
            rust.get("sha256").and_then(serde_json::Value::as_str),
        ) {
            verify_bundle_artifact(root, "rust", path, hash, &mut checks)?;
        }
    }
    for category in [
        "c_binaries",
        "headers",
        "c_libraries",
        "support",
        "commands",
    ] {
        if let Some(items) = artifacts
            .get(category)
            .and_then(serde_json::Value::as_array)
        {
            for item in items {
                if let (Some(path), Some(hash)) = (
                    item.get("path").and_then(serde_json::Value::as_str),
                    item.get("sha256").and_then(serde_json::Value::as_str),
                ) {
                    verify_bundle_artifact(root, category, path, hash, &mut checks)?;
                }
            }
        }
    }
    let all_match = checks
        .iter()
        .all(|check| check["matches"].as_bool() == Some(true));
    let consumer = artifacts
        .get("c_binaries")
        .and_then(serde_json::Value::as_array)
        .and_then(|items| items.first())
        .context("The bundle has no consumer binary")?;
    let consumer_path = root.join(
        consumer
            .get("path")
            .and_then(serde_json::Value::as_str)
            .context("The bundle consumer has no path")?,
    );
    let consumer_hash = consumer
        .get("sha256")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let consumer_matches = consumer_path.is_file() && hash_file(&consumer_path)? == consumer_hash;
    let clean = session.root.join("consumer");
    fs::create_dir_all(&clean)?;
    let copied = clean.join("consumer");
    if consumer_path.is_file() {
        fs::copy(&consumer_path, &copied)?;
    }
    let (observed, consumer_exit) = if copied.is_file() {
        let mut command = Command::new(&copied);
        command.current_dir(&clean);
        let output = session.run("replay-consumer", &mut command)?;
        (
            parse_values(&output.stdout)?,
            Some(output.status.label().to_owned()),
        )
    } else {
        (None, None)
    };
    let matched = observed.as_deref() == Some(expected.as_slice());
    let entry = bundle
        .get("entry")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let abi = bundle
        .get("abi")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let mut entry_declared = false;
    let mut abi_declared = false;
    if let Some(headers) = artifacts
        .get("headers")
        .and_then(serde_json::Value::as_array)
    {
        for header in headers {
            if let Some(path) = header.get("path").and_then(serde_json::Value::as_str) {
                if let Ok(text) = fs::read_to_string(root.join(path)) {
                    entry_declared |= !entry.is_empty() && text.contains(entry);
                    abi_declared |= !abi.is_empty() && text.contains("uint64_t");
                }
            }
        }
    }
    let passed = all_match
        && consumer_matches
        && consumer_exit.is_some()
        && matched
        && entry_declared
        && abi_declared;
    let outcome = if passed { Outcome::Pass } else { Outcome::Fail };
    let replay = serde_json::json!({
        "schema": 1,
        "outcome": outcome,
        "case": bundle.get("case"),
        "bundle": bundle_path.display().to_string(),
        "checks": checks,
        "all_artifacts_match": all_match,
        "entry": entry,
        "abi": abi,
        "entry_declared": entry_declared,
        "abi_declared": abi_declared,
        "consumer_matches": consumer_matches,
        "consumer_exit": consumer_exit,
        "expected": expected,
        "observed": observed,
        "matched": matched,
        "detail": if passed {
            "The retained consumer matched the expected values"
        } else {
            "The retained consumer did not match the expected values"
        },
    });
    session.write("replay.json", &replay)?;
    session.finish(
        &serde_json::json!({
            "schema": 1,
            "outcome": outcome,
            "replay": "replay.json",
        }),
        passed,
    )
}

fn replay_pipeline(session: &mut Session, retained: &Path, options: &Options) -> Result<bool> {
    let pipeline_path = retained.join("pipeline.json");
    let failure: serde_json::Value = if pipeline_path.is_file() {
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(&pipeline_path).with_context(|| {
                format!("Read the retained pipeline at {}", retained.display())
            })?)
            .context("Decode the retained pipeline report")?;
        report
            .get("failures")
            .and_then(serde_json::Value::as_array)
            .and_then(|items| items.first())
            .cloned()
            .context("The retained pipeline has no stage failure")?
    } else {
        let reduction: serde_json::Value =
            serde_json::from_slice(&fs::read(retained.join("reduction.json")).with_context(
                || format!("Read the retained reduction at {}", retained.display()),
            )?)
            .context("Decode the retained reduction report")?;
        ensure!(
            reduction.get("stage").and_then(serde_json::Value::as_str) == Some("charon"),
            "The retained reduction is not a Charon stage"
        );
        serde_json::json!({
            "stage": "charon",
            "category": "translator_crash",
            "diagnostic": reduction.get("original_diagnostic"),
            "source": reduction.get("source"),
            "input_blake3": reduction.get("source_blake3"),
            "tool": reduction.get("tool"),
            "tool_blake3": reduction.get("tool_blake3"),
        })
    };
    ensure!(
        failure.get("stage").and_then(serde_json::Value::as_str) == Some("charon"),
        "The retained failure is not a Charon stage"
    );
    ensure!(
        failure.get("category").and_then(serde_json::Value::as_str) == Some("translator_crash"),
        "The retained Charon failure is not a translator crash"
    );
    let source = failure
        .get("source")
        .and_then(serde_json::Value::as_str)
        .context("The retained failure has no source")?;
    ensure!(
        !Path::new(source).is_absolute() && !source.split('/').any(|part| part == ".."),
        "The retained source path is unsafe"
    );
    let bytes = fs::read(retained.join(source))
        .with_context(|| format!("Read the retained source {source}"))?;
    let source_hash = blake3::hash(&bytes).to_hex().to_string();
    let recorded_hash = failure
        .get("input_blake3")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let source_hash_matches = source_hash == recorded_hash;
    let charon = tools::locate(options.charon.as_deref(), "charon")?;
    let charon_version = tools::version(session, "charon", &charon)?;
    ensure!(
        snapshots::supported_charon(&charon_version),
        "The Charon version {} is not supported",
        charon_version
    );
    let charon_blake3 = hash_file(&charon)?;
    let replayed = if source_hash_matches {
        match snapshots::write_charon_llbc(
            session,
            &charon,
            &charon_version,
            &bytes,
            &session.root.join("replay/charon"),
            "pipeline-recheck-charon",
            &["--rustc-arg=--crate-type=lib", "--preset=eurydice"],
        ) {
            Ok(_) => "Charon produced LLBC".to_owned(),
            Err(error) => first_line(&error.to_string()),
        }
    } else {
        "source hash mismatch".to_owned()
    };
    let original = failure
        .get("diagnostic")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let recorded_tool = failure
        .get("tool")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let recorded_tool_hash = failure
        .get("tool_blake3")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let tool_matches = recorded_tool == charon_version && recorded_tool_hash == charon_blake3;
    let diagnostic_matches =
        source_hash_matches && diagnostic_signature(original) == diagnostic_signature(&replayed);
    let passed = source_hash_matches && tool_matches && diagnostic_matches;
    let outcome = if passed { Outcome::Pass } else { Outcome::Fail };
    let recheck = serde_json::json!({
        "schema": 1,
        "outcome": outcome,
        "stage": "charon",
        "source": source,
        "source_hash_matches": source_hash_matches,
        "tool_matches": tool_matches,
        "diagnostic_matches": diagnostic_matches,
        "attribution": if passed { "reproduced" } else { "unverified" },
        "original": {"diagnostic": original, "tool": recorded_tool, "tool_blake3": recorded_tool_hash},
        "replayed": {"diagnostic": replayed, "tool": charon_version, "tool_blake3": charon_blake3},
        "detail": if passed {
            "The retained Charon failure reproduced"
        } else {
            "The retained Charon failure did not reproduce"
        },
    });
    session.write("recheck.json", &recheck)?;
    session.finish(
        &serde_json::json!({
            "schema": 1,
            "outcome": outcome,
            "recheck": "recheck.json",
        }),
        passed,
    )
}

fn diagnostic_signature(text: &str) -> String {
    text.split_whitespace()
        .map(|word| {
            let word = if word.ends_with("source.rs") || word.contains("/source.rs:") {
                "<source>"
            } else {
                word
            };
            word.chars()
                .map(|character| {
                    if character.is_ascii_digit() {
                        '#'
                    } else {
                        character
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn collect_spans(
    value: &serde_json::Value,
    path: &str,
    source_blake3: &str,
    mappings: &mut Vec<SpanMapping>,
) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                let next = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                if key == "span" {
                    let recorded = value
                        .get("source_blake3")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned);
                    let stale = recorded
                        .as_deref()
                        .map(|recorded| recorded != source_blake3);
                    mappings.push(SpanMapping {
                        artifact: "llbc".to_owned(),
                        path: next.clone(),
                        file: value
                            .get("file")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned),
                        start: value.get("start").and_then(serde_json::Value::as_u64),
                        end: value.get("end").and_then(serde_json::Value::as_u64),
                        origin: "tool_supplied".to_owned(),
                        verified: false,
                        source_blake3: recorded,
                        stale,
                        relationship: "unknown".to_owned(),
                    });
                }
                collect_spans(value, &next, source_blake3, mappings);
            }
        }
        serde_json::Value::Array(items) => {
            for (index, value) in items.iter().enumerate() {
                collect_spans(value, &format!("{path}[{index}]"), source_blake3, mappings);
            }
        }
        _ => {}
    }
}

fn classify_mappings(mappings: &mut [SpanMapping]) {
    let ambiguous: Vec<bool> = mappings
        .iter()
        .map(|mapping| mapping.file.is_none() || mapping.start.is_none())
        .collect();
    let merged: Vec<bool> = mappings
        .iter()
        .enumerate()
        .map(|(index, mapping)| {
            mappings.iter().enumerate().any(|(other, candidate)| {
                other != index
                    && candidate.file == mapping.file
                    && candidate.start == mapping.start
                    && candidate.end == mapping.end
            })
        })
        .collect();
    for (index, mapping) in mappings.iter_mut().enumerate() {
        mapping.relationship = if ambiguous[index] {
            "ambiguous"
        } else if merged[index] {
            "merged"
        } else {
            "one_to_one"
        }
        .to_owned();
    }
}

fn collect_c_lines(path: &Path, artifact: &str, mappings: &mut Vec<SpanMapping>) -> Result<()> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("Read the generated C at {}", path.display()))?;
    for (index, line) in text.lines().enumerate() {
        let Some(rest) = line.trim_start().strip_prefix("#line ") else {
            continue;
        };
        let mut parts = rest.splitn(2, ' ');
        let start = parts.next().and_then(|value| value.parse::<u64>().ok());
        let file = parts
            .next()
            .and_then(|value| value.split('"').nth(1))
            .map(str::to_owned);
        mappings.push(SpanMapping {
            artifact: "c".to_owned(),
            path: format!("{artifact}:{}", index + 1),
            file,
            start,
            end: None,
            origin: "tool_supplied".to_owned(),
            verified: false,
            source_blake3: None,
            stale: None,
            relationship: "unknown".to_owned(),
        });
    }
    Ok(())
}

fn c_failure_category(error: &str) -> &'static str {
    if error.contains("storage_limit") || error.contains("resource") {
        "resource_exhaustion"
    } else if error.contains("timed out") || error.contains("timeout") {
        "timeout"
    } else if error.contains("did not compile")
        || error.contains("did not archive")
        || error.contains("did not link")
    {
        "target_compiler_failure"
    } else if error.contains("did not execute") {
        "execution_failure"
    } else {
        "harness_error"
    }
}

fn charon_failure_category(error: &str) -> &'static str {
    if error.contains("unsupported") || error.contains("not supported") {
        "unsupported_input"
    } else if error.contains("Charon reported errors") {
        "extractor_rejection"
    } else if error.contains("Cannot decode")
        || error.contains("no version")
        || error.contains("produced version")
    {
        "malformed_output"
    } else if error.contains("did not produce LLBC") {
        "translator_crash"
    } else {
        "tool_failure"
    }
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no diagnostic")
        .to_owned()
}

fn first_stderr(output: &super::ProcessOutput) -> String {
    output
        .stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no diagnostic")
        .to_owned()
}

fn c_harness(case: &Case) -> String {
    let inputs = case
        .inputs
        .iter()
        .map(|[a, b]| format!("        {{{a}u, {b}u}},\n"))
        .collect::<String>();
    format!(
        "#include <inttypes.h>\n#include <stdint.h>\n#include <stdio.h>\n\nuint64_t {C_ENTRY}(uint64_t x, uint64_t y);\n\nint main(void) {{\n    const uint64_t inputs[][2] = {{\n{inputs}    }};\n    for (size_t index = 0; index < sizeof(inputs) / sizeof(inputs[0]); ++index) {{\n        printf(\"%\" PRIu64 \"\\n\", {C_ENTRY}(inputs[index][0], inputs[index][1]));\n    }}\n    return 0;\n}}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_harness_calls_the_probe_for_every_input() {
        let case = generate(3, 8);
        let harness = c_harness(&case);
        assert!(harness.contains("uint64_t source_compiler_lab_probe(uint64_t x, uint64_t y);"));
        assert_eq!(
            harness
                .matches("source_compiler_lab_probe(inputs[index][0]")
                .count(),
            1
        );
        assert_eq!(harness.matches("u, ").count(), case.inputs.len());
    }

    #[test]
    fn span_mappings_remain_explicit() {
        let mut mappings = Vec::new();
        collect_spans(
            &serde_json::json!({"charon_version": "0.1.304"}),
            "",
            "source",
            &mut mappings,
        );
        assert!(mappings.is_empty());
        collect_spans(
            &serde_json::json!({
                "functions": [{"span": {"file": "src/lib.rs", "start": 1, "end": 2}}]
            }),
            "",
            "source",
            &mut mappings,
        );
        assert_eq!(mappings.len(), 1);
        assert_eq!(mappings[0].path, "functions[0].span");
        assert_eq!(mappings[0].file.as_deref(), Some("src/lib.rs"));
        assert_eq!(mappings[0].start, Some(1));
        assert_eq!(mappings[0].origin, "tool_supplied");
        assert!(!mappings[0].verified);
        assert_eq!(mappings[0].stale, None);
        classify_mappings(&mut mappings);
        assert_eq!(mappings[0].relationship, "one_to_one");
        collect_spans(
            &serde_json::json!({
                "functions": [{"span": {"source_blake3": "other", "file": "src/lib.rs"}}]
            }),
            "",
            "source",
            &mut mappings,
        );
        assert_eq!(mappings[1].stale, Some(true));
    }

    #[test]
    fn merged_and_ambiguous_mappings_remain_explicit() {
        let mut mappings = Vec::new();
        collect_spans(
            &serde_json::json!({
                "functions": [
                    {"span": {"file": "a", "start": 1}},
                    {"span": {"file": "a", "start": 1}},
                    {"span": {"start": 1}}
                ]
            }),
            "",
            "source",
            &mut mappings,
        );
        classify_mappings(&mut mappings);
        assert_eq!(mappings[0].relationship, "merged");
        assert_eq!(mappings[1].relationship, "merged");
        assert_eq!(mappings[2].relationship, "ambiguous");
    }

    #[test]
    fn c_line_mappings_remain_explicit() {
        let root = tempfile::tempdir().expect("A temporary directory");
        let file = root.path().join("out.c");
        std::fs::write(&file, "#line 7 \"src/lib.rs\"\n").expect("The C file writes");
        let mut mappings = Vec::new();
        collect_c_lines(&file, "out.c", &mut mappings).expect("The C lines collect");
        assert_eq!(mappings.len(), 1);
        assert_eq!(mappings[0].artifact, "c");
        assert_eq!(mappings[0].path, "out.c:1");
        assert_eq!(mappings[0].file.as_deref(), Some("src/lib.rs"));
        assert_eq!(mappings[0].start, Some(7));
        assert_eq!(mappings[0].origin, "tool_supplied");
        assert!(!mappings[0].verified);
    }

    #[test]
    fn probe_uses_the_entry_name_and_steps() {
        let case = generate(3, 8);
        let probe = case.to_rust_probe(ENTRY);
        assert!(probe.contains("pub extern \"C\" fn compiler_lab_probe"));
        assert!(probe.contains("rotate_left(17)"));
    }

    #[test]
    fn an_unstartable_charon_binary_keeps_an_unavailable_report() {
        let root = tempfile::tempdir().expect("A temporary directory");
        let binary = root.path().join("not-executable");
        std::fs::write(&binary, "not a program\n").expect("The fake binary writes");
        let out = root.path().join("out");
        let options = Options {
            common: super::super::CommonOptions {
                out: out.clone(),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 5_000,
                max_storage_mib: 2048,
                min_free_mib: 0,
                check_lifecycle: false,
            },
            cases: 1,
            seed: 1,
            size: 8,
            charon: Some(binary.clone()),
            eurydice: Some(binary),
            glue_header: None,
            c_compiler: "cc".to_owned(),
            aeneas: None,
            aeneas_project: None,
            aeneas_lake: None,
            recheck: None,
            reduce: None,
            reduce_budget: 64,
            replay_bundle: None,
        };
        let passed = run(options).expect("The check records its outcome");
        assert!(!passed, "A tool that cannot start is not a pass");
        let report = std::fs::read_to_string(out.join("report.json")).expect("The report reads");
        assert!(
            report.contains("\"unavailable\""),
            "The report keeps the outcome"
        );
        assert!(
            report.contains("Cannot start the command"),
            "The report names the start failure"
        );
    }

    #[test]
    fn values_parse_only_unsigned_decimals() {
        assert_eq!(parse_values("1\n2\n").ok().flatten(), Some(vec![1, 2]));
        assert_eq!(parse_values("x\n").ok().flatten(), None);
    }
}
