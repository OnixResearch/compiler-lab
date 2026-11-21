//! LLVM translation checks for exact compiler outputs.

pub(super) mod alive;

use super::{CommonOptions, Outcome, Session, Toolchain, hash_file, process_passed, tools};
use crate::case::{Case, generate};
use crate::evaluator::{Step, evaluate};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const ENTRY: &str = "compiler_lab_probe";
const PHASE_TWO: &str = include_str!("llvm_translation/phase-two-evidence.json");
const PINS: &str = include_str!("llvm_translation/pins.json");

#[derive(clap::Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Explicit scalar case. Generated cases apply when this option is absent.
    #[arg(long)]
    pub case: Option<PathBuf>,
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=16))]
    pub cases: u32,
    #[arg(long, default_value_t = 47)]
    pub seed: u64,
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(3..=256))]
    pub size: u32,
    /// Clang must use the same LLVM major version as its Alive2 binary.
    #[arg(long)]
    pub clang: Option<PathBuf>,
    /// Alive2 for C. The command searches PATH when this option is absent.
    #[arg(long)]
    pub alive_tv: Option<PathBuf>,
    /// Separate Alive2 build for the LLVM version in rustc.
    #[arg(long)]
    pub rust_alive_tv: Option<PathBuf>,
    /// Separate Clang build for native replay of rustc IR.
    #[arg(long)]
    pub rust_clang: Option<PathBuf>,
    /// LLVM opt for Rust helper expansion. Its major version must match rustc.
    #[arg(long)]
    pub rust_opt: Option<PathBuf>,
    #[arg(long, default_value_t = 10000, value_parser = clap::value_parser!(u32).range(1..))]
    pub smt_timeout_ms: u32,
    #[arg(long, default_value_t = 33, value_parser = clap::value_parser!(u32).range(1..=256))]
    pub unroll: u32,
    /// Change one masked left shift to a logical right shift in actual O2 IR.
    #[arg(long)]
    pub inject_masked_shift: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Verdict {
    Correct,
    Incorrect,
    CounterexampleUnreproduced,
    BoundedOnly,
    Timeout,
    Unsupported,
    Unproved,
    Unavailable,
    ReferenceFailure,
    StorageLimit,
    HarnessError,
}

#[derive(Serialize)]
struct Tool {
    path: PathBuf,
    blake3: String,
    version: String,
    help: Option<String>,
    llvm_major: Option<u32>,
}

#[derive(Serialize)]
struct Lane {
    seed: u64,
    lane: String,
    verdict: Verdict,
    universal: bool,
    injected_fault: bool,
    finding: bool,
    detail: String,
    inputs: Value,
    replay: Option<Value>,
    phase_two: Value,
}

impl Lane {
    fn new(seed: u64, lane: &str, injected_fault: bool) -> Self {
        Self {
            seed,
            lane: lane.to_owned(),
            verdict: Verdict::Unproved,
            universal: false,
            injected_fault,
            finding: false,
            detail: String::new(),
            inputs: json!({}),
            replay: None,
            phase_two: json!({"outcome": "not_requested"}),
        }
    }
}

#[derive(Debug)]
struct IdentityFailure(Verdict);

impl std::fmt::Display for IdentityFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "The tool identity command returned {:?}.", self.0)
    }
}

impl std::error::Error for IdentityFailure {}

