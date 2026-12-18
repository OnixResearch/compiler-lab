//! Final native bytes with canonical proof scripts and a fresh HOL kernel.

mod admission;
mod buffers;
mod checker;
mod contract;
mod driver;
mod evidence;
mod jump_tables;
mod loop_composition;
mod loops;
mod setup;
mod specification;
mod x86;
mod x86_driver;

use super::{CommonOptions, Outcome, Session, process_passed};
use crate::case::{Case, generate};
use crate::engine::{NativeArtifact, NativeProgram};
use crate::validation::sentence;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use setup::{Tools, prepare};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const HOL: &str = "d30e8239887b2348a063f82232a864de1cc2df15";
const MODEL: &str = if cfg!(target_arch = "aarch64") {
    "5e2c9de8192c93396847692f7626d8d8ecee958c"
} else {
    "330672965f9ee29eaa27df14c484806d7b8ef0bc"
};
const CLAIM: &str = "universal-lab-eval-result-termination-abi-event-memory-v2";
const SEMANTICS: &str = include_str!("assembly_proof/lab_eval.ml");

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
    /// Optional source contract and parsed proof actions.
    #[arg(long, conflicts_with = "recheck")]
    pub contract: Option<PathBuf>,
    /// Untrusted, parsed tactic supplement. Raw OCaml cannot enter this path.
    #[arg(long)]
    pub supplement: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    schema: u32,
    claim: String,
    case: Case,
    artifact: NativeArtifact,
    max_steps: u64,
    semantics_sha256: String,
    checker_identity: serde_json::Value,
    #[serde(default)]
    contract: Option<admission::Contract>,
    #[serde(default)]
    supplement: Option<admission::Supplement>,
}

#[derive(Serialize)]
struct ResultEntry {
    optimization: String,
    identity: String,
    outcome: Outcome,
    kernel_runs: u32,
    controls: Vec<Control>,
    detail: String,
    first_attempt_outcome: Option<Outcome>,
    supplement_applied: bool,
    machine_proof: &'static str,
}

