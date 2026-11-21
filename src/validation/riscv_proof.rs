//! Exact RISC-V code capture and Sail model proofs without host execution.
//!
//! A positive result needs two fresh official and independent kernel replays.

mod proof;
mod specification;

use super::{CommonOptions, Outcome};
use crate::case::{Case, generate};
use crate::engine::{NativeArtifact, build_function};
use anyhow::{Context, Result, ensure};
use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::settings::{self, Configurable};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

const TARGET: &str = "riscv64-unknown-linux-gnu";
const CLAIM: &str = "riscv64-sail-universal-result-return-abi-memory-v1";
const PINS: &str = include_str!("riscv_proof/pins.json");
const ASSESSMENT: &str = include_str!("riscv_proof/assessment.json");

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Pinned current-Sail proof-library output from setup-riscv-proof.py.
    #[arg(long)]
    pub proofs_root: Option<PathBuf>,
    /// Explicit scalar case JSON. The normal case generator supplies the default.
    #[arg(long, conflicts_with = "recheck")]
    pub case: Option<PathBuf>,
    /// Reproduce capture identity and repeat both fresh kernel runs.
    #[arg(long, conflicts_with = "case")]
    pub recheck: Option<PathBuf>,
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u64).range(3..=256))]
    pub size: u64,
    #[arg(
        long,
        value_delimiter = ',',
        default_value = "none,speed,speed_and_size"
    )]
    pub optimization: Vec<String>,
    /// Model load address. This is not an address in the host process.
    #[arg(long, default_value_t = 0x8000_0000)]
    pub code_address: u64,
    /// Maximum generated-model steps for the exact artifact theorem.
    #[arg(long, default_value_t = 4096, value_parser = clap::value_parser!(u64).range(1..=1000000))]
    pub max_steps: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub schema: u32,
    pub claim: String,
    pub case: Case,
    pub artifact: NativeArtifact,
    pub max_steps: u64,
    pub external_relocations: Vec<String>,
    pub traps: Vec<String>,
    pub code_and_constants_sha256: String,
    pub clif_sha256: String,
    pub clif: String,
    pub pins_sha256: String,
    pub host_architecture: String,
    pub host_execution: bool,
    pub memory: MemoryAssumptions,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryAssumptions {
    pub byte_order: String,
    pub stack_alignment: u64,
    pub stack_bytes: u64,
    pub code_read_only: bool,
    pub code_stack_disjoint: bool,
    pub permitted_reads: Vec<String>,
    pub permitted_writes: Vec<String>,
    pub preserved_integer_registers: Vec<u8>,
    pub preserved_float_registers: Vec<u8>,
    pub preserved_control_registers: Vec<String>,
    pub return_register: u8,
    pub argument_registers: [u8; 2],
    pub result_register: u8,
}

#[derive(Serialize)]
struct Entry {
    optimization: String,
    outcome: Outcome,
    capture_identity: Option<String>,
    artifact: Option<String>,
    kernel_runs: u32,
    controls: Vec<serde_json::Value>,
    model_proof: Option<serde_json::Value>,
    detail: String,
}

