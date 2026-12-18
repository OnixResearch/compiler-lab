//! External assembly evaluation. No teacher compiler can replace a candidate.
mod comparison;
mod inspect;
mod isolation;
#[doc(hidden)]
pub mod linux;
mod runner;

use crate::case::Case;
use crate::dataset::{
    decode_case, digest, file_digest, read_case, semantic_identity, specification,
};
use crate::engine::NativeArtifact;
use crate::process::{ProcessOutput, ProcessStatus};
use crate::validation::{CommonOptions, Session, find_tool};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const PROFILE: &str = "scalar-u64-aarch64-v1";
const BUFFER_PROFILE: &str = "bounded-buffers-u64-aarch64-v1";

fn case_profile(case: &Case) -> &'static str {
    if case.buffers.is_some() {
        BUFFER_PROFILE
    } else {
        PROFILE
    }
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Isolation {
    Darwin,
    AppleContainer,
    /// Native Linux isolation with rootless Bubblewrap and the Debian 13 toolchain.
    Linux,
    Unavailable,
}

#[derive(clap::Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[arg(long, required_unless_present_any = ["replay", "comparison"], conflicts_with_all = ["replay", "comparison"])]
    pub case: Option<PathBuf>,
    #[arg(long, required_unless_present = "replay", conflicts_with = "replay")]
    pub assembly: Option<PathBuf>,
    #[arg(long)]
    pub replay: Option<PathBuf>,
    /// Export directory with a frozen comparison policy.
    #[arg(long, conflicts_with = "replay")]
    pub comparison: Option<PathBuf>,
    /// Check public inputs only. Share only public-handoff/reply.json, not the evidence directory.
    #[arg(long, requires = "comparison")]
    pub feedback: bool,
    /// OS security boundary. Select linux on a supported Linux x86-64 or AArch64 host.
    #[arg(long, value_enum, default_value = "darwin")]
    pub isolation: Isolation,
    #[arg(long, default_value = "probe:x")]
    pub image: String,
    #[arg(long, default_value = "clang")]
    pub assembler: PathBuf,
    #[arg(long, default_value = "llvm-objdump")]
    pub objdump: PathBuf,
    #[arg(long)]
    pub proofs_root: Option<PathBuf>,
    #[arg(long, default_value_t = 4096, value_parser = clap::value_parser!(u64).range(1..=1000000))]
    pub max_steps: u64,
    /// Untrusted, parsed tactic supplement that the external generator proposes.
    #[arg(long, requires = "proofs_root")]
    pub supplement: Option<PathBuf>,
    /// External generation metadata. No correctness claim is trusted.
    #[arg(long)]
    pub metadata: Option<PathBuf>,
    /// External generation wall time. This value is not measured by this program.
    #[arg(long, default_value_t = 0)]
    pub generation_ms: u64,
    /// Untimed warmup batches before an optional kernel-batch measurement.
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=10000))]
    pub benchmark_warmups: u32,
    /// Timed kernel batches. Zero disables the optional measurement.
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=1000))]
    pub benchmark_samples: u32,
}

#[derive(Debug)]
struct Stop {
    outcome: &'static str,
    detail: String,
}
impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.detail)
    }
}
impl std::error::Error for Stop {}
fn stop(outcome: &'static str, detail: impl Into<String>) -> anyhow::Error {
    Stop {
        outcome,
        detail: crate::validation::sentence(detail.into()),
    }
    .into()
}

fn proof_complete(proof: &Value) -> bool {
    proof["outcome"] == "pass"
        && proof["kernel_runs"].as_u64().is_some_and(|runs| runs >= 2)
        && proof["identity"]
            .as_str()
            .is_some_and(|identity| !identity.is_empty())
        && proof["controls"].as_array().is_some_and(|controls| {
            !controls.is_empty() && controls.iter().all(|control| control["rejected"] == true)
        })
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|error| {
        crate::process::map_not_found(
            error,
            || format!("The candidate input is absent at {}", path.display()),
            || format!("The candidate input is unreadable at {}", path.display()),
        )
    })?;
    let metadata = file
        .metadata()
        .with_context(|| format!("Cannot inspect the candidate input at {}", path.display()))?;
    ensure!(
        metadata.is_file(),
        "The candidate input is not a regular file at {}.",
        path.display()
    );
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "The input exceeds its size limit"
    );
    Ok(bytes)
}