#[derive(Serialize, Deserialize)]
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
    if let Some(path) = &options.case {
        ensure!(
            path.is_file(),
            "The case JSON is not a file at {}",
            path.display()
        );
    }
    if let Some(path) = &options.contract {
        ensure!(
            path.is_file(),
            "The contract JSON is not a file at {}",
            path.display()
        );
    }
    if let Some(supplement) = &options.supplement {
        ensure!(
            supplement.is_file(),
            "The tactic supplement is not a file at {}",
            supplement.display()
        );
    }
    let mut session = options.common.session()?;
    session.write(
        "proof-options.json",
        &serde_json::json!({
            "proofs_root": options.proofs_root, "recheck": options.recheck,
            "case": options.case, "seed": options.seed, "size": options.size,
            "optimization": options.optimization, "max_steps": options.max_steps,
            "contract": options.contract, "supplement": options.supplement,
        }),
    )?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Unverified,
        claim: CLAIM,
        model: MODEL,
        hol: HOL,
        proof_domain: "Every pair of 64-bit inputs and every model state under the retained ISA-specific valid-call preconditions. The exact theorem defines code, stack, return, ABI, and memory assumptions. Buffered claims fix input contents and initially zero output words. Their input, output, code, and stack ranges are separate. The theorem states the return word and every output word. The total execution relation must close every path. An invariant proof applies the search bound to each finite proof block, not each complete execution.",
        trust_boundary: "The fixed, reviewed lab_eval.ml semantics, pinned HOL kernel and libraries, OCaml runtime, pinned s2n decoder and ISA model, canonical checker, pinned Nix toolchain, trusted Nix store database and builders, and execution environment form the trust boundary. Every run proves the generated specifications equal to lab_eval CASE for all inputs. Sampled checks still link the fixed HOL semantics to the Rust evaluator. Neither the generator nor an external tactic consumer can establish correctness. Parsed tactics cannot execute arbitrary OCaml. The complete checker comes from the pinned derivation. Recursive NAR content verification authenticates its store closure. Caller-supplied code is not a compiler replacement. No SMT summary establishes acceptance. The selected model assumes sequential little-endian AArch64 or x86-64 execution. It omits system exceptions, hardware, operating systems, speculative behavior, and memory translation. Event bounds supply the declared memory-access condition. This does not prove compiler correctness.",
        results: Vec::new(),
        detail: String::new(),
    };
    let work = (|| -> Result<()> {
        let tools = prepare(&options.proofs_root, &mut session)?;
        if let Some(root) = &options.recheck {
            let mut bundle = evidence::read(root)?;
            if let Some(path) = &options.supplement {
                evidence::write(&session, "proposal-base", &bundle)?;
                session.write("proposal-base/origin.json", &serde_json::json!({
                    "root": root, "identity": identity(&bundle)?,
                    "policy": "Only the parsed supplement changes. The case, contract, specification, bytes, and machine assumptions stay fixed."
                }))?;
                bundle.supplement = Some(read_json(path, 1024 * 1024)?);
                validate(&bundle)?;
            }
            report
                .results
                .push(check(&mut session, &tools, &bundle, "recheck")?);
        } else {
            ensure!(
                matches!(std::env::consts::ARCH, "aarch64" | "x86_64"),
                "Native proof capture needs an AArch64 or x86-64 host"
            );
            let case: Case = match &options.case {
                Some(path) => read_json(path, 1024 * 1024)?,
                None => generate(options.seed, options.size as usize),
            };
            admit_schema(&case)?;
            let contract = select_contract(&case, options.contract.as_deref())?;
            let supplement: Option<admission::Supplement> = options
                .supplement
                .as_ref()
                .map(|path| read_json(path, 1024 * 1024))
                .transpose()?;
            ensure!(
                !options.optimization.is_empty(),
                "Pass --optimization with none, speed, or speed_and_size"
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
                    match NativeProgram::compile_with_proof_artifact(&case, optimization) {
                        Ok(program) => program,
                        Err(error) => {
                            report.results.push(ResultEntry {
                                optimization: optimization.clone(),
                                identity: String::new(),
                                outcome: Outcome::Unverified,
                                kernel_runs: 0,
                                controls: Vec::new(),
                                detail: sentence(format!(
                                    "Native artifact capture failed: {error:#}"
                                )),
                                first_attempt_outcome: None,
                                supplement_applied: options.supplement.is_some(),
                                machine_proof: "not-started",
                            });
                            continue;
                        }
                    };
                let bundle = Bundle {
                    schema: 2,
                    claim: CLAIM.into(),
                    case: case.clone(),
                    artifact,
                    checker_identity: tools.identity.clone(),
                    max_steps: options.max_steps,
                    semantics_sha256: semantics_hash(),
                    contract: contract.clone(),
                    supplement: supplement.clone(),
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
        report.detail = sentence(format!("{error:#}"));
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
/// The optional inputs of one external check.
#[derive(Clone, Copy, Debug, Default)]
pub struct ExternalOptions<'a> {
    /// A claim contract file.
    pub contract: Option<&'a Path>,
    /// An address-premise supplement file.
    pub supplement: Option<&'a Path>,
}

/// Check supplied final bytes. This function does not replace a compiler.
pub fn check_external(
    session: &mut Session,
    proofs_root: &Path,
    case: &Case,
    artifact: NativeArtifact,
    max_steps: u64,
    directory: &str,
    options: ExternalOptions<'_>,
) -> Result<serde_json::Value> {
    admit_schema(case)?;
    let tools = prepare(proofs_root, session)?;
    let supplement: Option<admission::Supplement> = options
        .supplement
        .map(|path| read_json(path, 1024 * 1024))
        .transpose()?;
    let bundle = Bundle {
        schema: 2,
        claim: CLAIM.into(),
        case: case.clone(),
        artifact,
        max_steps,
        semantics_sha256: semantics_hash(),
        checker_identity: tools.identity.clone(),
        contract: select_contract(case, options.contract)?,
        supplement,
    };
    validate(&bundle)?;
    Ok(serde_json::to_value(check(
        session, &tools, &bundle, directory,
    )?)?)
}

pub fn recheck_external(
    session: &mut Session,
    proofs_root: &Path,
    saved_root: &Path,
    directory: &str,
) -> Result<serde_json::Value> {
    let bundle = evidence::read(saved_root)?;
    let tools = prepare(proofs_root, session)?;
    Ok(serde_json::to_value(check(
        session, &tools, &bundle, directory,
    )?)?)
}

fn is_x86(bundle: &Bundle) -> bool {
    bundle.artifact.target.starts_with("x86_64")
}

fn uses_invariant(bundle: &Bundle) -> bool {
    loops::supports(bundle) || loop_composition::supports(bundle)
}

fn select_contract(case: &Case, path: Option<&Path>) -> Result<Option<admission::Contract>> {
    let supplied: Option<admission::Contract> =
        path.map(|path| read_json(path, 1024 * 1024)).transpose()?;
    if let (Some(attached), Some(supplied)) = (&case.contract, &supplied) {
        ensure!(
            attached == supplied,
            "The case and separate contracts differ"
        );
    }
    Ok(supplied.or_else(|| case.contract.clone()))
}

fn semantics_hash() -> String {
    format!("{:x}", Sha256::digest(SEMANTICS.as_bytes()))
}

/// Validate a case that the HOL Light models can describe.
fn admit_schema(case: &Case) -> Result<()> {
    case.validate()?;
    ensure!(
        case.schema == crate::case::SCHEMA,
        "The assembly proof lane models case schema {} only. Generate with --generation scalar",
        crate::case::SCHEMA
    );
    Ok(())
}

fn validate(bundle: &Bundle) -> Result<()> {
    ensure!(
        bundle.schema == 2 && bundle.claim == CLAIM,
        "The proof claim or schema differs"
    );
    admit_schema(&bundle.case)?;
    if let Some(contract) = &bundle.case.contract {
        ensure!(
            Some(contract) == bundle.contract.as_ref(),
            "The retained case contract differs"
        );
    }
    ensure!(
        bundle.semantics_sha256 == semantics_hash(),
        "The fixed HOL semantics identity differs"
    );
    ensure!(
        bundle
            .checker_identity
            .get("hol")
            .and_then(serde_json::Value::as_str)
            == Some(HOL)
            && bundle
                .checker_identity
                .get("model")
                .and_then(serde_json::Value::as_str)
                == Some(MODEL),
        "The retained checker pins differ"
    );
    admission::validate(bundle.contract.as_ref(), bundle.supplement.as_ref())?;
    ensure!(
        matches!(
            bundle.artifact.optimization.as_str(),
            "none" | "speed" | "speed_and_size" | "external"
        ),
        "The optimization mode is invalid"
    );
    if is_x86(bundle) {
        x86::validate(&bundle.artifact)?;
    } else {
        ensure!(
            bundle.artifact.target.starts_with("aarch64"),
            "The artifact target {} has no selected ISA proof",
            bundle.artifact.target
        );
        ensure!(
            !bundle.artifact.bytes.is_empty()
                && bundle.artifact.bytes.len() <= 1024 * 1024
                && bundle.artifact.bytes.len().is_multiple_of(4),
            "The AArch64 byte range is invalid"
        );
        ensure!(
            bundle.artifact.code_address.is_multiple_of(4),
            "The code address {:#x} is not aligned",
            bundle.artifact.code_address
        );
    }
    ensure!(
        bundle.max_steps > 0 && bundle.max_steps <= 1_000_000,
        "The proof search bound {} is outside 1..=1000000",
        bundle.max_steps
    );
    Ok(())
}

fn identity(bundle: &Bundle) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(bundle)?);
    hash.update(driver::TEMPLATE.as_bytes());
    hash.update(driver::STANDARD_PROOF.as_bytes());
    hash.update(driver::STOCK_DECODE_ADMISSION.as_bytes());
    hash.update(driver::ARM_MEMORY_SUPPORT.as_bytes());
    hash.update(specification::expression(&bundle.case).as_bytes());
    hash.update(specification::checks(&bundle.case).as_bytes());
    hash.update(specification::case_term(&bundle.case).as_bytes());
    hash.update(specification::loop_definitions(&bundle.case).as_bytes());
    hash.update(specification::recursive_expression(&bundle.case).as_bytes());
    hash.update(SEMANTICS.as_bytes());
    hash.update(checker::EXPRESSION.as_bytes());
    hash.update(include_bytes!("assembly_proof/admission.rs"));
    hash.update(include_bytes!("assembly_proof/contract.rs"));
    hash.update(include_bytes!("assembly_proof/specification.rs"));
    hash.update(include_bytes!("../case_contract.rs"));
    hash.update(include_bytes!("assembly_proof.rs"));
    hash.update(include_bytes!("assembly_proof/setup.rs"));
    hash.update(include_bytes!("assembly_proof/evidence.rs"));
    hash.update(include_bytes!("assembly_proof/buffers.rs"));
    if is_x86(bundle) {
        hash.update(x86::template().as_bytes());
        hash.update(x86::standard_proof().as_bytes());
        hash.update(include_bytes!("assembly_proof/x86.rs"));
        hash.update(include_bytes!("assembly_proof/x86_driver.rs"));
    }
    hash.update(include_bytes!("assembly_proof/loops.rs"));
    hash.update(include_bytes!("assembly_proof/loop_composition.rs"));
    hash.update(include_bytes!("assembly_proof/jump_tables.rs"));
    hash.update(jump_tables::COMPARISON_FIXTURE);
    hash.update(jump_tables::COMPARISON_CASE);
    hash.update(HOL.as_bytes());
    hash.update(MODEL.as_bytes());
    Ok(format!("{:x}", hash.finalize()))
}

#[derive(Clone, Copy)]
enum KernelControl {
    None,
    ExtraAxiom,
    WrongSpecification,
    ChangedSpecificationSample,
    WrongEvaluatorSample,
    WrongRecursiveSpecification,
    WrongInvariant,
    FalseContract,
    SkipComposition,
    ContradictoryBufferWitness,
    NarrowedBufferClaim,
}

fn render(bundle: &Bundle, control: KernelControl) -> Result<String> {
    let bytes = bundle
        .artifact
        .bytes
        .iter()
        .map(|value| format!("word {value}"))
        .collect::<Vec<_>>()
        .join(";");
    let specification = specification::expression(&bundle.case);
    let specification = match control {
        KernelControl::WrongSpecification => format!("word_xor ({specification}) (word 1)"),
        _ => specification,
    };
    let recursive = specification::recursive_expression(&bundle.case);
    let recursive = if matches!(control, KernelControl::WrongRecursiveSpecification) {
        format!("word_xor ({recursive}) (word 1)")
    } else {
        recursive
    };
    let checks = specification::checks(&bundle.case);
    let checks = if matches!(
        control,
        KernelControl::WrongEvaluatorSample | KernelControl::ChangedSpecificationSample
    ) {
        let expected = bundle.case.expected()[0];
        checks.replacen(
            &format!("`word {expected}:int64`"),
            &format!("`word {}:int64`", expected ^ 1),
            1,
        )
    } else {
        checks
    };
    let template = if is_x86(bundle) {
        x86::template()
    } else {
        driver::TEMPLATE.to_owned()
    };
    let machine_proof = if is_x86(bundle) {
        x86::standard_proof().to_owned()
    } else {
        loops::proof(bundle, control)
            .or_else(|| loop_composition::proof(bundle, control))
            .unwrap_or_else(|| driver::STANDARD_PROOF.to_owned())
    };
    let composition = contract::composition(bundle.contract.is_some(), control);
    let composition = if is_x86(bundle) {
        composition.replace("armstate", "x86state")
    } else {
        composition
    };
    Ok(buffers::render(
        template,
        &bundle.case,
        if is_x86(bundle) { 1048584 } else { 1048576 },
        control,
    )
    .replace("@@ARTIFACT_PROOF@@", &machine_proof)
    .replace(
        "@@BUFFER_WITNESS@@",
        &buffers::witness(
            &bundle.case,
            bundle.artifact.code_address,
            bundle.artifact.bytes.len(),
            if is_x86(bundle) { 1048584 } else { 1048576 },
            control,
        ),
    )
    .replace(
        "@@MEMORY_SUPPORT@@",
        if is_x86(bundle) {
            "needs \"x86/proofs/consttime.ml\";;"
        } else {
            driver::ARM_MEMORY_SUPPORT
        },
    )
    .replace(
        "@@STOCK_DECODE_ADMISSION@@",
        if is_x86(bundle) {
            ""
        } else {
            driver::STOCK_DECODE_ADMISSION
        },
    )
    .replace(
        "@@STOCK_DECODE_AUDIT@@",
        if is_x86(bundle) {
            ""
        } else {
            "else if not lab_stock_decode_audit then failwith \"Missing stock decode admission audit\""
        },
    )
    .replace(
        "@@JUMP_TABLE_DECODE@@",
        &jump_tables::decode_probe(&bundle.artifact),
    )
    .replace(
        "@@CONTRACT_SOURCE@@",
        &contract::source(
            bundle.contract.as_ref(),
            bundle.supplement.as_ref(),
            control,
        ),
    )
    .replace("@@CONTRACT_COMPOSITION@@", &composition)
    .replace(
        "@@CONTRACT_AUDIT@@",
        contract::audit(bundle.contract.is_some()),
    )
    .replace(
        "@@CONTRACT_ACCEPT@@",
        if bundle.contract.is_some() {
            "Printf.printf \"\\nCOMPILER_LAB_CONTRACT_ACCEPT:@@IDENTITY@@\\n%!\";"
        } else {
            ""
        },
    )
    .replace(
        "@@SUPPLEMENT_LEMMAS@@",
        &admission::lemmas(bundle.supplement.as_ref()),
    )
    .replace(
        "@@TACTIC_MACHINE@@",
        &admission::stage(bundle.supplement.as_ref(), "machine-final"),
    )
    .replace(
        "@@TACTIC_SPEC@@",
        &admission::stage(bundle.supplement.as_ref(), "specification"),
    )
    .replace(
        "@@TACTIC_RECURSIVE@@",
        &admission::stage(bundle.supplement.as_ref(), "recursive-specification"),
    )
    .replace("@@CASE@@", &specification::case_term(&bundle.case))
    .replace(
        "@@CHECKER_HASH@@",
        &format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&bundle.checker_identity)?)
        ),
    )
    .replace("@@RECURSIVE_SPEC@@", &recursive)
    .replace("@@SEMANTICS_HASH@@", &semantics_hash())
    .replace(
        "@@ARTIFACT_HASH@@",
        &format!("{:x}", Sha256::digest(&bundle.artifact.bytes)),
    )
    .replace("@@HOL@@", HOL)
    .replace("@@MODEL@@", MODEL)
    .replace("@@BYTES@@", &format!("[{bytes}]"))
    .replace(
        "@@UNROLLED_DEFINITIONS@@",
        &specification::loop_definitions(&bundle.case),
    )
    .replace("@@SPEC@@", &specification)
    .replace("@@CHECKS@@", &checks)
    .replace("@@ADDRESS@@", &bundle.artifact.code_address.to_string())
    .replace("@@SIZE@@", &bundle.artifact.bytes.len().to_string())
    .replace("@@FUEL@@", &bundle.max_steps.to_string())
    .replace("@@IDENTITY@@", &identity(bundle)?)
    .replace(
        "@@AXIOM_CONTROL@@",
        if matches!(control, KernelControl::ExtraAxiom) {
            "let _ = new_axiom `T`;;"
        } else {
            ""
        },
    ))
}