fn identity_error(error: &anyhow::Error) -> Verdict {
    if let Some(failure) = error.downcast_ref::<IdentityFailure>() {
        return failure.0;
    }
    match Outcome::from_error(error) {
        Outcome::Timeout => Verdict::Timeout,
        Outcome::StorageLimit => Verdict::StorageLimit,
        _ => Verdict::Unavailable,
    }
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("request.json", &options)?;
    session.write("pins.json", &serde_json::from_str::<Value>(PINS)?)?;
    session.write(
        "phase-two-evidence.json",
        &serde_json::from_str::<Value>(PHASE_TWO)?,
    )?;
    let cases = if let Some(path) = &options.case {
        let bytes = fs::read(path)
            .with_context(|| format!("Cannot read the translation case {}", path.display()))?;
        let case: Case = serde_json::from_slice(&bytes)
            .with_context(|| format!("Decode the translation case {}", path.display()))?;
        case.validate()
            .with_context(|| format!("Validate the translation case at {}", path.display()))?;
        vec![case]
    } else {
        (0..options.cases)
            .map(|index| {
                let seed = options
                    .seed
                    .checked_add(u64::from(index))
                    .context("The case seed range is too large")?;
                Ok(generate(seed, options.size as usize))
            })
            .collect::<Result<Vec<_>>>()?
    };
    let toolchain = Toolchain::resolve(&mut session, &options.common.toolchain);
    let clang = identify(&mut session, options.clang.as_deref(), "clang", false);
    let alive = identify(&mut session, options.alive_tv.as_deref(), "alive-tv", true);
    let rust_clang = identify(
        &mut session,
        options.rust_clang.as_deref().or(options.clang.as_deref()),
        "clang",
        false,
    );
    let rust_alive = identify(
        &mut session,
        options
            .rust_alive_tv
            .as_deref()
            .or(options.alive_tv.as_deref()),
        "alive-tv",
        true,
    );
    session.write(
        "tools.json",
        &json!({
            "rustc": toolchain.as_ref().ok(),
            "rustc_error": toolchain.as_ref().err().map(|e| format!("{e:#}")),
            "clang": clang.as_ref().ok(), "alive2": alive.as_ref().ok(),
            "rust_clang": rust_clang.as_ref().ok(), "rust_alive2": rust_alive.as_ref().ok(),
            "errors": ([clang.as_ref().err(), alive.as_ref().err(),
                rust_clang.as_ref().err(), rust_alive.as_ref().err()]
                .into_iter().flatten().map(|e| format!("{e:#}")).collect::<Vec<_>>())
        }),
    )?;
    let mut lanes = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        session.write(&format!("cases/{index}/case.json"), case)?;
        for name in ["rustc", "c"] {
            let mut lane = Lane::new(case.seed, name, options.inject_masked_shift);
            let directory = session.root.join(format!("cases/{index}/{name}"));
            fs::create_dir_all(&directory)?;
            if name == "rustc"
                && let Err(error) = &toolchain
            {
                lane.verdict = identity_error(error);
                lane.detail = super::sentence(format!("{error:#}"));
                lanes.push(lane);
                continue;
            }
            let (compiler, checker) = if name == "rustc" {
                (rust_clang.as_ref(), rust_alive.as_ref())
            } else {
                (clang.as_ref(), alive.as_ref())
            };
            match (compiler, checker) {
                (Ok(compiler), Ok(checker)) => {
                    let result = run_lane(
                        &mut session,
                        &options,
                        case,
                        &directory,
                        name,
                        toolchain.as_ref().ok(),
                        compiler,
                        checker,
                        &mut lane,
                    );
                    if let Err(error) = result {
                        lane.verdict = match Outcome::from_error(&error) {
                            Outcome::Unavailable => Verdict::Unavailable,
                            Outcome::Timeout => Verdict::Timeout,
                            Outcome::StorageLimit => Verdict::StorageLimit,
                            _ => Verdict::HarnessError,
                        };
                        lane.detail = super::sentence(format!("{error:#}"));
                    }
                }
                (Err(error), _) | (_, Err(error)) => {
                    lane.verdict = identity_error(error);
                    lane.detail = super::sentence(format!("{error:#}"));
                }
            }
            lanes.push(lane);
        }
    }
    let passed = lanes.iter().all(|lane| {
        if options.inject_masked_shift {
            lane.verdict == Verdict::Incorrect
                && lane
                    .replay
                    .as_ref()
                    .is_some_and(|replay| replay["outcome"] == "reproduced")
        } else {
            lane.verdict == Verdict::Correct && lane.universal
        }
    });
    let outcome = if passed {
        Outcome::Pass
    } else if lanes.iter().any(|lane| lane.verdict == Verdict::Incorrect) {
        Outcome::Fail
    } else if lanes
        .iter()
        .any(|lane| lane.verdict == Verdict::StorageLimit)
    {
        Outcome::StorageLimit
    } else if lanes.iter().any(|lane| lane.verdict == Verdict::Timeout) {
        Outcome::Timeout
    } else if lanes
        .iter()
        .any(|lane| lane.verdict == Verdict::Unavailable)
    {
        Outcome::Unavailable
    } else if lanes
        .iter()
        .any(|lane| lane.verdict == Verdict::Unsupported)
    {
        Outcome::Unsupported
    } else if lanes
        .iter()
        .any(|lane| lane.verdict == Verdict::HarnessError)
    {
        Outcome::HarnessError
    } else if lanes
        .iter()
        .any(|lane| lane.verdict == Verdict::ReferenceFailure)
    {
        Outcome::Fail
    } else {
        Outcome::Unverified
    };
    let mut report = json!({
        "schema": 1, "outcome": outcome, "control_passed": passed,
        "scope": "All concrete u64 input pairs. Rust uses the declared ABI and helper-expansion trust boundary. This check does not prove preprocessing or machine code.",
        "lanes": lanes,
        "phase_two": {"outcome": "unavailable", "evidence": "phase-two-evidence.json",
            "reason": "Public Vellvm supplies Rocq execution definitions. The Lean gate still needs a checked semantics bridge and a captured-program refinement theorem."}
    });
    if let Some(detail) = lanes_detail(&lanes) {
        report["detail"] = json!(detail);
    }
    session.finish(&report, passed)
}

