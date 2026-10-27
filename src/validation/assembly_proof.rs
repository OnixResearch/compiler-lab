//! Final native bytes with canonical proof scripts and a fresh HOL kernel.

mod checker;
mod driver;
mod evidence;
mod setup;
mod specification;

use super::{CommonOptions, Outcome, Session, process_passed};
use crate::case::{Case, generate};
use crate::engine::{NativeArtifact, NativeProgram};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use setup::{Tools, prepare};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const HOL: &str = "d30e8239887b2348a063f82232a864de1cc2df15";
const MODEL: &str = "330672965f9ee29eaa27df14c484806d7b8ef0bc";
const CLAIM: &str = "universal-result-termination-abi-event-memory-v1";

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Pinned tool setup from nix/setup-assembly-proof.py.
    #[arg(long)]
    pub proofs_root: PathBuf,
    /// Recheck saved evidence without native compilation.
    #[arg(long, conflicts_with = "case")]
    pub recheck: Option<PathBuf>,
    /// Explicit case JSON. Otherwise use the normal case generator.
    #[arg(long)]
    pub case: Option<PathBuf>,
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u64).range(3..=256))]
    pub size: u64,
    /// Native modes. The default includes all three modes.
    #[arg(
        long,
        value_delimiter = ',',
        default_value = "none,speed,speed_and_size"
    )]
    pub optimization: Vec<String>,
    /// Machine proof search limit. Kernel proof success must close every path.
    #[arg(long, default_value_t = 4096, value_parser = clap::value_parser!(u64).range(1..=1000000))]
    pub max_steps: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    schema: u32,
    claim: String,
    case: Case,
    artifact: NativeArtifact,
    max_steps: u64,
}

#[derive(Serialize)]
struct ResultEntry {
    optimization: String,
    identity: String,
    outcome: Outcome,
    kernel_runs: u32,
    controls: Vec<Control>,
    detail: String,
}

#[derive(Serialize)]
struct Control {
    name: String,
    rejected: bool,
    detail: String,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    claim: &'static str,
    model: &'static str,
    hol: &'static str,
    proof_domain: &'static str,
    trust_boundary: &'static str,
    results: Vec<ResultEntry>,
    detail: String,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write(
        "proof-options.json",
        &serde_json::json!({
            "proofs_root": options.proofs_root, "recheck": options.recheck,
            "case": options.case, "seed": options.seed, "size": options.size,
            "optimization": options.optimization, "max_steps": options.max_steps,
        }),
    )?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Unverified,
        claim: CLAIM,
        model: MODEL,
        hol: HOL,
        proof_domain: "Every pair of 64-bit inputs and every model state under the retained valid-call preconditions. Code has its captured address. SP is 16-byte aligned. The one-MiB modular stack range does not overlap code. X0 and X1 contain inputs. X30 contains the return address. The theorem permits reads from code and stack, writes only to stack, and only ABI-permitted register changes. The upstream total eventual-execution relation must close all paths.",
        trust_boundary: "The mathematical case specification, pinned HOL kernel and libraries, OCaml runtime, pinned s2n decoder and ISA model, canonical proof generator, pinned Nix toolchain, trusted Nix store database and builders, and execution environment form the trust boundary. The complete checker comes from the pinned derivation. Recursive NAR content verification authenticates its store closure. Caller-supplied generated binaries and binary hashes cannot authorize admission. No SMT summary establishes acceptance. The model assumes sequential little-endian AArch64 execution and omits system exceptions, hardware, operating systems, speculative behavior, and memory translation. Event bounds supply the declared memory-access condition. This does not prove universal compiler correctness or valid calls on a different machine model.",
        results: Vec::new(),
        detail: String::new(),
    };
    let work = (|| -> Result<()> {
        let tools = prepare(&options.proofs_root, &mut session)?;
        if let Some(root) = &options.recheck {
            let bundle = evidence::read(root)?;
            report
                .results
                .push(check(&mut session, &tools, &bundle, "recheck")?);
        } else {
            ensure!(
                std::env::consts::ARCH == "aarch64",
                "Native AArch64 capture needs an AArch64 host"
            );
            let case: Case = match &options.case {
                Some(path) => read_json(path, 1024 * 1024)?,
                None => generate(options.seed, options.size as usize),
            };
            case.validate()?;
            ensure!(
                !options.optimization.is_empty(),
                "No optimization mode exists"
            );
            ensure!(
                options
                    .optimization
                    .iter()
                    .all(|mode| matches!(mode.as_str(), "none" | "speed" | "speed_and_size")),
                "The optimization selection is invalid"
            );
            for (index, optimization) in options.optimization.iter().enumerate() {
                let (_program, artifact) =
                    match NativeProgram::compile_with_artifact(&case, optimization) {
                        Ok(program) => program,
                        Err(error) => {
                            report.results.push(ResultEntry {
                                optimization: optimization.clone(),
                                identity: String::new(),
                                outcome: Outcome::Unverified,
                                kernel_runs: 0,
                                controls: Vec::new(),
                                detail: format!("Native artifact capture failed: {error:#}"),
                            });
                            continue;
                        }
                    };
                let bundle = Bundle {
                    schema: 1,
                    claim: CLAIM.into(),
                    case: case.clone(),
                    artifact,
                    max_steps: options.max_steps,
                };
                validate(&bundle)?;
                report.results.push(check(
                    &mut session,
                    &tools,
                    &bundle,
                    &format!("artifact-{index}"),
                )?);
            }
        }
        Ok(())
    })();
    if let Err(error) = work {
        report.outcome = Outcome::from_error(&error);
        report.detail = format!("{error:#}");
    } else if !report.results.is_empty()
        && report
            .results
            .iter()
            .all(|entry| entry.outcome == Outcome::Pass)
    {
        report.outcome = Outcome::Pass;
    } else if let Some(failed) = report
        .results
        .iter()
        .find(|entry| entry.outcome != Outcome::Pass)
    {
        report.outcome = failed.outcome;
        report.detail = failed.detail.clone();
    }
    session.finish(&report, report.outcome == Outcome::Pass)
}