#[cfg(unix)]
#[test]
fn bounded_input_fifos_need_no_writer() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::FileTypeExt;
    use std::time::Duration;

    const CONTROL_PATH: &str = "COMPILER_LAB_NATIVE_CANDIDATE_FIFO_TEST_PATH";
    if let Some(path) = std::env::var_os(CONTROL_PATH) {
        let path = PathBuf::from(path);
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_fifo());
        assert!(read_limited(&path, 16).is_err());
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let fifo = directory.path().join("input");
    let name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let output = crate::process::run_command(
        Command::new(std::env::current_exe().unwrap())
            .env(CONTROL_PATH, &fifo)
            .args([
                "--exact",
                "native_candidate::bounded_input_fifos_need_no_writer",
                "--nocapture",
            ]),
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(output.status, ProcessStatus::Success, "{output:?}");
    assert_eq!(output.exit_code, Some(0));
}

#[cfg(unix)]
#[test]
fn bounded_regular_inputs_preserve_bytes_and_limits() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let input = directory.path().join("input");
    let alias = directory.path().join("alias");
    let bytes = b"\0\xffnative";
    fs::write(&input, bytes)?;
    std::os::unix::fs::symlink(&input, &alias)?;
    for path in [&input, &alias] {
        assert_eq!(read_limited(path, bytes.len() as u64)?, bytes);
        assert!(read_limited(path, bytes.len() as u64 - 1).is_err());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn captured_case_uses_its_single_read() -> Result<()> {
    use std::os::fd::AsRawFd;

    let directory = tempfile::tempdir()?;
    let input = directory.path().join("input.json");
    let bytes = include_bytes!("native_candidate/fixtures/scalar.json");
    fs::write(&input, bytes)?;
    let source = fs::File::open(&input)?;
    let output = directory.path().join("result");
    let passed = run(Options {
        common: CommonOptions {
            out: output.clone(),
            toolchain: crate::PINNED_RUST.to_owned(),
            timeout_ms: 1_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        },
        case: Some(PathBuf::from(format!("/dev/fd/{}", source.as_raw_fd()))),
        assembly: Some(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/native_candidate/fixtures/scalar.s"),
        ),
        replay: None,
        comparison: None,
        feedback: false,
        isolation: Isolation::Unavailable,
        image: String::new(),
        assembler: PathBuf::new(),
        objdump: PathBuf::new(),
        proofs_root: None,
        max_steps: 4_096,
        supplement: None,
        metadata: None,
        generation_ms: 0,
        benchmark_warmups: 0,
        benchmark_samples: 0,
    })?;
    let report: Value = serde_json::from_slice(&fs::read(output.join("report.json"))?)?;
    assert!(!passed);
    assert_eq!(report["reference"], "valid");
    assert_eq!(report["outcome"], "isolation_unavailable");
    assert_eq!(fs::read(output.join("case-original.json"))?, bytes);
    let original: Value = serde_json::from_slice(bytes)?;
    let checker: Value = serde_json::from_slice(&fs::read(output.join("checker.json"))?)?;
    assert_eq!(checker["inputs"], original["inputs"]);
    Ok(())
}

fn classify(output: &ProcessOutput, failure: &'static str, subject: &'static str) -> Result<()> {
    match output.status {
        ProcessStatus::Success => {
            if output
                .stdout
                .contains("[compiler-lab: output limit reached]")
                || output
                    .stderr
                    .contains("[compiler-lab: output limit reached]")
            {
                return Err(stop(
                    "resource_stop",
                    format!("The output limit stopped {subject}"),
                ));
            }
            Ok(())
        }
        ProcessStatus::Timeout => Err(stop("timeout", format!("The deadline stopped {subject}"))),
        ProcessStatus::StorageLimit => Err(stop(
            "resource_stop",
            format!("The storage budget stopped {subject}"),
        )),
        ProcessStatus::Failure => Err(stop(failure, exit_detail(output))),
    }
}

/// A pass names the comparison count that agreed.
fn pass_detail(comparisons: &Value) -> String {
    let count = comparisons.as_array().map_or(0, |items| items.len());
    let noun = if count == 1 {
        "comparison"
    } else {
        "comparisons"
    };
    format!("The candidate agreed with the reference on all {count} {noun}.")
}

/// A pass names its comparison count, and the noun agrees with it.
#[test]
fn a_passing_candidate_names_its_comparison_count() {
    assert_eq!(
        pass_detail(&serde_json::json!([{"equal": true}])),
        "The candidate agreed with the reference on all 1 comparison."
    );
    assert_eq!(
        pass_detail(&serde_json::json!([{"equal": true}, {"equal": true}])),
        "The candidate agreed with the reference on all 2 comparisons."
    );
}

/// Name the input and the ABI state from the runner's last result line.
fn abi_detail(case: &Case, stdout: &str) -> String {
    let last = stdout
        .lines()
        .rfind(|line| !line.trim().is_empty())
        .unwrap_or_default();
    let fields: Vec<&str> = last.split_whitespace().collect();
    match (
        fields.first().and_then(|value| value.parse::<usize>().ok()),
        fields.get(2),
    ) {
        (Some(index), Some(abi)) => match case.inputs.get(index) {
            Some(input) => {
                format!("The input {input:?} returned ABI state {abi}, and a pass needs 0")
            }
            None => format!(
                "The runner returned ABI state {abi} for the input at index {index}, and a pass needs 0"
            ),
        },
        _ => "The runner exited 86, and its last line names no ABI state".to_owned(),
    }
}

/// The exit state of a refused command, with a sentence when it captured no message.
fn exit_detail(output: &ProcessOutput) -> String {
    let lines: Vec<&str> = output
        .stderr
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let message = lines
        .iter()
        .copied()
        .find(|line| line.to_ascii_lowercase().contains("error"))
        .or_else(|| lines.last().copied())
        .unwrap_or_default()
        .trim();
    let exit = match output.exit_code {
        Some(code) => format!("The command exited with code {code}"),
        None => "The command ended without an exit code".to_owned(),
    };
    if message.is_empty() {
        format!("{exit}, and it captured no message.")
    } else {
        let cause = message.trim_end_matches('.').trim_end();
        format!("{exit}: {cause}.")
    }
}

fn isolated(
    session: &mut Session,
    options: &Options,
    stage: &str,
    program: &Path,
    arguments: &[String],
    writable: bool,
) -> Result<ProcessOutput> {
    let (mut command, owned) = isolation::command(
        session,
        options.isolation,
        &options.image,
        stage,
        program,
        arguments,
        writable,
    )
    .map_err(|error| stop("isolation_unavailable", format!("{error:#}")))?;
    let result = session.run(stage, &mut command);
    // Cleanup must still run when the public deadline canceled execution.
    let deadline = session.deadline.take();
    let cleanup = isolation::cleanup(session, owned);
    session.deadline = deadline;
    let output = result.map_err(|error| stop("isolation_unavailable", format!("{error:#}")))?;
    cleanup?;
    Ok(output)
}

pub fn run(options: Options) -> Result<bool> {
    if let Some(supplement) = &options.supplement {
        ensure!(
            supplement.is_file(),
            "The tactic supplement is not a file at {}",
            supplement.display()
        );
    }
    for (label, path) in [("case", &options.case), ("assembly", &options.assembly)] {
        if let Some(path) = path {
            ensure!(
                path.is_file(),
                "The candidate {label} is not a file at {}",
                path.display()
            );
        }
    }
    let comparison_replay = options
        .replay
        .as_ref()
        .is_some_and(|root| root.join("comparison-run.json").is_file());
    ensure!(
        !options.feedback || options.comparison.is_some() || comparison_replay,
        "The feedback flag needs a comparison export, so name it with --comparison"
    );
    if options.comparison.is_some() || comparison_replay {
        return comparison::run(options);
    }
    let case_source = match (&options.replay, &options.case) {
        (Some(root), _) => Some(root.join("case.json")),
        (None, Some(case)) => Some(case.clone()),
        (None, None) => None,
    };
    let case_bytes = match case_source {
        Some(case) => {
            let bytes = read_limited(&case, 1024 * 1024)?;
            decode_case(&case, &bytes)?;
            Some(bytes)
        }
        None => None,
    };
    run_single(options, case_bytes)
}

fn run_single(options: Options, case_bytes: Option<Vec<u8>>) -> Result<bool> {
    run_single_bound(options, case_bytes, None, None)
}

fn run_single_bound(
    options: Options,
    case_bytes: Option<Vec<u8>>,
    identity: Option<(&str, &str)>,
    deadline: Option<Instant>,
) -> Result<bool> {
    let started = Instant::now();
    let mut session = options.common.session()?;
    session.deadline = deadline;
    session.write("candidate-options.json", &options)?;
    session.write("acceptance-profile.json", &json!({"schema": 1, "profiles": [PROFILE, BUFFER_PROFILE],
        "attempt_budget": 1, "selection": "first attempt", "reference": "independent case evaluator",
        "buffer_call": if cfg!(target_arch = "x86_64") {
            "RDX contains read-only input words. RCX contains distinct output words. Reset outputs before every call. Observe return then all output words."
        } else {
            "X2 contains read-only input words. X3 contains distinct output words. Reset outputs before every call. Observe return then all output words."
        },
        "require_abi": true, "require_exact_outputs": true, "require_proof": options.proofs_root.is_some(),
        "security_boundary": options.isolation, "max_steps": options.max_steps}))?;
    let mut report = json!({"schema": 1, "kind": "native_candidate", "profile": PROFILE,
        "attempt_budget": 1, "attempt": 1, "selection": "first attempt, no replacement",
        "outcome": "unverified", "reference": "unavailable", "agreement": false,
        "proof": {"outcome": "unproved", "detail": crate::validation::sentence("No fresh proof result exists".to_owned())},
        "replay": options.replay, "generation_metadata_trusted": false,
        "timings_ms": {"generation_supplied": options.generation_ms, "assembly": 0,
            "isolation_setup": 0, "execution": 0, "proof": 0, "evidence_overhead": 0},
        "acceptance": "Valid independent reference, exact output agreement, ABI checks, and fresh proof when requested",
        "assumptions": if cfg!(target_arch = "x86_64") {
            "Sequential little-endian x86-64. RDI and RSI contain scalar arguments. Buffered calls also use RDX for input words and RCX for output words. Result in RAX. Complete single text section. No relocations."
        } else {
            "Sequential little-endian AArch64. X0 and X1 contain scalar arguments. Buffered calls also use X2 for input words and X3 for output words. Result in X0. Complete single text section. No relocations."
        },
        "native_checks": if cfg!(target_arch = "x86_64") {
            "RSP, RBX, RBP, R12-R15, MXCSR control bits, x87 control word, and DF"
        } else {
            "SP, X19-X29, low 64 bits of D8-D15, FPCR, and Darwin X18"
        },
        "security": "Execution needs an explicit operating-system security boundary. Process limits alone cannot authorize execution."});
    let work = evaluate(&mut session, &options, case_bytes, &mut report, identity);
    if let Err(error) = work {
        report["outcome"] = json!(
            error
                .downcast_ref::<Stop>()
                .map_or("unverified", |stop| stop.outcome)
        );
        report["detail"] = json!(crate::validation::sentence(format!("{error:#}")));
        if options.isolation == Isolation::Linux && report["outcome"] == "isolation_unavailable" {
            report["linux_isolation"]["status"] = json!("unavailable");
            report["linux_isolation"]["detail"] = report["detail"].clone();
            session.write("linux-isolation.json", &report["linux_isolation"])?;
        }
    }
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    report["timings_ms"]["evaluation_total"] = json!(elapsed);
    let measured: f64 = ["assembly", "isolation_setup", "execution", "proof"]
        .iter()
        .filter_map(|key| report["timings_ms"][key].as_f64())
        .sum();
    report["timings_ms"]["evidence_overhead"] = json!((elapsed - measured).max(0.0));
    let proof_passed = proof_complete(&report["proof"]) && report["outcome"] == "pass";
    report["accepted_artifacts"] = json!(u32::from(proof_passed));
    report["accepted_artifacts_per_hour"] = json!(if proof_passed {
        3_600_000.0 / (elapsed + options.generation_ms as f64).max(1.0)
    } else {
        0.0
    });
    let passed = report["outcome"] == "pass";
    session.finish(&report, passed)
}

fn evaluate(
    session: &mut Session,
    options: &Options,
    case_bytes: Option<Vec<u8>>,
    report: &mut Value,
    identity: Option<(&str, &str)>,
) -> Result<()> {
    let (case_path, assembly_path) = if let Some(root) = &options.replay {
        (root.join("case.json"), root.join("candidate.s"))
    } else {
        (
            options.case.clone().context("The case path is absent")?,
            options
                .assembly
                .clone()
                .context("The assembly path is absent")?,
        )
    };
    let assembly = read_limited(&assembly_path, 1024 * 1024)?;
    if let Some((source, _)) = identity {
        ensure!(
            digest(&assembly) == source,
            stop("replay_identity_mismatch", "The source digest differs")
        );
    }
    fs::write(session.root.join("candidate.s"), &assembly)?;
    let case_bytes = match case_bytes {
        Some(bytes) => bytes,
        None => read_limited(&case_path, 1024 * 1024)?,
    };
    fs::write(session.root.join("case-original.json"), &case_bytes)?;
    let case = decode_case(&case_path, &case_bytes)
        .map_err(|error| stop("reference_failure", format!("{error:#}")))?;
    report["reference"] = json!("valid");
    report["profile"] = json!(case_profile(&case));
    report["output_stride"] = json!(case.output_stride());
    report["buffer_lengths"] = json!(
        case.buffers
            .as_ref()
            .map(|buffers| json!({"input": buffers.input.len(), "output": buffers.output_len}))
    );
    session.write("case.json", &case)?;
    session.write("specification.json", &specification(&case))?;
    session.write("checker.json", &json!({"inputs": case.inputs, "buffers": case.buffers,
        "expected": case.expected(), "observation_order": "return word then output words for each scalar input"}))?;
    let semantic_id = semantic_identity(&case)?;
    let retained = json!({"schema": 1, "profile": case_profile(&case), "assembly_sha256": digest(&assembly),
        "semantic_identity": semantic_id, "case_sha256": digest(&serde_json::to_vec(&case)?)});
    if let Some(root) = &options.replay {
        let retained_path = root.join("retained.json");
        let previous: Value = serde_json::from_slice(&read_limited(&retained_path, 1024 * 1024)?)
            .with_context(|| {
            format!("Decode the retained case at {}", retained_path.display())
        })?;
        for key in [
            "schema",
            "profile",
            "assembly_sha256",
            "semantic_identity",
            "case_sha256",
        ] {
            if previous[key] != retained[key] {
                return Err(stop(
                    "replay_identity_mismatch",
                    format!("Retained identity differs: {key}"),
                ));
            }
        }
        if previous.get("bytes_sha256").is_some() && !root.join("final.bin").is_file() {
            return Err(stop(
                "replay_identity_mismatch",
                "The retained final byte file is absent",
            ));
        }
        if root.join("final.bin").exists() {
            let bytes = read_limited(&root.join("final.bin"), 1024 * 1024)?;
            if previous["bytes_sha256"] != digest(&bytes) {
                return Err(stop(
                    "replay_identity_mismatch",
                    "Retained final bytes differ",
                ));
            }
        }
        if options.isolation == Isolation::Linux
            && let Some(expected) = previous["object_sha256"].as_str()
        {
            let object = read_limited(&root.join("candidate.o"), 4 * 1024 * 1024)
                .map_err(|error| stop("replay_identity_mismatch", format!("{error:#}")))?;
            if digest(&object) != expected {
                return Err(stop(
                    "replay_identity_mismatch",
                    "Retained ELF object bytes differ",
                ));
            }
        }
        report["previous_identity"] = previous;
    }
    session.write("retained.json", &retained)?;
    let metadata = if let Some(path) = &options.metadata {
        Some(read_limited(path, 1024 * 1024)?)
    } else if let Some(root) = &options.replay {
        if root.join("generation-metadata.json").exists() {
            Some(read_limited(
                &root.join("generation-metadata.json"),
                1024 * 1024,
            )?)
        } else {
            None
        }
    } else {
        None
    };
    if let Some(bytes) = metadata {
        fs::write(session.root.join("generation-metadata.json"), bytes)?;
    }
    report["semantic_identity"] = json!(semantic_id);
    report["assembly_sha256"] = json!(digest(&assembly));
    if options.isolation == Isolation::Unavailable {
        return Err(stop(
            "isolation_unavailable",
            "No security boundary was selected",
        ));
    }
    let setup = Instant::now();
    let linux = if options.isolation == Isolation::Linux {
        Some(linux::prepare(session, options, report)?)
    } else {
        None
    };
    let target = if options.isolation == Isolation::Darwin {
        "aarch64-apple-darwin"
    } else {
        linux::TARGET
    };
    let (compiler, version, arguments, object_bytes) = if let Some(linux) = &linux {
        report["timings_ms"]["isolation_setup"] = json!(setup.elapsed().as_secs_f64() * 1000.0);
        let (version, arguments, object_bytes) = linux.assemble(session, report)?;
        (None, version, arguments, object_bytes)
    } else {
        let compiler = if options.isolation == Isolation::AppleContainer {
            options.assembler.clone()
        } else {
            find_tool(
                options
                    .assembler
                    .to_str()
                    .context("The compiler path is not UTF-8")?,
            )
            .map_err(|error| stop("toolchain_unavailable", format!("{error:#}")))?
        };
        let version = isolated(
            session,
            options,
            "compiler-identity",
            &compiler,
            &["--version".into()],
            true,
        )?;
        classify(
            &version,
            "isolation_unavailable",
            "the compiler identity probe",
        )?;
        report["tools"] = json!({"assembler": compiler, "version": version.stdout,
            "executable_sha256": file_digest(&compiler).ok(),
            "compiler_lab_executable_sha256": file_digest(&std::env::current_exe()?)?});
        if options.isolation == Isolation::AppleContainer {
            let mut inspect = Command::new(find_tool("container")?);
            inspect.args(["image", "inspect", &options.image]);
            let identity = session.run("container-image-identity", &mut inspect)?;
            classify(
                &identity,
                "isolation_unavailable",
                "the container image probe",
            )?;
            session.write("container-image-identity.json", &identity)?;
        }
        report["timings_ms"]["isolation_setup"] = json!(setup.elapsed().as_secs_f64() * 1000.0);
        let assembly_start = Instant::now();
        let arguments = vec![
            "-target".into(),
            target.into(),
            "-c".into(),
            "-x".into(),
            "assembler".into(),
            isolation::work_path(options.isolation, &session.root, "candidate.s"),
            "-o".into(),
            isolation::work_path(options.isolation, &session.root, "candidate.o"),
        ];
        let output = isolated(session, options, "assembly", &compiler, &arguments, true)?;
        report["timings_ms"]["assembly"] = json!(assembly_start.elapsed().as_secs_f64() * 1000.0);
        classify(&output, "malformed_assembly", "the assembler")?;
        let object_bytes = read_limited(&session.root.join("candidate.o"), 4 * 1024 * 1024)?;
        (Some(compiler), version, arguments, object_bytes)
    };
    if linux.is_some()
        && !matches!(
            object::FileKind::parse(object_bytes.as_slice()),
            Ok(object::FileKind::Elf64)
        )
    {
        return Err(stop(
            "unsupported_artifact",
            "Linux admission requires a 64-bit ELF object",
        ));
    }
    let (bytes, inspection) =
        inspect::inspect(&object_bytes, options.isolation == Isolation::Darwin)
            .map_err(|error| stop("unsupported_artifact", format!("{error:#}")))?;
    session.write("object-inspection.json", &inspection)?;
    if inspection["relocation_count"] != 0 {
        return Err(stop(
            "unsupported_relocation",
            "The object contains relocations",
        ));
    }
    if inspection["admitted"] != true {
        return Err(stop(
            "unsupported_artifact",
            "The object violates the single-section entry policy",
        ));
    }
    ensure!(
        !bytes.is_empty()
            && bytes.len() <= 1024 * 1024
            && (cfg!(target_arch = "x86_64") || bytes.len().is_multiple_of(4)),
        "The final code size is invalid"
    );
    fs::write(session.root.join("final.bin"), &bytes)?;
    if let Some((_, artifact)) = identity {
        ensure!(
            digest(&bytes) == artifact,
            stop("replay_identity_mismatch", "The artifact digest differs")
        );
    }
    let mut retained = retained;
    retained["bytes_sha256"] = json!(digest(&bytes));
    if linux.is_some() {
        retained["object_sha256"] = report["object_sha256"].clone();
        if let Some(expected) = report["previous_identity"]["object_sha256"].as_str()
            && retained["object_sha256"] != expected
        {
            return Err(stop(
                "replay_identity_mismatch",
                "Current ELF object bytes differ from retained bytes",
            ));
        }
    }
    session.write("retained.json", &retained)?;
    if let Some(root) = &options.replay
        && root.join("final.bin").exists()
        && bytes != read_limited(&root.join("final.bin"), 1024 * 1024)?
    {
        return Err(stop(
            "replay_identity_mismatch",
            "Current assembly bytes differ from retained bytes",
        ));
    }
    if let Some(linux) = &linux {
        linux.inspect(session, report, &object_bytes)?;
    } else {
        let objdump = find_tool(
            options
                .objdump
                .to_str()
                .context("The inspection tool path is not UTF-8")?,
        )?;
        let mut identity_command = Command::new(&objdump);
        identity_command.arg("--version");
        let objdump_version = session.run("inspection-tool-identity", &mut identity_command)?;
        classify(
            &objdump_version,
            "inspection_unavailable",
            "the inspection tool identity probe",
        )?;
        report["tools"]["inspection"] = json!({"path": objdump, "sha256": file_digest(&objdump)?,
            "version": objdump_version.stdout});
        let mut disassembly = Command::new(&objdump);
        disassembly
            .args(["--disassemble", "--reloc", "--section-headers", "--syms"])
            .arg(session.root.join("candidate.o"));
        let inspection_output = session.run("assembly-inspection", &mut disassembly)?;
        classify(
            &inspection_output,
            "inspection_unavailable",
            "the inspection tool",
        )?;
        fs::write(
            session.root.join("assembly-inspection.txt"),
            &inspection_output.stdout,
        )?;
    }
    report["artifact_size"] = json!(bytes.len());
    let bytes_sha256 = digest(&bytes);
    report["bytes_sha256"] = json!(bytes_sha256);
    let (source, abi) = runner::sources(
        &case,
        &bytes,
        options.benchmark_warmups,
        options.benchmark_samples,
    );
    let artifact = NativeArtifact {
        code_address: runner::ADDRESS,
        bytes,
        target: target.into(),
        optimization: "external".into(),
        compiler: format!("External assembly encoded by {}", version.stdout.trim()),
        flags: serde_json::to_string(&arguments)?,
        isa_flags: vec![
            (if cfg!(target_arch = "x86_64") {
                "sequential-little-endian-x86-64"
            } else {
                "sequential-little-endian-aarch64"
            })
            .into(),
            "no-relocations".into(),
        ],
        call_convention: if options.isolation == Isolation::Darwin {
            "apple_aarch64".into()
        } else {
            "system_v".into()
        },
    };
    session.write("native-artifact.json", &artifact)?;
    fs::write(session.root.join("runner.c"), source)?;
    fs::write(session.root.join("abi.S"), abi)?;
    let output = if let Some(linux) = &linux {
        linux.execute(session, report, &artifact.bytes)?
    } else {
        let compiler = compiler
            .as_deref()
            .context("The assembler path is absent")?;
        let compile_args = vec![
            "-O2".into(),
            "-fno-omit-frame-pointer".into(),
            isolation::work_path(options.isolation, &session.root, "runner.c"),
            isolation::work_path(options.isolation, &session.root, "abi.S"),
            "-o".into(),
            isolation::work_path(options.isolation, &session.root, "runner"),
        ];
        let setup_start = Instant::now();
        let compiled = isolated(
            session,
            options,
            "runner-build",
            compiler,
            &compile_args,
            true,
        )?;
        classify(&compiled, "toolchain_unavailable", "the runner build")?;
        let old_setup = report["timings_ms"]["isolation_setup"]
            .as_f64()
            .unwrap_or(0.0);
        report["timings_ms"]["isolation_setup"] =
            json!(old_setup + setup_start.elapsed().as_secs_f64() * 1000.0);
        let runner_path = PathBuf::from(isolation::work_path(
            options.isolation,
            &session.root,
            "runner",
        ));
        isolated(session, options, "execution", &runner_path, &[], false)?
    };
    report["timings_ms"]["execution"] = json!(output.elapsed_ms);
    report["execution"] = serde_json::to_value(&output)?;
    report["execution_cost"] = json!({"wall_ms": output.elapsed_ms, "inputs": case.inputs.len(),
        "wall_ms_per_input": output.elapsed_ms as f64 / case.inputs.len() as f64,
        "boundary": "Owned isolated runner process. Includes launch, memory setup, ABI checks, and output."});
    if output.exit_code == Some(86) {
        return Err(stop("abi_failure", abi_detail(&case, &output.stdout)));
    }
    classify(&output, "crash", "the runner")?;
    compare(&case, &output.stdout, report)?;
    report["agreement"] = json!(true);
    if options.benchmark_samples > 0 {
        let benchmark = benchmark_measurement(
            &case,
            &output.stdout,
            options.benchmark_warmups,
            options.benchmark_samples,
            &bytes_sha256,
        )
        .map_err(|error| stop("invalid_telemetry", format!("{error:#}")))?;
        report["kernel_batch_cost"] = benchmark;
    }
    if let Some(root) = &options.proofs_root {
        ensure!(
            root.is_dir(),
            stop(
                "unavailable",
                if root.exists() {
                    format!(
                        "The fresh proof closure path is not a directory at {}",
                        root.display()
                    )
                } else {
                    format!(
                        "The fresh proof closure directory is absent at {}",
                        root.display()
                    )
                }
            )
        );
        let proof_start = Instant::now();
        let proof = crate::validation::assembly_proof::check_external(
            session,
            root,
            &case,
            artifact,
            options.max_steps,
            "external-proof",
            crate::validation::assembly_proof::ExternalOptions {
                contract: None,
                supplement: options.supplement.as_deref(),
            },
        );
        report["timings_ms"]["proof"] = json!(proof_start.elapsed().as_secs_f64() * 1000.0);
        report["proof"] = proof?;
        if !proof_complete(&report["proof"]) {
            return Err(stop(
                "unproved",
                "Fresh exact-artifact proof did not pass every admission condition",
            ));
        }
    }
    report["outcome"] = json!("pass");
    report["detail"] = json!(pass_detail(&report["comparisons"]));
    Ok(())
}

/// Parse the harness telemetry for one optional kernel-batch measurement.
fn benchmark_measurement(
    case: &Case,
    stdout: &str,
    warmups: u32,
    samples: u32,
    artifact_sha256: &str,
) -> Result<Value> {
    let mut meta = None;
    let mut observed = Vec::new();
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("BENCH-META ") {
            ensure!(meta.is_none(), "The benchmark metadata repeats");
            meta = Some(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix("BENCH ") {
            let words: Vec<&str> = rest.split_whitespace().collect();
            ensure!(words.len() == 3, "A benchmark sample has malformed fields");
            let index = words[0]
                .parse::<u32>()
                .context("A benchmark sample index is malformed")?;
            let batch = words[1]
                .parse::<usize>()
                .context("A benchmark batch size is malformed")?;
            let elapsed = words[2]
                .parse::<u64>()
                .context("A benchmark duration is malformed")?;
            ensure!(elapsed > 0, "A benchmark duration is not positive");
            observed.push((index, batch, elapsed));
        }
    }
    let meta = meta.context("The benchmark metadata is absent")?;
    ensure!(
        meta.contains(&format!("warmups={warmups}"))
            && meta.contains(&format!("samples={samples}"))
            && meta.contains("clock=CLOCK_MONOTONIC_RAW"),
        "The benchmark metadata differs from the request: {meta}"
    );
    ensure!(
        observed.len() == samples as usize,
        "The benchmark sample count differs from the request"
    );
    let batch = case.inputs.len();
    for (position, (index, observed_batch, _)) in observed.iter().enumerate() {
        ensure!(
            *index == position as u32,
            "A benchmark sample index is out of order"
        );
        ensure!(
            *observed_batch == batch,
            "A benchmark batch size differs from the declared inputs"
        );
    }
    Ok(json!({
        "protocol": "native-candidate-kernel-batch-v1",
        "clock": "CLOCK_MONOTONIC_RAW",
        "batch_inputs": batch,
        "warmup_batches": warmups,
        "samples": samples,
        "batch_elapsed_ns": observed.iter().map(|(_, _, elapsed)| *elapsed).collect::<Vec<_>>(),
        "artifact_sha256": artifact_sha256,
        "case_sha256": digest(&serde_json::to_vec(case)?),
        "host_os": std::env::consts::OS,
        "host_arch": std::env::consts::ARCH,
        "setup_boundary": "Assembly, mapping, ABI checks, the initial semantic pass, process launch, and output occur outside the timed region.",
        "timed_region": "One clock pair surrounds the ABI-preserving wrapper and the artifact call that it makes. The wrapper saves and restores registers and compares the ABI result. Buffer reset and output inspection occur outside the timed region.",
        "overhead": "Each sample includes two clock reads, the wrapper register save and restore, and the wrapper ABI comparison. The declared reset and output work stay outside.",
        "trust_boundary": "The loop and clock reads share one process with untrusted candidate code. A candidate-supplied timing value is not accepted.",
    }))
}

fn compare(case: &Case, stdout: &str, report: &mut Value) -> Result<()> {
    let mut lines = stdout.lines();
    if lines.next() != Some(format!("ADDRESS {}", runner::ADDRESS).as_str()) {
        return Err(stop(
            "malformed_output",
            "The runner did not confirm the exact artifact address",
        ));
    }
    let expected = case.expected();
    let stride = case.output_stride();
    let output_len = stride - 1;
    let mut comparisons = Vec::new();
    let mut observed = Vec::with_capacity(case.output_word_count());
    for (index, (&input, expected)) in case
        .inputs
        .iter()
        .zip(expected.chunks_exact(stride))
        .enumerate()
    {
        let line = lines
            .next()
            .ok_or_else(|| stop("malformed_output", "The runner omitted an input result"))?;
        let values: Vec<_> = line
            .split_whitespace()
            .map(str::parse::<u64>)
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| {
                stop(
                    "malformed_output",
                    "The runner emitted a non-integer result",
                )
            })?;
        if values.len() != 3 + output_len || values[0] != index as u64 {
            return Err(stop("malformed_output", "The runner result shape differs"));
        }
        observed.push(values[1]);
        observed.extend_from_slice(&values[3..]);
        let equal = values[1] == expected[0] && values[3..] == expected[1..];
        comparisons.push(
            json!({"input": input, "expected": expected[0], "actual": values[1],
            "expected_output": &expected[1..], "actual_output": &values[3..],
            "abi_status": values[2], "equal": equal}),
        );
        report["comparisons"] = json!(comparisons);
        report["observations"] = json!(observed);
        if values[2] != 0 {
            return Err(stop(
                "abi_failure",
                format!(
                    "The input {input:?} returned ABI state {}, and a pass needs 0",
                    values[2]
                ),
            ));
        }
        if !equal {
            return Err(stop(
                "mismatch",
                format!(
                    "The input {input:?} returned {} and output {:?}, but the reference expects return/output {expected:?}",
                    values[1],
                    &values[3..]
                ),
            ));
        }
    }
    if !lines.all(|line| line.starts_with("BENCH-META ") || line.starts_with("BENCH ")) {
        return Err(stop("malformed_output", "The runner emitted extra output"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