fn identify(
    session: &mut Session,
    explicit: Option<&Path>,
    name: &str,
    help: bool,
) -> Result<Tool> {
    let path = tools::locate(explicit, name)?.canonicalize()?;
    let mut command = Command::new(&path);
    command.arg("--version");
    let version = session.run(&format!("{name}-version"), &mut command)?;
    if !process_passed(&version) {
        return Err(IdentityFailure(process_verdict(&version)).into());
    }
    let version = format!("{}{}", version.stdout, version.stderr);
    let help = if help {
        let mut command = Command::new(&path);
        command.arg("--help");
        let result = session.run(&format!("{name}-help"), &mut command)?;
        if !process_passed(&result) {
            return Err(IdentityFailure(process_verdict(&result)).into());
        }
        Some(format!("{}{}", result.stdout, result.stderr))
    } else {
        None
    };
    Ok(Tool {
        blake3: hash_file(&path)?,
        llvm_major: alive::llvm_major(&version),
        path,
        version,
        help,
    })
}

#[allow(clippy::too_many_arguments)]
fn run_lane(
    session: &mut Session,
    options: &Options,
    case: &Case,
    work: &Path,
    name: &str,
    rustc: Option<&Toolchain>,
    clang: &Tool,
    checker: &Tool,
    lane: &mut Lane,
) -> Result<()> {
    let rustc = if name == "rustc" {
        match rustc {
            Some(tool) => Some(tool),
            None => {
                lane.verdict = Verdict::Unavailable;
                lane.detail =
                    "The requested rustc toolchain is unavailable. See tools.json.".to_owned();
                return Ok(());
            }
        }
    } else {
        None
    };
    let producer_major = rustc
        .map(|tool| alive::llvm_major(&tool.version))
        .unwrap_or(clang.llvm_major);
    let source = if rustc.is_some() {
        format!(
            "#![no_std]\n#[unsafe(no_mangle)]\n{}",
            case.to_rust_probe(ENTRY)
        )
    } else {
        let full = case.to_c();
        let (probe, _) = full
            .split_once("\nint main(void)")
            .context("The C emitter has no main boundary")?;
        ensure!(
            probe.matches("static uint64_t generated(").count() == 1,
            "The C emitter has {} probe definitions, and one is needed",
            probe.matches("static uint64_t generated(").count()
        );
        probe
            .replace(
                "static uint64_t generated(",
                "__attribute__((noinline)) uint64_t compiler_lab_probe(",
            )
            .replace(
                "static uint64_t ",
                "static __attribute__((always_inline)) inline uint64_t ",
            )
            .replace(
                "static int ",
                "static __attribute__((always_inline)) inline int ",
            )
    };
    let source_path = work.join(if rustc.is_some() {
        "probe.rs"
    } else {
        "probe.c"
    });
    fs::write(&source_path, source)?;
    lane.inputs = json!({"source": source_path, "source_blake3": hash_file(&source_path)?,
        "producer_llvm_major": producer_major, "alive2_llvm_major": checker.llvm_major,
        "replay_llvm_major": clang.llvm_major, "entry": ENTRY,
        "source_unroll": options.unroll, "target_unroll": options.unroll,
        "input_domain": "All concrete pairs of u64 values. Poison and undef inputs are excluded."});
    let source_ir = work.join("O0.ll");
    let target_ir = work.join("O2.ll");
    for (optimization, output) in [(0, &source_ir), (2, &target_ir)] {
        let mut command = if let Some(rustc) = rustc {
            let mut command = rustc.rustc_command();
            command
                .args([
                    "--edition=2024",
                    "--crate-type=lib",
                    "--crate-name=compiler_lab_probe",
                    "--emit=llvm-ir",
                    "-Cpanic=abort",
                    "-Coverflow-checks=false",
                    "-Cdebug-assertions=false",
                    "-Ccodegen-units=1",
                ])
                .arg(format!("-Copt-level={optimization}"));
            if optimization == 0 {
                command.arg("-Cno-prepopulate-passes");
            }
            command
        } else {
            let mut command = Command::new(&clang.path);
            command
                .args(["-std=c11", "-S", "-emit-llvm", "-fno-discard-value-names"])
                .arg(format!("-O{optimization}"));
            if optimization == 0 {
                command.args(["-Xclang", "-disable-O0-optnone"]);
            }
            command
        };
        command.arg(&source_path).arg("-o").arg(output);
        let result = session.run(&format!("{name}-O{optimization}-ir"), &mut command)?;
        if !process_passed(&result) {
            lane.verdict = process_verdict(&result);
            lane.detail = format!(
                "The {name} O{optimization} IR command failed at output {}: {}",
                output.display(),
                first_stderr_line(&result.stderr)
            );
            return Ok(());
        }
        ensure!(
            fs::read_to_string(output)?.contains(&format!("@{ENTRY}(")),
            "The {name} O{optimization} IR at {} does not define @{ENTRY}",
            output.display()
        );
    }
    lane.inputs["O0_blake3"] = json!(hash_file(&source_ir)?);
    lane.inputs["O2_blake3"] = json!(hash_file(&target_ir)?);
    if producer_major.is_none() || producer_major != checker.llvm_major {
        lane.verdict = Verdict::Unsupported;
        lane.detail = "The producer and Alive2 LLVM major versions differ or are unknown. The raw IR remains available.".to_owned();
        return Ok(());
    }
    let mut checked_source = source_ir.clone();
    if rustc.is_some() {
        let sibling_opt = options
            .rust_clang
            .as_deref()
            .or(options.clang.as_deref())
            .and_then(Path::parent)
            .map(|parent| parent.join("opt"));
        let explicit_opt = options
            .rust_opt
            .as_deref()
            .or_else(|| sibling_opt.as_deref().filter(|path| path.is_file()));
        let opt = match identify(session, explicit_opt, "opt", false) {
            Ok(opt) => opt,
            Err(error) => {
                lane.verdict = identity_error(&error);
                lane.detail = super::sentence(format!("{error:#}"));
                return Ok(());
            }
        };
        if opt.llvm_major != producer_major {
            lane.verdict = Verdict::Unsupported;
            lane.detail = "Rust helper expansion needs the producer LLVM major version.".to_owned();
            return Ok(());
        }
        let original = fs::read_to_string(&source_ir)?;
        let Some((concrete, before, after)) = alive::concrete_abi(&original, ENTRY) else {
            lane.verdict = Verdict::Unsupported;
            lane.detail = "The Rust entry does not have the expected concrete-u64 ABI.".to_owned();
            return Ok(());
        };
        let concrete_path = work.join("O0-concrete-u64.ll");
        fs::write(&concrete_path, concrete)?;
        checked_source = work.join("O0-expanded.ll");
        let mut command = Command::new(&opt.path);
        command
            .args(["-S", "-passes=always-inline,mem2reg"])
            .arg(&concrete_path)
            .arg("-o")
            .arg(&checked_source);
        let result = session.run("rustc-expand-helpers", &mut command)?;
        lane.inputs["preprocessing"] = json!({
            "tool": opt, "raw": source_ir, "domain_input": concrete_path,
            "domain_input_blake3": hash_file(&concrete_path)?,
            "before": before, "after": after,
            "domain": "The Rust ABI supplies concrete u64 arguments. Only the two entry parameters gain noundef.",
            "trusted_boundary": "LLVM always-inline and mem2reg expand Rust core helpers. This check does not prove this preprocessing pass.",
            "passes": "always-inline,mem2reg"
        });
        if !process_passed(&result) {
            lane.verdict = process_verdict(&result);
            lane.detail = "Rust helper expansion did not complete.".to_owned();
            return Ok(());
        }
        lane.inputs["preprocessing"]["expanded"] = json!(checked_source);
        lane.inputs["preprocessing"]["expanded_blake3"] = json!(hash_file(&checked_source)?);
    }
    let mut checked_target = target_ir.clone();
    if options.inject_masked_shift {
        let original = fs::read_to_string(&target_ir)?;
        match alive::inject_masked_shift(&original, ENTRY) {
            Some((modified, old, new)) => {
                checked_target = work.join("O2-masked-shift-fault.ll");
                fs::write(&checked_target, modified)?;
                lane.inputs["fault"] = json!({"before": old, "after": new,
                    "target": checked_target, "target_blake3": hash_file(&checked_target)?});
            }
            None => {
                lane.verdict = Verdict::Unsupported;
                lane.detail = "The actual O2 probe has no masked left shift for the fault control."
                    .to_owned();
                return Ok(());
            }
        }
    }
    lane.inputs["comparison_source"] = json!(checked_source);
    lane.inputs["comparison_source_blake3"] = json!(hash_file(&checked_source)?);
    lane.inputs["comparison_target"] = json!(checked_target);
    lane.inputs["comparison_target_blake3"] = json!(hash_file(&checked_target)?);
    lane.inputs["raw_ir_refinement"] = json!(rustc.is_none());
    let mut command = Command::new(&checker.path);
    command
        .arg(&checked_source)
        .arg(&checked_target)
        .arg(format!("-func={ENTRY}"))
        .arg("-always-verify")
        .arg("-disable-undef-input")
        .arg("-disable-poison-input")
        .arg(format!("-smt-to={}", options.smt_timeout_ms))
        .arg(format!("-src-unroll={}", options.unroll))
        .arg(format!("-tgt-unroll={}", options.unroll));
    let result = session.run(&format!("{name}-alive2"), &mut command)?;
    let has_loop = case
        .steps
        .iter()
        .any(|step| matches!(step, Step::Loop { .. }));
    lane.verdict = alive::classify(&result, has_loop);
    lane.detail = "See exact compiler inputs and Alive2 command evidence.".to_owned();
    if lane.verdict == Verdict::BoundedOnly {
        lane.phase_two = json!({"outcome": "unavailable", "evidence": "phase-two-evidence.json",
            "acceptance": ["Published operational and refinement definitions", "Frozen source and target definitions",
                "Frozen theorem statement", "No sorry or admit", "Only standard axioms", "Independent kernel acceptance"],
            "reason": "The Trivet multi-block semantics and loop proof sources are absent from the inspected public artifact."});
    }
    if lane.verdict == Verdict::Correct {
        lane.universal = true;
    }
    if lane.verdict == Verdict::CounterexampleUnreproduced {
        let source = fs::read_to_string(&checked_source)?;
        let text = format!("{}\n{}", result.stdout, result.stderr);
        if let Some(inputs) = alive::counterexample(&source, &text, ENTRY) {
            let replay = replay(
                session,
                case,
                work,
                clang,
                producer_major,
                &source_ir,
                &checked_target,
                inputs,
            )?;
            if replay["outcome"] == "reproduced" {
                lane.verdict = Verdict::Incorrect;
                lane.finding = !options.inject_masked_shift;
            } else if replay["outcome"] == "reference_failure" {
                lane.verdict = Verdict::ReferenceFailure;
            } else if replay["outcome"] == "timeout" {
                lane.verdict = Verdict::Timeout;
            } else if replay["outcome"] == "storage_limit" {
                lane.verdict = Verdict::StorageLimit;
            } else if replay["outcome"] == "unsupported" {
                lane.verdict = Verdict::Unsupported;
            }
            lane.replay = Some(replay);
        } else {
            lane.detail =
                "Alive2 supplied no concrete pair of u64 inputs. No native finding is accepted."
                    .to_owned();
        }
    }
    session.check_storage()?;
    Ok(())
}