fn validate(bundle: &Bundle) -> Result<()> {
    ensure!(
        bundle.schema == 1 && bundle.claim == CLAIM,
        "The proof claim or schema differs"
    );
    bundle.case.validate()?;
    ensure!(
        matches!(
            bundle.artifact.optimization.as_str(),
            "none" | "speed" | "speed_and_size"
        ),
        "The optimization mode is invalid"
    );
    ensure!(
        bundle.artifact.target.starts_with("aarch64"),
        "The artifact target is not AArch64"
    );
    ensure!(
        !bundle.artifact.bytes.is_empty()
            && bundle.artifact.bytes.len() <= 1024 * 1024
            && bundle.artifact.bytes.len() % 4 == 0,
        "The AArch64 byte range is invalid"
    );
    ensure!(
        bundle.artifact.code_address % 4 == 0,
        "The code address is not aligned"
    );
    ensure!(
        bundle.max_steps > 0 && bundle.max_steps <= 1_000_000,
        "The proof search bound is invalid"
    );
    Ok(())
}

fn identity(bundle: &Bundle) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(bundle)?);
    hash.update(driver::TEMPLATE.as_bytes());
    hash.update(specification::expression(&bundle.case).as_bytes());
    hash.update(HOL.as_bytes());
    hash.update(MODEL.as_bytes());
    Ok(format!("{:x}", hash.finalize()))
}

fn render(bundle: &Bundle, axiom_control: bool) -> Result<String> {
    let bytes = bundle
        .artifact
        .bytes
        .iter()
        .map(|value| format!("word {value}"))
        .collect::<Vec<_>>()
        .join(";");
    Ok(driver::TEMPLATE
        .replace("@@BYTES@@", &format!("[{bytes}]"))
        .replace("@@SPEC@@", &specification::expression(&bundle.case))
        .replace("@@ADDRESS@@", &bundle.artifact.code_address.to_string())
        .replace("@@SIZE@@", &bundle.artifact.bytes.len().to_string())
        .replace("@@FUEL@@", &bundle.max_steps.to_string())
        .replace("@@IDENTITY@@", &identity(bundle)?)
        .replace(
            "@@AXIOM_CONTROL@@",
            if axiom_control {
                "let _ = new_axiom `T`;;"
            } else {
                ""
            },
        ))
}