/// Capture the finalized internal code buffer. Reject every external relocation.
///
/// Cranelift resolves local labels and constant-pool fixups before this point.
/// No JIT module, executable allocation, or function pointer exists in this path.
pub fn capture(
    case: &Case,
    optimization: &str,
    code_address: u64,
    max_steps: u64,
) -> Result<Capture> {
    case.validate()?;
    ensure!(
        case.schema == crate::case::SCHEMA,
        "The RISC-V proof models case schema {} only. Generate with --generation scalar",
        crate::case::SCHEMA
    );
    ensure!(
        matches!(optimization, "none" | "speed" | "speed_and_size"),
        "The optimization mode {optimization} is not none, speed, or speed_and_size"
    );
    ensure!(
        code_address.is_multiple_of(4),
        "The model code address {code_address:#x} is not four-byte aligned"
    );
    ensure!(
        (1..=1_000_000).contains(&max_steps),
        "The proof bound {max_steps} is outside 1..=1000000"
    );
    let mut flags = settings::builder();
    flags.set("opt_level", optimization)?;
    flags.set("enable_verifier", "true")?;
    flags.set("use_colocated_libcalls", "false")?;
    flags.set("is_pic", "false")?;
    let triple = TARGET.parse().context("Parse the RISC-V target")?;
    let isa = cranelift_codegen::isa::lookup(triple)
        .context("Select the Cranelift RISC-V backend")?
        .finish(settings::Flags::new(flags))?;
    let mut context = cranelift_codegen::Context::new();
    context.func = build_function(case, isa.frontend_config())?;
    let clif = context.func.display().to_string();
    let call_convention = context.func.signature.call_conv.to_string();
    let compiled = context
        .compile(&*isa, &mut ControlPlane::default())
        .map_err(|error| anyhow::anyhow!("RISC-V compilation failed: {error:?}"))?;
    ensure!(
        compiled.buffer.relocs().is_empty(),
        "RISC-V capture rejects external relocations: {:?}",
        compiled.buffer.relocs()
    );
    let bytes = compiled.code_buffer().to_vec();
    ensure!(!bytes.is_empty(), "The RISC-V code buffer is empty");
    let end = code_address
        .checked_add(u64::try_from(bytes.len())?)
        .context("The model code range exceeds u64")?;
    ensure!(
        end <= (1_u64 << 56),
        "The model code range {:#x}..{end:#x} exceeds the RV64 physical address limit",
        code_address
    );
    let traps = compiled
        .buffer
        .traps()
        .iter()
        .map(|trap| format!("{trap:?}"))
        .collect();
    let artifact = NativeArtifact {
        code_address: usize::try_from(code_address)
            .context("The model code address exceeds usize")?,
        target: isa.triple().to_string(),
        optimization: optimization.to_owned(),
        compiler: "cranelift-codegen 0.137.0".to_owned(),
        flags: isa.flags().to_string(),
        isa_flags: isa.isa_flags().iter().map(ToString::to_string).collect(),
        call_convention,
        bytes,
    };
    Ok(Capture {
        schema: 1,
        claim: CLAIM.to_owned(),
        case: case.clone(),
        max_steps,
        external_relocations: Vec::new(),
        traps,
        code_and_constants_sha256: sha256(&artifact.bytes),
        clif_sha256: sha256(clif.as_bytes()),
        clif,
        pins_sha256: sha256(PINS.as_bytes()),
        host_architecture: std::env::consts::ARCH.to_owned(),
        host_execution: false,
        artifact,
        memory: MemoryAssumptions {
            byte_order: "little_endian".to_owned(),
            stack_alignment: 16,
            stack_bytes: 1024 * 1024,
            code_read_only: true,
            code_stack_disjoint: true,
            permitted_reads: vec!["code_and_constants".to_owned(), "stack".to_owned()],
            permitted_writes: vec!["stack".to_owned()],
            preserved_integer_registers: vec![
                2, 3, 4, 8, 9, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27,
            ],
            preserved_float_registers: vec![8, 9, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27],
            preserved_control_registers: vec!["fcsr".to_owned(), "vstart".to_owned()],
            return_register: 1,
            argument_registers: [10, 11],
            result_register: 10,
        },
    })
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write(
        "pins.json",
        &serde_json::from_str::<serde_json::Value>(PINS)?,
    )?;
    session.write(
        "assessment.json",
        &serde_json::from_str::<serde_json::Value>(ASSESSMENT)?,
    )?;
    session.write(
        "proof-options.json",
        &serde_json::json!({
            "case": options.case, "recheck": options.recheck, "seed": options.seed,
            "size": options.size, "optimization": options.optimization,
            "code_address": options.code_address, "max_steps": options.max_steps,
            "proofs_root": options.proofs_root,
        }),
    )?;
    let mut results = Vec::new();
    let prepared = options.proofs_root.as_ref().map(|root| {
        proof::prepare(&mut session, root)
            .map_err(|error| (proof::error_outcome(&error), format!("{error:#}")))
    });
    let work = (|| -> Result<()> {
        if let Some(path) = &options.recheck {
            let saved: Capture = read_json(path)?;
            ensure!(
                saved.schema == 1 && saved.claim == CLAIM,
                "The capture schema or claim differs"
            );
            let fresh = capture(
                &saved.case,
                &saved.artifact.optimization,
                u64::try_from(saved.artifact.code_address)?,
                saved.max_steps,
            )?;
            let mut retained = serde_json::to_value(&saved)?;
            let mut reproduced = serde_json::to_value(&fresh)?;
            // Host identity is evidence, not an input to cross compilation.
            retained
                .as_object_mut()
                .context("The retained capture is not an object")?
                .remove("host_architecture");
            reproduced
                .as_object_mut()
                .context("The fresh capture is not an object")?
                .remove("host_architecture");
            ensure!(
                retained == reproduced,
                "The retained capture differs from fresh cross compilation"
            );
            session.write("recheck/capture.json", &fresh)?;
            let mut result = entry(&fresh, "recheck/capture.json")?;
            attach_proof(
                &mut session,
                prepared.as_ref(),
                &fresh,
                "recheck/proof",
                &mut result,
            )?;
            results.push(result);
        } else {
            ensure!(
                !options.optimization.is_empty(),
                "Pass --optimization with none, speed, or speed_and_size"
            );
            let case = match &options.case {
                Some(path) => read_json(path)?,
                None => generate(options.seed, options.size as usize),
            };
            for (index, optimization) in options.optimization.iter().enumerate() {
                match capture(&case, optimization, options.code_address, options.max_steps) {
                    Ok(artifact) => {
                        let path = format!("case-{index}/capture.json");
                        session.write(&path, &artifact)?;
                        let mut result = entry(&artifact, &path)?;
                        attach_proof(
                            &mut session,
                            prepared.as_ref(),
                            &artifact,
                            &format!("case-{index}/proof"),
                            &mut result,
                        )?;
                        results.push(result);
                    }
                    Err(error) => results.push(Entry {
                        optimization: optimization.clone(),
                        outcome: Outcome::Unsupported,
                        capture_identity: None,
                        artifact: None,
                        kernel_runs: 0,
                        controls: Vec::new(),
                        model_proof: None,
                        detail: super::sentence(format!("RISC-V capture failed: {error:#}")),
                    }),
                }
            }
        }
        Ok(())
    })();
    let (outcome, detail) = match work {
        Ok(()) => {
            let outcome = [
                Outcome::HarnessError,
                Outcome::StorageLimit,
                Outcome::Timeout,
                Outcome::Fail,
                Outcome::Unavailable,
                Outcome::Unverified,
                Outcome::Unsupported,
            ]
            .into_iter()
            .find(|outcome| results.iter().any(|result| result.outcome == *outcome))
            .unwrap_or(if results.is_empty() {
                Outcome::Unverified
            } else {
                Outcome::Pass
            });
            let detail = if outcome == Outcome::Pass {
                "Every requested exact artifact passed two fresh official and independent kernel runs with all rejection controls.".to_owned()
            } else if let Some(failure) = results
                .iter()
                .find(|result| result.outcome != Outcome::Pass)
            {
                let subject = if failure.optimization == "none" {
                    "The requested artifact".to_owned()
                } else {
                    format!("The {} artifact", failure.optimization)
                };
                format!(
                    "{subject} is {}. {}",
                    failure.outcome.label(),
                    failure.detail
                )
            } else {
                "At least one requested artifact lacks a closed, replayed Sail theorem or a required rejection control.".to_owned()
            };
            (outcome, detail)
        }
        Err(error) => (proof::error_outcome(&error), format!("{error:#}")),
    };
    let detail = super::sentence(detail);
    let kernel_runs: u64 = results
        .iter()
        .map(|result| u64::from(result.kernel_runs))
        .sum();
    session.finish(&serde_json::json!({
        "schema": 1, "outcome": outcome, "claim": CLAIM, "results": results,
        "detail": detail, "kernel_runs": kernel_runs,
        "proof_model": "current-sail-riscv-archsem-v2", "toolchain": "leanprover/lean4:v4.29.0",
        "proof_domain": concat!(
            "Every u64 input pair, ambient sequential state, stack pointer, and four-byte-aligned return address. ",
            "An explicit entry-state constructor fixes control registers and loads the exact bytes. ",
            "The result in a0 equals the independent case specification. ",
            "The theorem preserves SP, psABI callee-saved registers, fcsr, vstart, entry memory, tags, and Sail output. ",
            "Every read is a bounded instruction fetch. No data reads or memory writes occur."
        ),
        "proof_limits": concat!(
            "The closed bundle proves the retained 52-byte, 13-instruction scalar artifact at 0x80000000. ",
            "It interprets the actual constant-false BEQ and final JALR. ",
            "Different captures, specifications, addresses, and bounds must close their exact obligations. ",
            "General branches and loops lack a proof. Data buffers and attached contracts remain unsupported."
        ),
        "trust_boundary": concat!(
            "Trust includes the pinned Sail, sail-riscv, Lean, and lean-sail sources. ",
            "Nix generates the ArchSem V2 model. ",
            "Trust also includes upstream support, local effect and fetch proofs, the case specification, both kernels, Nix, and the execution environment. ",
            "This lane claims no equivalence to the historical Basis model. ",
            "The mathematical sequential model does not establish hardware, operating-system, or universal compiler correctness."
        ),
    }), outcome == Outcome::Pass)
}