fn process_verdict(result: &ProcessOutput) -> Verdict {
    match result.status {
        ProcessStatus::Timeout => Verdict::Timeout,
        ProcessStatus::StorageLimit => Verdict::StorageLimit,
        ProcessStatus::Failure => Verdict::Unsupported,
        ProcessStatus::Success => Verdict::Unproved,
    }
}

#[allow(clippy::too_many_arguments)]
fn replay(
    session: &mut Session,
    case: &Case,
    work: &Path,
    clang: &Tool,
    producer_major: Option<u32>,
    source: &Path,
    target: &Path,
    inputs: [u64; 2],
) -> Result<Value> {
    if producer_major != clang.llvm_major {
        return Ok(json!({"outcome": "unsupported", "inputs": inputs,
            "reason": "Native replay needs a Clang build with the producer LLVM major version."}));
    }
    let harness = work.join("replay.c");
    fs::write(
        &harness,
        format!(
            "#include <stdint.h>\n#include <inttypes.h>\n#include <stdio.h>\nextern uint64_t {ENTRY}(uint64_t, uint64_t);\nint main(void) {{ printf(\"%\" PRIu64 \"\\n\", {ENTRY}(UINT64_C({}), UINT64_C({}))); return 0; }}\n",
            inputs[0], inputs[1]
        ),
    )?;
    let mut outputs = Vec::new();
    let mut identities = Vec::new();
    for (label, ir, optimization) in [("source", source, "-O0"), ("target", target, "-O2")] {
        let binary = work.join(format!("replay-{label}"));
        let mut command = Command::new(&clang.path);
        command
            .arg(optimization)
            .arg(ir)
            .arg(&harness)
            .arg("-o")
            .arg(&binary);
        let compiled = session.run(&format!("replay-{label}-compile"), &mut command)?;
        if !process_passed(&compiled) {
            let outcome = match compiled.status {
                ProcessStatus::Timeout => "timeout",
                ProcessStatus::StorageLimit => "storage_limit",
                _ => "unsupported",
            };
            return Ok(json!({"outcome": outcome,
                "stage": label, "inputs": inputs, "compile": compiled}));
        }
        identities.push(json!({"path": binary, "blake3": hash_file(&binary)?,
            "ir": ir, "ir_blake3": hash_file(ir)?, "optimization": optimization}));
        let output = session.run(
            &format!("replay-{label}-execute"),
            &mut Command::new(&binary),
        )?;
        if !process_passed(&output) {
            let outcome = match output.status {
                ProcessStatus::Timeout => "timeout",
                ProcessStatus::StorageLimit => "storage_limit",
                _ if label == "source" => "reference_failure",
                _ => "unreproduced",
            };
            return Ok(json!({"outcome": outcome,
                "stage": label, "inputs": inputs, "execute": output}));
        }
        match output.stdout.trim().parse::<u64>() {
            Ok(value) => outputs.push(value),
            Err(_) => {
                return Ok(
                    json!({"outcome": if label == "source" { "reference_failure" } else { "unreproduced" }, "inputs": inputs,
                "reason": "The native result is not one u64 value.", "execute": output}),
                );
            }
        }
    }
    let expected = evaluate(&case.steps, case.observation(), inputs[0], inputs[1]);
    let outcome = if outputs[0] != expected {
        "reference_failure"
    } else if outputs[1] != expected {
        "reproduced"
    } else {
        "unreproduced"
    };
    Ok(
        json!({"outcome": outcome, "inputs": inputs, "reference": expected,
        "native_O0": outputs[0], "native_O2": outputs[1], "binaries": identities,
        "harness": harness, "harness_blake3": hash_file(&harness)?}),
    )
}