fn check(
    session: &mut Session,
    tools: &Tools,
    bundle: &Bundle,
    directory: &str,
) -> Result<ResultEntry> {
    evidence::write(session, directory, bundle)?;
    evidence::read(&session.root.join(directory))?;
    let mut result = ResultEntry {
        optimization: bundle.artifact.optimization.clone(),
        identity: identity(bundle)?,
        outcome: Outcome::Unverified,
        kernel_runs: 0,
        controls: Vec::new(),
        detail: String::new(),
    };
    for round in ["initial", "independent-recheck"] {
        let (outcome, detail) = kernel(
            session,
            tools,
            bundle,
            &format!("{directory}/{round}"),
            false,
        )?;
        result.kernel_runs += 1;
        if outcome != Outcome::Pass {
            result.outcome = outcome;
            result.detail = detail;
            return Ok(result);
        }
    }
    result
        .controls
        .extend(evidence::controls(session, directory, bundle)?);
    let mut wrong: Bundle = serde_json::from_slice(&serde_json::to_vec(bundle)?)?;
    // Choose a constant that differs at inputs (0, 0).
    let constant = if crate::evaluator::evaluate(&bundle.case.steps, 0, 0) == 0 {
        32
    } else {
        0
    };
    wrong.artifact.bytes = vec![constant, 0, 128, 210, 192, 3, 95, 214];
    let (outcome, detail) = kernel(
        session,
        tools,
        &wrong,
        &format!("{directory}/wrong-result"),
        false,
    )?;
    result.controls.push(Control {
        name: "wrong-result".into(),
        rejected: outcome == Outcome::Fail,
        detail,
    });
    let (outcome, detail) = kernel(
        session,
        tools,
        bundle,
        &format!("{directory}/unexpected-axiom"),
        true,
    )?;
    result.controls.push(Control {
        name: "unexpected-axiom".into(),
        rejected: outcome == Outcome::Fail,
        detail,
    });
    let mut incomplete: Bundle = serde_json::from_slice(&serde_json::to_vec(bundle)?)?;
    incomplete.max_steps = 0;
    let (outcome, detail) = kernel(
        session,
        tools,
        &incomplete,
        &format!("{directory}/incomplete-bound"),
        false,
    )?;
    result.controls.push(Control {
        name: "incomplete-bound".into(),
        rejected: outcome == Outcome::Unverified
            && detail == "The kernel proof reached its machine execution search bound.",
        detail,
    });
    let mut unsupported: Bundle = serde_json::from_slice(&serde_json::to_vec(bundle)?)?;
    unsupported.artifact.bytes = vec![255; 4];
    let (outcome, detail) = kernel(
        session,
        tools,
        &unsupported,
        &format!("{directory}/unsupported-instruction"),
        false,
    )?;
    result.controls.push(Control {
        name: "unsupported-instruction".into(),
        rejected: outcome == Outcome::Unverified
            && detail == "The established decoder did not provide an execution rule.",
        detail,
    });
    if result.controls.iter().all(|control| control.rejected) {
        result.outcome = Outcome::Pass;
    } else {
        result.detail = "A required rejection control did not complete.".into();
    }
    Ok(result)
}

fn kernel(
    session: &mut Session,
    tools: &Tools,
    bundle: &Bundle,
    directory: &str,
    axiom_control: bool,
) -> Result<(Outcome, String)> {
    let script = render(bundle, axiom_control)?;
    evidence::write_with_certificate(session, directory, bundle, &script)?;
    let script_path = session.root.join(directory).join("certificate.ml");
    let stdout = session.root.join(directory).join("kernel.stdout");
    let mut command = Command::new(&tools.kernel);
    command.arg(&script_path);
    let process = session.run_to_file(directory, &mut command, &stdout)?;
    if output_truncated(&process) {
        return Ok((
            Outcome::Unverified,
            "The kernel process evidence is truncated.".into(),
        ));
    }
    if matches!(
        process.status,
        crate::process::ProcessStatus::Timeout | crate::process::ProcessStatus::StorageLimit
    ) {
        return Ok((
            Outcome::from_process(&process),
            "The kernel did not complete within its resource limits.".into(),
        ));
    }
    let output = read_limited(&stdout, 128 * 1024 * 1024)?;
    let output = format!("{}\n{}", String::from_utf8_lossy(&output), process.stderr);
    if output.contains("\n[compiler-lab: output limit reached]\n") {
        return Ok((
            Outcome::Unverified,
            "The kernel process evidence is truncated.".into(),
        ));
    }
    let failure = output.lines().find_map(|line| {
        line.strip_prefix("Exception: Failure \"")
            .and_then(|message| message.strip_suffix("\"."))
    });
    if failure == Some("Unexpected kernel axiom") {
        return Ok((
            Outcome::Fail,
            "The kernel axiom check rejected an extra axiom.".into(),
        ));
    }
    if output
        .lines()
        .any(|line| line.starts_with("LAB_UNSUPPORTED_DECODE:"))
    {
        return Ok((
            Outcome::Unverified,
            "The established decoder did not provide an execution rule.".into(),
        ));
    }
    if failure == Some("Incomplete machine execution bound") {
        return Ok((
            Outcome::Unverified,
            "The kernel proof reached its machine execution search bound.".into(),
        ));
    }
    if failure == Some("TAC_PROOF: Unsolved goals") {
        return Ok((Outcome::Fail, "The kernel proof rejected the claim.".into()));
    }
    if !process_passed(&process) || output.contains("Error:") || output.contains("Exception:") {
        return Ok((Outcome::Unverified, "The model or proof procedure did not establish the claim. Retain the raw kernel output.".into()));
    }
    let expected = format!("COMPILER_LAB_KERNEL_ACCEPT:{}", identity(bundle)?);
    let accepted = output.lines().any(|line| line == expected);
    Ok(if accepted {
        (
            Outcome::Pass,
            "The canonical proof script closed in a fresh kernel.".into(),
        )
    } else {
        (
            Outcome::Unverified,
            "The process exited without the exact kernel acceptance marker.".into(),
        )
    })
}