fn entry(capture: &Capture, path: &str) -> Result<Entry> {
    Ok(Entry {
        optimization: capture.artifact.optimization.clone(),
        outcome: Outcome::Unverified,
        capture_identity: Some(sha256(&serde_json::to_vec(capture)?)),
        artifact: Some(path.to_owned()),
        kernel_runs: 0,
        controls: Vec::new(),
        model_proof: None,
        detail: "Exact code and constants exist. The Sail execution theorem and rejection controls remain unproved.".to_owned(),
    })
}

fn attach_proof(
    session: &mut super::Session,
    prepared: Option<&Result<PathBuf, (Outcome, String)>>,
    capture: &Capture,
    directory: &str,
    result: &mut Entry,
) -> Result<()> {
    match prepared {
        None => {
            result.outcome = Outcome::Unavailable;
            result.detail = "The pinned current-Sail proof library is absent. Supply --proofs-root from setup-riscv-proof.py.".to_owned();
        }
        Some(Err((outcome, detail))) => {
            result.outcome = *outcome;
            result.detail = super::sentence(detail.clone());
        }
        Some(Ok(root)) => {
            let checked = proof::check(session, root, capture, directory)?;
            result.outcome = serde_json::from_value(checked["outcome"].clone())?;
            result.kernel_runs = checked["kernel_runs"].as_u64().unwrap_or(0) as u32;
            result.controls = checked["controls"].as_array().cloned().unwrap_or_default();
            result.detail = checked["detail"]
                .as_str()
                .unwrap_or("The proof detail is absent")
                .to_owned();
            result.model_proof = Some(checked);
        }
    }
    Ok(())
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let metadata = fs::metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            crate::process::AbsentInput {
                subject: "The RISC-V capture".to_owned(),
                path: path.display().to_string(),
            }
            .into()
        } else {
            anyhow::Error::new(error).context(format!(
                "The RISC-V capture is unreadable at {}",
                path.display()
            ))
        }
    })?;
    ensure!(
        metadata.len() <= 8 * 1024 * 1024,
        "The capture input exceeds eight MiB at {}",
        path.display()
    );
    let bytes = fs::read(path).with_context(|| {
        format!("The RISC-V capture is unreadable at {}", path.display())
    })?;
    serde_json::from_slice(&bytes).with_context(|| {
        format!(
            "The RISC-V capture does not decode at {}",
            path.display()
        )
    })
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rejected bound, address, or mode names its value.
    #[test]
    fn capture_refusals_name_their_values() {
        let case: Case = serde_json::from_str(include_str!("assembly_proof/scalar.json")).unwrap();
        let error = capture(&case, "turbo", 4096, 4096).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The optimization mode turbo is not none, speed, or speed_and_size"
        );
        let error = capture(&case, "speed", 4098, 4096).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The model code address 0x1002 is not four-byte aligned"
        );
        let error = capture(&case, "speed", 4096, 0).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The proof bound 0 is outside 1..=1000000"
        );
    }

    #[test]
    fn capture_scalar_branch_and_loop_without_host_execution() {
        for source in [
            include_str!("assembly_proof/scalar.json"),
            include_str!("assembly_proof/branch.json"),
            include_str!("assembly_proof/loop.json"),
        ] {
            let case: Case = serde_json::from_str(source).unwrap();
            for optimization in ["none", "speed", "speed_and_size"] {
                let saved = capture(&case, optimization, 0x8000_0000, 4096).unwrap();
                assert_eq!(saved.artifact.target, TARGET);
                assert!(!saved.artifact.bytes.is_empty());
                assert!(saved.external_relocations.is_empty());
                assert!(!saved.host_execution);
                assert_eq!(
                    saved.code_and_constants_sha256,
                    sha256(&saved.artifact.bytes)
                );
                let fresh = capture(&case, optimization, 0x8000_0000, 4096).unwrap();
                assert_eq!(
                    serde_json::to_value(saved).unwrap(),
                    serde_json::to_value(fresh).unwrap()
                );
            }
        }
    }

    #[test]
    fn retain_address_flags_and_bounds_in_identity() {
        let case: Case = serde_json::from_str(include_str!("assembly_proof/scalar.json")).unwrap();
        let first = capture(&case, "speed", 0x8000_0000, 4096).unwrap();
        let relocated = capture(&case, "speed", 0x8001_0000, 4096).unwrap();
        assert_eq!(first.artifact.bytes, relocated.artifact.bytes);
        assert_ne!(
            entry(&first, "capture.json").unwrap().capture_identity,
            entry(&relocated, "capture.json").unwrap().capture_identity
        );
        let bounded = capture(&case, "speed", 0x8000_0000, 1).unwrap();
        assert_ne!(
            entry(&first, "capture.json").unwrap().capture_identity,
            entry(&bounded, "capture.json").unwrap().capture_identity
        );
        assert!(!first.artifact.isa_flags.is_empty());
        assert!(!first.artifact.flags.is_empty());
        assert!(!first.artifact.call_convention.is_empty());
    }
}