/// The first non-empty stderr line, so a refusal can quote it.
fn first_stderr_line(stderr: &str) -> &str {
    stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no output")
}

/// The blocked lanes, joined, with a shared cause named once.
fn lanes_detail(lanes: &[Lane]) -> Option<String> {
    let blocked = lanes
        .iter()
        .filter(|lane| lane.verdict != Verdict::Correct && !lane.detail.trim().is_empty())
        .collect::<Vec<_>>();
    let first = blocked.first()?;
    let shared = blocked
        .iter()
        .all(|lane| lane.detail.trim() == first.detail.trim());
    if blocked.len() == 1 {
        return Some(format!(
            "The {} lane stops. {}",
            first.lane,
            crate::validation::sentence(first.detail.trim().to_owned())
        ));
    }
    if shared {
        let names = blocked
            .iter()
            .map(|lane| lane.lane.as_str())
            .collect::<Vec<_>>();
        return Some(format!(
            "The {} lanes stop with one cause. {}",
            crate::validation::tools::name_list(&names),
            crate::validation::sentence(first.detail.trim().to_owned())
        ));
    }
    Some(format!(
        "The first blocked lane is {}. {}",
        first.lane,
        crate::validation::sentence(first.detail.trim().to_owned())
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shared lane cause is named once, and each blocked lane joins with "and".
    #[test]
    fn blocked_lanes_name_their_cause_once() {
        let mut rustc = Lane::new(7, "rustc", false);
        rustc.verdict = Verdict::Unavailable;
        rustc.detail = "The alive-tv binary is not on PATH".to_owned();
        let mut c = Lane::new(7, "c", false);
        c.verdict = Verdict::Unavailable;
        c.detail = "The alive-tv binary is not on PATH".to_owned();
        assert_eq!(
            lanes_detail(&[rustc, c]).unwrap(),
            "The rustc and c lanes stop with one cause. The alive-tv binary is not on PATH."
        );
        let mut other = Lane::new(7, "c", false);
        other.verdict = Verdict::Timeout;
        other.detail = "The alive-tv run timed out".to_owned();
        let mut rustc = Lane::new(7, "rustc", false);
        rustc.verdict = Verdict::Unavailable;
        rustc.detail = "The alive-tv binary is not on PATH".to_owned();
        assert_eq!(
            lanes_detail(&[rustc, other]).unwrap(),
            "The first blocked lane is rustc. The alive-tv binary is not on PATH."
        );
        assert_eq!(lanes_detail(&[]).is_none(), true);
    }

    /// A refusal quotes the first stderr line, and silence says so.
    #[test]
    fn a_refusal_quotes_the_first_stderr_line() {
        assert_eq!(
            first_stderr_line("\n  error: clang refused\nnote: later\n"),
            "error: clang refused"
        );
        assert_eq!(first_stderr_line(""), "no output");
    }
}