fn output_truncated(output: &crate::process::ProcessOutput) -> bool {
    output.stdout.len() > crate::process::OUTPUT_LIMIT
        || output.stderr.len() > crate::process::OUTPUT_LIMIT
        || output
            .stdout
            .contains("\n[compiler-lab: output limit reached]\n")
        || output
            .stderr
            .contains("\n[compiler-lab: output limit reached]\n")
}

fn sha256_reader(reader: &mut impl Read) -> Result<String> {
    let mut digest = Sha256::new();
    let mut block = [0_u8; 65536];
    loop {
        let size = reader.read(&mut block)?;
        if size == 0 {
            break;
        }
        digest.update(&block[..size]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn sha256_file(path: &Path) -> Result<String> {
    sha256_reader(&mut File::open(path)?)
}

fn read_limited(path: &Path, max: u64) -> Result<Vec<u8>> {
    ensure!(
        fs::metadata(path)?.len() <= max,
        "The evidence file exceeds its size limit"
    );
    let mut bytes = Vec::new();
    File::open(path)?.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= max,
        "The evidence file exceeds its size limit"
    );
    Ok(bytes)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path, max: u64) -> Result<T> {
    Ok(serde_json::from_slice(&read_limited(path, max)?)?)
}

fn write_bytes(session: &Session, relative: &str, bytes: &[u8]) -> Result<()> {
    let path = session.root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    session.budget.create_stdout(&path)?.write_all(bytes)?;
    session.check_storage()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evaluator::Step;
    use crate::integer::Op;

    fn bundle() -> Bundle {
        Bundle {
            schema: 1,
            claim: CLAIM.into(),
            case: Case {
                schema: crate::case::SCHEMA,
                seed: 1,
                inputs: vec![[0, 0]],
                steps: vec![Step::Scalar {
                    op: Op::Add,
                    immediate: 0,
                }],
            },
            artifact: NativeArtifact {
                code_address: 4096,
                bytes: vec![0, 0, 128, 210, 192, 3, 95, 214],
                target: "aarch64-apple-darwin".into(),
                optimization: "speed".into(),
                compiler: "cranelift-codegen 0.137.0".into(),
                flags: String::new(),
                isa_flags: Vec::new(),
                call_convention: "apple_aarch64".into(),
            },
            max_steps: 4096,
        }
    }

    #[test]
    fn certificate_identity_binds_bytes_and_specification() {
        let mut bundle = bundle();
        validate(&bundle).unwrap();
        let original = render(&bundle, false).unwrap();
        bundle.artifact.bytes[0] ^= 1;
        assert_ne!(render(&bundle, false).unwrap(), original);
        bundle.artifact.bytes[0] ^= 1;
        bundle.case.steps[0] = Step::Scalar {
            op: Op::Sub,
            immediate: 0,
        };
        assert_ne!(render(&bundle, false).unwrap(), original);
    }

    #[test]
    fn changed_claim_and_incomplete_bound_cannot_enter_acceptance() {
        let mut bundle = bundle();
        bundle.claim.push_str("-changed");
        assert!(validate(&bundle).is_err());
        bundle.claim = CLAIM.into();
        bundle.max_steps = 0;
        assert!(validate(&bundle).is_err());
    }

    #[test]
    fn kernel_script_retains_memory_and_axiom_obligations() {
        let bundle = bundle();
        let script = render(&bundle, false).unwrap();
        assert!(!script.contains("#use \"hol.ml\""));
        assert!(script.contains(r#"Printf.printf "\nCOMPILER_LAB_KERNEL_ACCEPT:"#));
        assert!(script.contains("memaccess_inbounds"));
        assert!(script.contains("MAYCHANGE_REGS_AND_FLAGS_PERMITTED_BY_ABI"));
        assert!(script.contains("hyp lab_theorem <> []"));
        assert!(script.contains("lab_same_axioms"));
        assert!(!script.contains("let _ = new_axiom `T`"));
        assert!(
            render(&bundle, true)
                .unwrap()
                .contains("let _ = new_axiom `T`")
        );
    }

    #[test]
    fn mathematical_specification_keeps_masked_signed_and_loop_semantics() {
        let mut bundle = bundle();
        bundle.case.steps = vec![
            Step::Scalar {
                op: Op::SignedShr,
                immediate: u64::MAX,
            },
            Step::Loop {
                limit: 2,
                op: Op::RotateLeft,
                immediate: 64,
            },
        ];
        let specification = specification::expression(&bundle.case);
        assert!(specification.contains("word_ishr"));
        assert!(specification.contains("MOD 64"));
        assert!(specification.contains("0 < val y MOD 3"));
        assert!(specification.contains("1 < val y MOD 3"));
        assert!(!specification.contains("2 < val y MOD 3"));
        assert!(specification.ends_with("(word_rol y 17)"));
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;

    fn retained() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        let bundle: Bundle = serde_json::from_value(serde_json::json!({
            "schema": 1, "claim": CLAIM, "case": {
                "schema": crate::case::SCHEMA, "seed": 1, "inputs": [[0, 0]],
                "steps": [{"kind": "scalar", "op": "add", "immediate": 0}]
            },
            "artifact": {
                "code_address": 4096, "bytes": [0, 0, 128, 210, 192, 3, 95, 214],
                "target": "aarch64-apple-darwin", "optimization": "speed",
                "compiler": "cranelift-codegen 0.137.0", "flags": "", "isa_flags": [],
                "call_convention": "apple_aarch64"
            },
            "max_steps": 4096
        }))
        .unwrap();
        fs::write(
            temp.path().join("bundle.json"),
            serde_json::to_vec(&bundle).unwrap(),
        )
        .unwrap();
        fs::write(temp.path().join("artifact.bin"), &bundle.artifact.bytes).unwrap();
        fs::write(
            temp.path().join("case-specification.txt"),
            specification::expression(&bundle.case),
        )
        .unwrap();
        fs::write(
            temp.path().join("certificate.ml"),
            render(&bundle, false).unwrap(),
        )
        .unwrap();
        temp
    }

    #[test]
    fn offline_validator_rejects_changed_and_absent_retained_files() {
        for name in ["artifact.bin", "case-specification.txt", "certificate.ml"] {
            let temp = retained();
            assert!(evidence::read(temp.path()).is_ok());
            fs::write(temp.path().join(name), b"changed").unwrap();
            assert!(evidence::read(temp.path()).is_err(), "changed {name}");
            fs::remove_file(temp.path().join(name)).unwrap();
            assert!(evidence::read(temp.path()).is_err(), "absent {name}");
        }
    }

    #[test]
    fn offline_validator_rejects_stale_certificate_for_new_bytes() {
        let temp = retained();
        let mut bundle = evidence::read(temp.path()).unwrap();
        bundle.artifact.bytes[0] ^= 1;
        fs::write(
            temp.path().join("bundle.json"),
            serde_json::to_vec(&bundle).unwrap(),
        )
        .unwrap();
        fs::write(temp.path().join("artifact.bin"), &bundle.artifact.bytes).unwrap();
        let error = evidence::read(temp.path()).err().unwrap();
        assert!(error.to_string().contains("certificate differs"));
    }

    #[test]
    fn offline_validator_rejects_stale_certificate_for_new_specification() {
        let temp = retained();
        let mut bundle = evidence::read(temp.path()).unwrap();
        bundle.case.steps[0] = crate::evaluator::Step::Scalar {
            op: crate::integer::Op::Sub,
            immediate: 0,
        };
        fs::write(
            temp.path().join("bundle.json"),
            serde_json::to_vec(&bundle).unwrap(),
        )
        .unwrap();
        fs::write(
            temp.path().join("case-specification.txt"),
            specification::expression(&bundle.case),
        )
        .unwrap();
        let error = evidence::read(temp.path()).err().unwrap();
        assert!(error.to_string().contains("certificate differs"));
    }

    #[test]
    fn truncated_process_evidence_cannot_authorize_admission() {
        let mut process = crate::process::ProcessOutput {
            status: crate::process::ProcessStatus::Success,
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
            elapsed_ms: 0,
        };
        assert!(!output_truncated(&process));
        process.stderr = "\n[compiler-lab: output limit reached]\n".into();
        assert!(output_truncated(&process));
        process.stderr = "x".repeat(crate::process::OUTPUT_LIMIT + 1);
        assert!(output_truncated(&process));
    }
}