fn with_artifact_bytes(bundle: &Bundle, bytes: Vec<u8>) -> Bundle {
    Bundle {
        schema: bundle.schema,
        claim: bundle.claim.clone(),
        case: bundle.case.clone(),
        artifact: NativeArtifact {
            code_address: bundle.artifact.code_address,
            bytes,
            target: bundle.artifact.target.clone(),
            optimization: bundle.artifact.optimization.clone(),
            compiler: bundle.artifact.compiler.clone(),
            flags: bundle.artifact.flags.clone(),
            isa_flags: bundle.artifact.isa_flags.clone(),
            call_convention: bundle.artifact.call_convention.clone(),
        },
        max_steps: bundle.max_steps,
        semantics_sha256: bundle.semantics_sha256.clone(),
        checker_identity: bundle.checker_identity.clone(),
        contract: bundle.contract.clone(),
        supplement: bundle.supplement.clone(),
    }
}

fn check(
    session: &mut Session,
    tools: &Tools,
    bundle: &Bundle,
    directory: &str,
) -> Result<ResultEntry> {
    ensure!(
        bundle.checker_identity == tools.identity,
        "The retained checker runtime identity differs"
    );
    evidence::write(session, directory, bundle)?;
    evidence::read(&session.root.join(directory))?;
    let mut result = ResultEntry {
        optimization: bundle.artifact.optimization.clone(),
        identity: identity(bundle)?,
        outcome: Outcome::Unverified,
        kernel_runs: 0,
        controls: Vec::new(),
        detail: String::new(),
        first_attempt_outcome: None,
        supplement_applied: bundle.supplement.is_some(),
        machine_proof: if is_x86(bundle) {
            "x86-symbolic-execution"
        } else if uses_invariant(bundle) {
            "aarch64-loop-invariant"
        } else {
            "aarch64-symbolic-execution"
        },
    };
    if bundle.supplement.is_some() {
        let mut first: Bundle = serde_json::from_slice(&serde_json::to_vec(bundle)?)?;
        first.supplement = None;
        let (outcome, detail) = kernel(
            session,
            tools,
            &first,
            &format!("{directory}/first-attempt"),
            KernelControl::None,
        )?;
        result.first_attempt_outcome = Some(outcome);
        session.write(&format!("{directory}/attempts.json"), &serde_json::json!({
            "first_attempt": {"outcome": outcome, "detail": detail, "supplement": false},
            "budgeted": {"attempts_submitted": 1, "fresh_acceptance_runs_needed": 2},
            "generation_metadata_trusted": false,
            "selection": "One supplied supplement. Every local baseline failure remains in the evidence."
        }))?;
    }
    for round in ["initial", "independent-recheck"] {
        let (outcome, detail) = kernel(
            session,
            tools,
            bundle,
            &format!("{directory}/{round}"),
            KernelControl::None,
        )?;
        if !is_x86(bundle) {
            let path = session
                .root
                .join(directory)
                .join(round)
                .join("stock-decode-admission.json");
            result.controls = if path.is_file() {
                read_json(&path, 1024 * 1024)?
            } else {
                stock_decode_controls("", &result.identity)
            };
        }
        result.kernel_runs += 1;
        if result.first_attempt_outcome.is_none() {
            result.first_attempt_outcome = Some(outcome);
        }
        if outcome != Outcome::Pass {
            result.outcome = outcome;
            result.detail = detail;
            return Ok(result);
        }
    }
    result
        .controls
        .extend(evidence::controls(session, directory, bundle)?);
    result.controls.extend(check_jump_table_controls(
        session, tools, bundle, directory,
    )?);
    // Choose a constant that differs at the first stored input.
    let constant = if bundle.case.expected()[0] == 0 {
        32
    } else {
        0
    };
    let wrong_bytes = if is_x86(bundle) {
        x86::wrong_result(u32::from(constant == 32))
    } else {
        vec![constant, 0, 128, 210, 192, 3, 95, 214]
    };
    let wrong = with_artifact_bytes(bundle, wrong_bytes);
    let (outcome, detail) = kernel(
        session,
        tools,
        &wrong,
        &format!("{directory}/wrong-result"),
        KernelControl::None,
    )?;
    result.controls.push(Control {
        name: "wrong-result".into(),
        rejected: outcome == Outcome::Fail
            && detail == "The kernel rejected a concrete result mismatch.",
        detail,
    });
    let (outcome, detail) = kernel(
        session,
        tools,
        bundle,
        &format!("{directory}/unexpected-axiom"),
        KernelControl::ExtraAxiom,
    )?;
    result.controls.push(Control {
        name: "unexpected-axiom".into(),
        rejected: outcome == Outcome::Fail,
        detail,
    });
    let (outcome, detail) = kernel(
        session,
        tools,
        bundle,
        &format!("{directory}/wrong-specification"),
        KernelControl::WrongSpecification,
    )?;
    result.controls.push(Control {
        name: "wrong-specification".into(),
        rejected: outcome == Outcome::Fail
            && (detail.contains("COMPILER_LAB_SPEC_VALUE_MISMATCH:")
                || detail.contains("COMPILER_LAB_EQUIVALENCE_REJECT:")),
        detail,
    });
    let (outcome, detail) = kernel(
        session,
        tools,
        bundle,
        &format!("{directory}/changed-specification-sample"),
        KernelControl::ChangedSpecificationSample,
    )?;
    result.controls.push(Control {
        name: "changed-specification-sample".into(),
        rejected: outcome == Outcome::Fail
            && (detail.contains("COMPILER_LAB_SPEC_MISMATCH:")
                || detail.contains("COMPILER_LAB_SPEC_VALUE_MISMATCH:")),
        detail,
    });
    for (name, control, marker) in [
        (
            "wrong-evaluator-sample",
            KernelControl::WrongEvaluatorSample,
            "COMPILER_LAB_SPEC_MISMATCH:",
        ),
        (
            "non-equivalent-recursive-specification",
            KernelControl::WrongRecursiveSpecification,
            "COMPILER_LAB_RECURSIVE_REJECT:",
        ),
        (
            "wrong-loop-invariant",
            KernelControl::WrongInvariant,
            "Loop invariant proof failed:",
        ),
    ] {
        if matches!(control, KernelControl::WrongInvariant) && !uses_invariant(bundle) {
            continue;
        }
        let (outcome, detail) = kernel(
            session,
            tools,
            bundle,
            &format!("{directory}/{name}"),
            control,
        )?;
        result.controls.push(Control {
            name: name.into(),
            rejected: outcome == Outcome::Fail && detail.contains(marker),
            detail,
        });
    }
    if bundle.contract.is_some() {
        for (name, control, marker) in [
            (
                "false-contract",
                KernelControl::FalseContract,
                "COMPILER_LAB_CONTRACT_REJECT:",
            ),
            (
                "skipped-contract-composition",
                KernelControl::SkipComposition,
                "Contract composition mismatch",
            ),
        ] {
            let (outcome, detail) = kernel(
                session,
                tools,
                bundle,
                &format!("{directory}/{name}"),
                control,
            )?;
            result.controls.push(Control {
                name: name.into(),
                rejected: matches!(outcome, Outcome::Fail | Outcome::Unverified)
                    && detail.contains(marker),
                detail,
            });
        }
    }
    if bundle.case.buffers.is_some() {
        let (outcome, detail) = kernel(
            session,
            tools,
            bundle,
            &format!("{directory}/contradictory-buffer-witness"),
            KernelControl::ContradictoryBufferWitness,
        )?;
        result.controls.push(Control {
            name: "contradictory-buffer-witness".into(),
            rejected: outcome == Outcome::Fail
                && detail.starts_with("COMPILER_LAB_BUFFER_WITNESS_REJECT:"),
            detail,
        });
        let (outcome, detail) = kernel(
            session,
            tools,
            bundle,
            &format!("{directory}/one-byte-short-claim"),
            KernelControl::NarrowedBufferClaim,
        )?;
        result.controls.push(Control {
            name: "one-byte-short-claim".into(),
            rejected: matches!(outcome, Outcome::Fail | Outcome::Unverified),
            detail,
        });
    }
    for (name, proposal) in [
        (
            "supplement-extra-axiom",
            serde_json::json!({
                "schema": 1, "generation": {}, "stages": {"machine-final": [{"tactic": "new_axiom", "term": "F"}]}
            }),
        ),
        (
            "supplement-changed-claim",
            serde_json::json!({
                "schema": 1, "generation": {}, "claim": "T", "stages": {}
            }),
        ),
        (
            "supplement-changed-specification",
            serde_json::json!({
                "schema": 1, "generation": {}, "specification": "\\x y:int64. word 0", "stages": {}
            }),
        ),
        (
            "supplement-ocaml-escape",
            serde_json::json!({
                "schema": 1, "generation": {}, "stages": {"machine-final": [{"tactic": "cases", "term": "`;; exit 0;;`T"}]}
            }),
        ),
    ] {
        session.write(
            &format!("{directory}/controls/{name}/proposal.json"),
            &proposal,
        )?;
        let parsed = serde_json::from_value::<admission::Supplement>(proposal);
        let rejection = match parsed {
            Ok(value) => admission::validate(None, Some(&value)),
            Err(error) => Err(error.into()),
        };
        let control = Control {
            name: name.into(),
            rejected: rejection.is_err(),
            detail: rejection.err().map_or_else(
                || "The parsed admission gate accepted the invalid supplement.".into(),
                |error| format!("The parsed admission gate rejected the supplement: {error:#}"),
            ),
        };
        session.write(
            &format!("{directory}/controls/{name}/rejection.json"),
            &control,
        )?;
        result.controls.push(control);
    }
    let mut incomplete: Bundle = serde_json::from_slice(&serde_json::to_vec(bundle)?)?;
    incomplete.max_steps = 0;
    let (outcome, detail) = kernel(
        session,
        tools,
        &incomplete,
        &format!("{directory}/incomplete-bound"),
        KernelControl::None,
    )?;
    result.controls.push(Control {
        name: "incomplete-bound".into(),
        rejected: outcome == Outcome::Unverified
            && detail == "The kernel proof reached its machine execution search bound.",
        detail,
    });
    let unsupported = with_artifact_bytes(
        bundle,
        if is_x86(bundle) {
            x86::unsupported()
        } else {
            vec![255; 4]
        },
    );
    let (outcome, detail) = kernel(
        session,
        tools,
        &unsupported,
        &format!("{directory}/unsupported-instruction"),
        KernelControl::None,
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

fn check_jump_table_controls(
    session: &mut Session,
    tools: &Tools,
    bundle: &Bundle,
    directory: &str,
) -> Result<Vec<Control>> {
    if !jump_tables::has_table(&bundle.artifact) {
        return Ok(Vec::new());
    }
    let comparison = jump_tables::comparison_artifact()?;
    let comparison_case: Case = serde_json::from_slice(jump_tables::COMPARISON_CASE)?;
    comparison_case.validate()?;
    session.write(
        &format!("{directory}/controls/jump-table-reference/case.json"),
        &comparison_case,
    )?;
    session.write(
        &format!("{directory}/controls/jump-table-reference/artifact.json"),
        &comparison,
    )?;
    write_bytes(
        session,
        &format!("{directory}/controls/jump-table-reference/artifact.bin"),
        &comparison.bytes,
    )?;
    let mut variants = jump_tables::negative_controls(&bundle.artifact, &comparison);
    let mut controls = Vec::with_capacity(3);
    for name in [
        "corrupted-table-entry",
        "off-by-one-clamp",
        "swapped-case-table",
    ] {
        let position = variants
            .iter()
            .position(|(candidate, _)| *candidate == name)
            .filter(|_| name != "swapped-case-table" || comparison_case != bundle.case);
        let control = if let Some(position) = position {
            let (_, bytes) = variants.swap_remove(position);
            let changed = with_artifact_bytes(bundle, bytes);
            let (outcome, detail) = kernel(
                session,
                tools,
                &changed,
                &format!("{directory}/{name}"),
                KernelControl::None,
            )?;
            let rejected = (outcome == Outcome::Fail
                && detail == "The kernel rejected a concrete result mismatch.")
                || (outcome == Outcome::Unverified
                    && detail == "The kernel proof did not close every goal.");
            session.write(&format!("{directory}/{name}/control-result.json"), &serde_json::json!({
                "outcome": outcome, "rejected": rejected, "detail": detail,
                "identity": identity(&changed)?,
                "boundary": "A proof rejection is not a proof of an incorrect dispatch. Unsupported and resource results do not count as rejection."
            }))?;
            Control {
                name: name.into(),
                rejected,
                detail,
            }
        } else {
            Control {
                name: name.into(),
                rejected: false,
                detail: "No distinct captured table mutation is available. Admission remains incomplete.".into(),
            }
        };
        controls.push(control);
    }
    Ok(controls)
}

fn kernel(
    session: &mut Session,
    tools: &Tools,
    bundle: &Bundle,
    directory: &str,
    control: KernelControl,
) -> Result<(Outcome, String)> {
    let script = render(bundle, control)?;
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
    let goals = output
        .lines()
        .filter_map(|line| line.strip_prefix("COMPILER_LAB_GOAL_JSON:"))
        .map(serde_json::from_str::<serde_json::Value>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    session.write(&format!("{directory}/remaining-goals.json"), &goals)?;
    if output.contains("\n[compiler-lab: output limit reached]\n") {
        return Ok((
            Outcome::Unverified,
            "The kernel process evidence is truncated.".into(),
        ));
    }
    let decode_controls = if is_x86(bundle) {
        Vec::new()
    } else {
        let controls = stock_decode_controls(&output, &identity(bundle)?);
        session.write(
            &format!("{directory}/stock-decode-admission.json"),
            &controls,
        )?;
        controls
    };
    let composed_invariant = loop_composition::supports(bundle);
    let failure = kernel_failure(&output);
    if failure == Some("Unexpected kernel axiom") {
        return Ok((
            Outcome::Fail,
            "The kernel axiom check rejected an extra axiom.".into(),
        ));
    }
    if failure == Some("Concrete result mismatch") {
        return Ok((
            Outcome::Fail,
            "The kernel rejected a concrete result mismatch.".into(),
        ));
    }
    if failure == Some("Case specification mismatch") {
        let detail = output
            .lines()
            .find(|line| line.starts_with("COMPILER_LAB_SPEC_MISMATCH:"))
            .unwrap_or("The case specification differs from the evaluator.");
        return Ok((Outcome::Fail, detail.into()));
    }
    if failure == Some("Specification value mismatch") {
        let detail = output
            .lines()
            .find(|line| line.starts_with("COMPILER_LAB_SPEC_VALUE_MISMATCH:"))
            .unwrap_or("The specification value differs from the evaluator.");
        return Ok((Outcome::Fail, detail.into()));
    }
    for (message, marker, outcome) in [
        (
            "Case specification equivalence failed",
            "COMPILER_LAB_EQUIVALENCE_REJECT:",
            Outcome::Fail,
        ),
        (
            "Recursive specification equivalence failed",
            "COMPILER_LAB_RECURSIVE_REJECT:",
            Outcome::Fail,
        ),
        (
            "Contract source proof failed",
            "COMPILER_LAB_CONTRACT_REJECT:",
            Outcome::Unverified,
        ),
    ] {
        if failure == Some(message) {
            let detail = output
                .lines()
                .find(|line| line.starts_with(marker))
                .unwrap_or(message);
            return Ok((outcome, detail.into()));
        }
    }
    if failure == Some("Buffer witness rejected") {
        let detail = output
            .lines()
            .find(|line| line.starts_with("COMPILER_LAB_BUFFER_WITNESS_REJECT:"))
            .unwrap_or("The buffer witness premises are unsatisfiable.");
        return Ok((Outcome::Fail, detail.into()));
    }
    if matches!(
        failure,
        Some("Loop invariant rejected" | "Contract composition mismatch" | "Changed theorem claim")
    ) {
        return Ok((Outcome::Fail, failure.unwrap().into()));
    }
    if let Some(detail) =
        failure.filter(|message| message.starts_with("Loop invariant proof failed:"))
    {
        let wrong_invariant = matches!(control, KernelControl::WrongInvariant);
        let rejected = if wrong_invariant && composed_invariant {
            let proof_identity = identity(bundle)?;
            detail == "Loop invariant proof failed: Kernel-refuted loop invariant obligation"
                && output.lines().any(|line| {
                    line.strip_prefix("COMPILER_LAB_INVARIANT_REFUTED:")
                        == Some(proof_identity.as_str())
                })
                && output.lines().any(|line| {
                    line.strip_prefix("COMPILER_LAB_NONREFUTABLE_INVARIANT_CONTROL:")
                        == Some(proof_identity.as_str())
                })
        } else {
            wrong_invariant
        };
        return Ok((
            if rejected {
                Outcome::Fail
            } else {
                Outcome::Unverified
            },
            detail.into(),
        ));
    }
    if output
        .lines()
        .any(|line| line.starts_with("LAB_UNSUPPORTED_DECODE:"))
    {
        return Ok((
            Outcome::Unverified,
            jump_tables::unsupported_decode(&bundle.artifact, &output).unwrap_or_else(|| {
                "The established decoder did not provide an execution rule.".into()
            }),
        ));
    }
    if failure == Some("Incomplete machine execution bound") {
        return Ok((
            Outcome::Unverified,
            "The kernel proof reached its machine execution search bound.".into(),
        ));
    }
    if failure == Some("TAC_PROOF: Unsolved goals") {
        return Ok((
            Outcome::Unverified,
            "The kernel proof did not close every goal.".into(),
        ));
    }
    if !process_passed(&process) || output.contains("Error:") || output.contains("Exception:") {
        return Ok((Outcome::Unverified, "The model or proof procedure did not establish the claim. Retain the raw kernel output.".into()));
    }
    let proof_identity = identity(bundle)?;
    let expected = format!("COMPILER_LAB_KERNEL_ACCEPT:{proof_identity}");
    let accepted = output.lines().any(|line| line == expected);
    let sample_marker = format!(
        "COMPILER_LAB_SPEC_ACCEPT:{}:{}",
        proof_identity,
        specification::check_count(&bundle.case)
    );
    let accepted = accepted && output.lines().any(|line| line == sample_marker);
    let equivalence_marker = format!("COMPILER_LAB_EQUIVALENCE_ACCEPT:{proof_identity}");
    let accepted = accepted && output.lines().any(|line| line == equivalence_marker);
    let invariant_marker = format!("COMPILER_LAB_LOOP_INVARIANT_ACCEPT:{proof_identity}");
    let accepted = accepted
        && (!(loops::supports(bundle) || composed_invariant)
            || output.lines().any(|line| line == invariant_marker));
    let accepted = accepted
        && (!composed_invariant
            || output.lines().any(|line| {
                line.strip_prefix("COMPILER_LAB_NONREFUTABLE_INVARIANT_CONTROL:")
                    == Some(proof_identity.as_str())
            }));
    let witness_marker = format!(
        "COMPILER_LAB_BUFFER_WITNESS_ACCEPT:{}:{}",
        proof_identity,
        buffers::witness_count(&bundle.case)
    );
    let accepted = accepted
        && (bundle.case.buffers.is_none() || output.lines().any(|line| line == witness_marker));
    let contract_marker = format!("COMPILER_LAB_CONTRACT_ACCEPT:{proof_identity}");
    let accepted = accepted
        && (bundle.contract.is_none() || output.lines().any(|line| line == contract_marker));
    let accepted = accepted && decode_controls.iter().all(|control| control.rejected);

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

fn stock_decode_controls(output: &str, identity: &str) -> Vec<Control> {
    let baseline = format!("COMPILER_LAB_STOCK_DECODE_BASELINE:{identity}");
    let audit = format!("COMPILER_LAB_STOCK_DECODE_AUDIT:{identity}");
    let completed =
        output.lines().any(|line| line == baseline) && output.lines().any(|line| line == audit);
    [
        (
            "swapped-rn-rm",
            "decode-conclusion-mismatch",
            "The stock theorem exchanges Rn and Rm: 0x9ac109c2 decodes as arm_UDIV X2 X14 X1.",
        ),
        (
            "sdiv-variant",
            "decode-conclusion-mismatch",
            "The stock decoder proves NONE for the SDIV variant 0x9ace0c22.",
        ),
        (
            "different-instruction-word",
            "decode-conclusion-mismatch",
            "The stock theorem uses a different instruction word: 0x9ace0823 decodes as arm_UDIV X3 X1 X14.",
        ),
        (
            "open-hypothesis",
            "open-hypothesis",
            "The exact UDIV decode theorem has the open hypothesis T.",
        ),
    ]
    .into_iter()
    .map(|(name, reason, candidate)| {
        let marker = format!("COMPILER_LAB_STOCK_DECODE_REJECT:{identity}:{name}:{reason}");
        let rejected = completed && output.lines().any(|line| line == marker);
        Control {
            name: format!("stock-decode-admission-{name}"),
            rejected,
            detail: if rejected {
                format!(
                    "{candidate} The same exact closed admission check rejects it with {reason} after the proved baseline."
                )
            } else {
                format!(
                    "The stock decode admission audit lacks exact baseline, rejection, or completion evidence for {name}."
                )
            },
        }
    })
    .collect()
}

fn kernel_failure(output: &str) -> Option<&str> {
    for (start, _) in output.match_indices("Exception:") {
        if start != 0 && output.as_bytes()[start - 1] != b'\n' {
            continue;
        }
        let value = output[start + "Exception:".len()..].trim_start();
        let Some(value) = value.strip_prefix("Failure") else {
            continue;
        };
        let Some(message) = value.trim_start().strip_prefix('"') else {
            continue;
        };
        let mut escaped = false;
        for (index, byte) in message.bytes().enumerate() {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                let suffix = &message[index + 1..];
                return (suffix.lines().next()?.trim_end() == ".").then_some(&message[..index]);
            }
        }
    }
    None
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
    let metadata = fs::metadata(path)
        .with_context(|| format!("The proof evidence is absent at {}", path.display()))?;
    ensure!(
        metadata.len() <= max,
        "The evidence file exceeds its size limit: {}",
        path.display()
    );
    let mut bytes = Vec::new();
    File::open(path)
        .with_context(|| format!("Cannot open the proof evidence at {}", path.display()))?
        .take(max + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= max,
        "The evidence file exceeds its size limit: {}",
        path.display()
    );
    Ok(bytes)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path, max: u64) -> Result<T> {
    let bytes = read_limited(path, max)?;
    serde_json::from_slice(&bytes)
        .with_context(|| format!("Decode the proof evidence {}", path.display()))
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

    #[test]
    fn stock_decode_marker_gate_requires_exact_complete_audit() {
        let controls = [
            ("swapped-rn-rm", "decode-conclusion-mismatch"),
            ("sdiv-variant", "decode-conclusion-mismatch"),
            ("different-instruction-word", "decode-conclusion-mismatch"),
            ("open-hypothesis", "open-hypothesis"),
        ];
        let mut output = String::from("COMPILER_LAB_STOCK_DECODE_BASELINE:identity\n");
        for (name, reason) in controls {
            output.push_str(&format!(
                "COMPILER_LAB_STOCK_DECODE_REJECT:identity:{name}:{reason}\n"
            ));
        }
        assert!(
            stock_decode_controls(&output, "identity")
                .iter()
                .all(|control| !control.rejected)
        );
        output.push_str("COMPILER_LAB_STOCK_DECODE_AUDIT:identity\n");
        assert!(
            stock_decode_controls(&output, "identity")
                .iter()
                .all(|control| control.rejected)
        );
        assert!(
            stock_decode_controls(&output, "other-identity")
                .iter()
                .all(|control| !control.rejected)
        );
        let wrong_reason = output.replace(
            "open-hypothesis:open-hypothesis",
            "open-hypothesis:decode-conclusion-mismatch",
        );
        let controls = stock_decode_controls(&wrong_reason, "identity");
        assert!(controls[..3].iter().all(|control| control.rejected));
        assert!(!controls[3].rejected);
        let no_baseline = output.replace("COMPILER_LAB_STOCK_DECODE_BASELINE:identity\n", "");
        assert!(
            stock_decode_controls(&no_baseline, "identity")
                .iter()
                .all(|control| !control.rejected)
        );
    }

    fn bundle() -> Bundle {
        Bundle {
            schema: 2,
            claim: CLAIM.into(),
            case: Case {
                schema: crate::case::SCHEMA,
                seed: 1,
                inputs: vec![[0, 0]],
                steps: vec![Step::scalar(Op::Add, 0)],
                buffers: None,
                contract: None,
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
            semantics_sha256: semantics_hash(),
            checker_identity: serde_json::json!({"hol": HOL, "model": MODEL}),
            contract: None,
            supplement: None,
        }
    }

    /// An out-of-range bound and an unaligned address name their values.
    #[test]
    fn bundle_refusals_name_their_values() {
        let mut bundle = bundle();
        bundle.max_steps = 0;
        assert_eq!(
            validate(&bundle).unwrap_err().to_string(),
            "The proof search bound 0 is outside 1..=1000000"
        );
        bundle.max_steps = 4096;
        bundle.artifact.code_address = 4098;
        assert_eq!(
            validate(&bundle).unwrap_err().to_string(),
            "The code address 0x1002 is not aligned"
        );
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
    fn kernel_failure_reads_single_line_and_wrapped_values() {
        assert_eq!(
            kernel_failure("Exception: Failure \"Unexpected kernel axiom\".\n"),
            Some("Unexpected kernel axiom")
        );
        let wrapped = "Exception:\nFailure\n \"Loop invariant proof failed: ARM_CONV: can't find aligned_bytes_loaded (pc: `read PC s6 = returnaddress`)\".\n";
        assert_eq!(
            kernel_failure(wrapped),
            Some(
                "Loop invariant proof failed: ARM_CONV: can't find aligned_bytes_loaded (pc: `read PC s6 = returnaddress`)"
            )
        );
        assert_eq!(
            kernel_failure(r#"Exception: Failure "quoted \"value\""."#),
            Some(r#"quoted \"value\""#)
        );
    }

    #[test]
    fn kernel_failure_keeps_unrelated_output_distinct() {
        assert_eq!(kernel_failure("Exception: Invalid_argument \"x\".\n"), None);
        assert_eq!(
            kernel_failure(
                "diagnostic: Exception: Failure \"Loop invariant proof failed: unrelated\".\n"
            ),
            None
        );
        assert_eq!(
            kernel_failure("Exception:\nFailure\n \"unrelated failure\".\n"),
            Some("unrelated failure")
        );
    }

    #[test]
    fn kernel_failure_rejects_incomplete_exception_values() {
        assert_eq!(kernel_failure("Exception:\nFailure\n"), None);
        assert_eq!(kernel_failure("Exception: Failure \"unfinished"), None);
        assert_eq!(
            kernel_failure("Exception: Failure \"Unexpected kernel axiom\"\n"),
            None
        );
        assert_eq!(
            kernel_failure("Exception: Failure \"Unexpected kernel axiom\" trailing\n"),
            None
        );
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;

    fn retained() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        let bundle: Bundle = serde_json::from_value(serde_json::json!({
            "checker_identity": {"hol": HOL, "model": MODEL},
            "schema": 2, "claim": CLAIM, "semantics_sha256": semantics_hash(), "case": {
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
            render(&bundle, KernelControl::None).unwrap(),
        )
        .unwrap();
        for (name, text) in [
            ("lab_eval.ml", SEMANTICS.to_owned()),
            ("case-term.txt", specification::case_term(&bundle.case)),
            (
                "unrolled-definitions.ml",
                specification::loop_definitions(&bundle.case),
            ),
            (
                "recursive-specification.txt",
                specification::recursive_expression(&bundle.case),
            ),
        ] {
            fs::write(temp.path().join(name), text).unwrap();
        }
        for (name, value) in [
            (
                "contract.json",
                serde_json::to_value(&bundle.contract).unwrap(),
            ),
            (
                "supplement.json",
                serde_json::to_value(&bundle.supplement).unwrap(),
            ),
            (
                "proof-identity.json",
                evidence::identity_record(&bundle).unwrap(),
            ),
        ] {
            fs::write(temp.path().join(name), serde_json::to_vec(&value).unwrap()).unwrap();
        }
        temp
    }

    #[test]
    fn offline_validator_rejects_changed_and_absent_retained_files() {
        for name in [
            "artifact.bin",
            "case-specification.txt",
            "certificate.ml",
            "lab_eval.ml",
            "case-term.txt",
            "recursive-specification.txt",
            "unrolled-definitions.ml",
            "contract.json",
            "supplement.json",
            "proof-identity.json",
        ] {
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
        bundle.case.steps[0] = crate::evaluator::Step::scalar(crate::integer::Op::Sub, 0);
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
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: crate::process::ProcessStatus::Success,
            exit_code: Some(0),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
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
