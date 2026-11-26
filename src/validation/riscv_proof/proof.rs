#[path = "admission.rs"]
mod admission;

use super::{Capture, PINS, sha256, specification};
use crate::validation::{Outcome, Session, process_passed};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

const TOOLCHAIN: &str = "leanprover/lean4:v4.29.0";
const CLAIM_TEMPLATE: &str = include_str!("current/CaptureTheorem.lean");
/// The retained Sail theorem is specialized to one captured scalar artifact.
/// Its length, instruction count, and retired-register step are fixed values.
const CLAIM_ARTIFACT_BYTES: usize = 52;

const SETUP_FILES: &[(&str, &str, bool)] = &[
    (
        "nix/setup-riscv-proof.py",
        include_str!("../../../nix/setup-riscv-proof.py"),
        true,
    ),
    (
        "nix/riscv-proof-current/default.nix",
        include_str!("../../../nix/riscv-proof-current/default.nix"),
        false,
    ),
    (
        "nix/riscv-proof-current/generate.py",
        include_str!("../../../nix/riscv-proof-current/generate.py"),
        true,
    ),
    (
        "nix/riscv-proof-current/compile_model.py",
        include_str!("../../../nix/riscv-proof-current/compile_model.py"),
        true,
    ),
    (
        "nix/riscv-proof-current/proof-library.nix",
        include_str!("../../../nix/riscv-proof-current/proof-library.nix"),
        false,
    ),
    (
        "nix/riscv-proof-current/proof_library.py",
        include_str!("../../../nix/riscv-proof-current/proof_library.py"),
        true,
    ),
];

const PROOF_SOURCES: &[(&str, &str)] = &[
    (
        "ArtifactTheorem.lean",
        include_str!("current/ArtifactTheorem.lean"),
    ),
    (
        "CaptureTheorem.lean",
        include_str!("current/CaptureTheorem.lean"),
    ),
    ("EarlyReturn.lean", include_str!("current/EarlyReturn.lean")),
    ("EffectHead.lean", include_str!("current/EffectHead.lean")),
    ("EffectLaws.lean", include_str!("current/EffectLaws.lean")),
    ("EffectSteps.lean", include_str!("current/EffectSteps.lean")),
    (
        "ExactArtifact.lean",
        include_str!("current/ExactArtifact.lean"),
    ),
    ("Fetch00.lean", include_str!("current/Fetch00.lean")),
    ("Fetch01.lean", include_str!("current/Fetch01.lean")),
    ("Fetch02.lean", include_str!("current/Fetch02.lean")),
    ("Fetch03.lean", include_str!("current/Fetch03.lean")),
    ("Fetch04.lean", include_str!("current/Fetch04.lean")),
    ("Fetch05.lean", include_str!("current/Fetch05.lean")),
    ("Fetch06.lean", include_str!("current/Fetch06.lean")),
    ("Fetch07.lean", include_str!("current/Fetch07.lean")),
    ("Fetch08.lean", include_str!("current/Fetch08.lean")),
    ("Fetch09.lean", include_str!("current/Fetch09.lean")),
    ("Fetch10.lean", include_str!("current/Fetch10.lean")),
    ("Fetch11.lean", include_str!("current/Fetch11.lean")),
    ("Fetch12.lean", include_str!("current/Fetch12.lean")),
    ("FetchProof.lean", include_str!("current/FetchProof.lean")),
    ("FetchRun.lean", include_str!("current/FetchRun.lean")),
    ("InitValues.lean", include_str!("current/InitValues.lean")),
    (
        "InitialState.lean",
        include_str!("current/InitialState.lean"),
    ),
    ("ModelState.lean", include_str!("current/ModelState.lean")),
    ("ReturnLaws.lean", include_str!("current/ReturnLaws.lean")),
    ("Step00.lean", include_str!("current/Step00.lean")),
    ("Step01.lean", include_str!("current/Step01.lean")),
    ("Step02.lean", include_str!("current/Step02.lean")),
    ("Step03.lean", include_str!("current/Step03.lean")),
    ("Step04.lean", include_str!("current/Step04.lean")),
    ("Step05.lean", include_str!("current/Step05.lean")),
    ("Step06.lean", include_str!("current/Step06.lean")),
    ("Step07.lean", include_str!("current/Step07.lean")),
    ("Step08.lean", include_str!("current/Step08.lean")),
    ("Step09.lean", include_str!("current/Step09.lean")),
    ("Step10.lean", include_str!("current/Step10.lean")),
    ("Step11.lean", include_str!("current/Step11.lean")),
    ("Step12.lean", include_str!("current/Step12.lean")),
];

#[derive(Debug)]
struct SetupFailure(Outcome, String);

impl std::fmt::Display for SetupFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.1)
    }
}

impl std::error::Error for SetupFailure {}

pub fn error_outcome(error: &anyhow::Error) -> Outcome {
    if let Some(failure) = error.downcast_ref::<SetupFailure>() {
        return failure.0;
    }
    if let Some(failure) = error.downcast_ref::<SourceFailure>() {
        return match failure {
            SourceFailure::Unsupported => Outcome::Unsupported,
            SourceFailure::IncompleteBound => Outcome::Unverified,
            SourceFailure::OutOfClaimScope { .. } => Outcome::Unsupported,
        };
    }
    Outcome::from_error(error)
}

pub fn prepare(session: &mut Session, root: &Path) -> Result<PathBuf> {
    let root = root.canonicalize().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            crate::process::AbsentInput {
                subject: "The Sail proof library".to_owned(),
                path: root.display().to_string(),
            }
            .into()
        } else {
            anyhow::Error::new(error).context(format!(
                "The Sail proof library is unreadable at {}",
                root.display()
            ))
        }
    })?;
    if !root.starts_with("/nix/store") {
        return Err(SetupFailure(
            Outcome::Unavailable,
            "The Sail proof library is not in the Nix store".to_owned(),
        )
        .into());
    }
    for &(relative, text, executable) in SETUP_FILES {
        let relative = format!("tooling/{relative}");
        write(session, &relative, text)?;
        if executable {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(
                    session.root.join(&relative),
                    fs::Permissions::from_mode(0o755),
                )?;
            }
        }
    }
    for &(name, text) in PROOF_SOURCES {
        write(
            session,
            &format!("tooling/src/validation/riscv_proof/current/{name}"),
            text,
        )?;
    }
    write(
        session,
        "tooling/src/validation/riscv_proof/pins.json",
        PINS,
    )?;
    let python = crate::validation::tools::locate(None, "python3")?;
    let mut command = Command::new(python);
    command
        .arg(session.root.join("tooling/nix/setup-riscv-proof.py"))
        .args(["--evaluate", "--offline", "--state"])
        .arg(session.root.join("tooling/state"));
    let process = session.run("riscv-sail-nix-identity", &mut command)?;
    if !process_passed(&process) {
        let outcome = if process.status == crate::process::ProcessStatus::Failure {
            Outcome::Unavailable
        } else {
            nonproof(&process)
        };
        return Err(SetupFailure(
            outcome,
            "The canonical Sail derivation is unavailable".to_owned(),
        )
        .into());
    }
    ensure!(
        process.stdout.trim() == root.to_str().context("The Sail root is not UTF-8")?,
        "The supplied Sail proof library differs from the canonical Nix derivation"
    );
    let nix = crate::validation::tools::locate(None, "nix")?;
    let mut command = Command::new(nix);
    command
        .args(["store", "verify", "--recursive", "--no-trust"])
        .arg(&root);
    let process = session.run("riscv-sail-nix-closure", &mut command)?;
    if !process_passed(&process) {
        let outcome = if process.status == crate::process::ProcessStatus::Failure {
            Outcome::Fail
        } else {
            nonproof(&process)
        };
        return Err(SetupFailure(
            outcome,
            "The Sail Nix store closure did not pass content verification".to_owned(),
        )
        .into());
    }
    ensure!(
        root.join("lib/lean/CaptureTheorem.olean").is_file()
            && root.join("lib/lean/ExactArtifact.olean").is_file(),
        "The pinned current-Sail exact-artifact proof support is absent"
    );
    Ok(root)
}

pub fn check(
    session: &mut Session,
    root: &Path,
    capture: &Capture,
    directory: &str,
) -> Result<Value> {
    let identity = sha256(&serde_json::to_vec(capture)?);
    let work = (|| -> Result<Value> {
        let root = root.canonicalize()?;
        ensure!(
            root.starts_with("/nix/store"),
            "The Sail proof library is not in the Nix store"
        );
        let retained: Value = serde_json::from_slice(&fs::read(root.join("pins.json"))?)?;
        ensure!(
            retained == serde_json::from_str::<Value>(PINS)?,
            "The Sail proof-library pins differ"
        );
        let library = root.join("lib/lean");
        let lean = root.join("bin/lean").canonicalize()?;
        let lean_sysroot = lean
            .parent()
            .and_then(Path::parent)
            .context("The pinned Lean compiler has no toolchain root")?;
        let positive_source = source(capture, false)?;
        let mut replays = Vec::new();
        for index in 0..2 {
            let relative = format!("{directory}/kernel-{index}");
            let project = session.root.join(&relative);
            fs::create_dir_all(&project)?;
            write(session, &format!("{relative}/lean-toolchain"), TOOLCHAIN)?;
            write(
                session,
                &format!("{relative}/Artifact.lean"),
                &positive_source,
            )?;
            let paths = std::env::join_paths([project.as_path(), library.as_path()])?;
            let paths = paths
                .to_str()
                .context("The Lean module path is not UTF-8")?;
            let mut command = Command::new(&lean);
            command
                .current_dir(&project)
                .env("LEAN_PATH", paths)
                .env("LEAN_SYSROOT", lean_sysroot)
                .env_remove("ELAN_TOOLCHAIN")
                .env_remove("LEAN_TOOLCHAIN")
                .args(["-j1", "-s400000", "-o", "Artifact.olean", "Artifact.lean"]);
            let process = session.run("riscv-sail-canonical-theorem", &mut command)?;
            if !process_passed(&process) {
                return Ok(json!({"outcome": nonproof(&process), "kernel_runs": index,
                    "identity": identity, "process": process, "controls": [],
                    "detail": "The generated Sail theorem did not close. No execution result replaces it."}));
            }
            let mut roots = vec!["CompilerLabCurrent.captured_correct".to_owned()];
            roots.extend(
                (0..capture.case.inputs.len())
                    .map(|index| format!("CompilerLabCurrent.evaluator_sample_{index}")),
            );
            let replay = crate::validation::lean_recheck::check(
                session,
                &project,
                paths,
                "Artifact",
                &roots,
                &format!("{relative}/independent-replay"),
            )?;
            if replay["outcome"] != "accepted" {
                return Ok(
                    json!({"outcome": replay_outcome(&replay), "kernel_runs": index,
                    "identity": identity, "replay": replay, "controls": [],
                    "detail": "The official and independent kernels did not both accept the artifact theorem."}),
                );
            }
            replays.push(replay);
        }
        let mut controls = Vec::new();
        for name in [
            "changed_bytes",
            "wrong_result",
            "changed_specification",
            "wrong_evaluator_sample",
        ] {
            let altered = if name == "changed_bytes" {
                let mut bytes = capture.artifact.bytes.clone();
                bytes[2] ^= 1;
                Some(bytes)
            } else {
                None
            };
            let bytes = altered.as_deref().unwrap_or(&capture.artifact.bytes);
            let mut text = source_inner(
                capture,
                bytes,
                capture.max_steps,
                name == "changed_specification",
            )?;
            if name == "wrong_result" {
                text = text.replace("some (capturedSpec x y)", "some (capturedSpec x y + 1#64)");
            }
            if name == "wrong_evaluator_sample" {
                let [a, b] = capture.case.inputs[0];
                let wrong = capture.case.expected()[0].wrapping_add(1);
                writeln!(text, "theorem wrongReference : CompilerLabCurrent.capturedSpec {a}#64 {b}#64 = {wrong}#64 := by decide").unwrap();
            }
            let relative = format!("{directory}/control-{name}");
            let project = session.root.join(&relative);
            fs::create_dir_all(&project)?;
            write(session, &format!("{relative}/Artifact.lean"), &text)?;
            let mut command = Command::new(&lean);
            command
                .current_dir(&project)
                .env("LEAN_PATH", &library)
                .env("LEAN_SYSROOT", lean_sysroot)
                .env_remove("ELAN_TOOLCHAIN")
                .env_remove("LEAN_TOOLCHAIN")
                .args(["-j1", "-s400000", "-o", "Artifact.olean", "Artifact.lean"]);
            let process = session.run("riscv-sail-invalid-theorem", &mut command)?;
            // An open obligation blocks admission. It is not a kernel refutation.
            let rejected = obligation_failed(&process);
            controls.push(
                json!({"name": name, "rejected": rejected, "process": process,
                "layer": "theorem_elaboration", "outcome": nonproof(&process),
                "kernel_refutation": false}),
            );
        }
        controls.extend(shape_controls(session, capture, directory)?);
        let relative = format!("{directory}/control-unexpected-axiom");
        let project = session.root.join(&relative);
        fs::create_dir_all(&project)?;
        write(session, &format!("{relative}/lean-toolchain"), TOOLCHAIN)?;
        write(
            session,
            &format!("{relative}/Unexpected.lean"),
            "axiom compilerLabUnexpected : False\ntheorem forbidden : False := compilerLabUnexpected\n",
        )?;
        let mut command = Command::new(&lean);
        command
            .current_dir(&project)
            .env("LEAN_PATH", &library)
            .env("LEAN_SYSROOT", lean_sysroot)
            .env_remove("ELAN_TOOLCHAIN")
            .env_remove("LEAN_TOOLCHAIN")
            .args([
                "-j1",
                "-s400000",
                "-o",
                "Unexpected.olean",
                "Unexpected.lean",
            ]);
        let process = session.run("riscv-sail-axiom-control", &mut command)?;
        let axiom_replay = if process_passed(&process) {
            let paths = std::env::join_paths([project.as_path(), library.as_path()])?;
            crate::validation::lean_recheck::check(
                session,
                &project,
                paths
                    .to_str()
                    .context("The axiom-control path is not UTF-8")?,
                "Unexpected",
                &["forbidden".to_owned()],
                &format!("{relative}/replay"),
            )?
        } else {
            json!({"outcome": nonproof(&process), "process": process})
        };
        let rejected = axiom_replay["detail"].as_str().is_some_and(|detail| {
            detail.starts_with("The exported closure uses an unapproved axiom:")
                && detail.contains("compilerLabUnexpected")
        });
        controls.push(json!({"name": "unexpected_axiom", "rejected": rejected,
                "outcome": axiom_replay["outcome"], "layer": "axiom_audit",
                "kernel_refutation": false, "replay": axiom_replay}));
        let bundle = admission::retain(session, &root, capture, directory)?;
        controls.extend(admission::controls(
            session,
            &bundle,
            capture,
            &positive_source,
            directory,
        )?);
        let admitted = admission::admit(&bundle, capture, &positive_source, &controls);
        let outcome = replay_outcome(&admitted);
        let passed = outcome == Outcome::Pass;
        Ok(json!({"outcome": outcome,
            "kernel_runs": 2, "identity": identity, "replays": replays, "controls": controls,
            "admission": admitted,
            "model": "current-sail-riscv-archsem-v2", "toolchain": TOOLCHAIN,
            "proof_bundle": root.join("source"),
            "model_identity": serde_json::from_slice::<Value>(&fs::read(root.join("model-identities.json"))?)?,
            "execution": {"instruction_count": capture.artifact.bytes.len() / 4,
                "max_steps": capture.max_steps, "branch_policy": "actual_sail_try_step",
                "data_memory": false},
            "detail": if passed { "Two fresh official and independent kernel runs accepted the exact Sail artifact theorem. Every required control rejected." }
                else { "The theorem passed replay, but the artifact manifest or a required control blocked admission." }}))
    })();
    let value = match work {
        Ok(value) => value,
        Err(error) => {
            let outcome = error_outcome(&error);
            json!({"outcome": outcome, "kernel_runs": 0,
                "identity": identity, "controls": [], "detail": format!("{error:#}")})
        }
    };
    session.write(&format!("{directory}/proof.json"), &value)?;
    Ok(value)
}

fn obligation_failed(process: &crate::process::ProcessOutput) -> bool {
    process.status == crate::process::ProcessStatus::Failure
        && process.exit_code.is_some_and(|code| code != 0)
        && [
            "unsolved goals",
            "Application type mismatch",
            "Type mismatch",
            "Tactic `rfl` failed",
            "proved that the proposition",
        ]
        .iter()
        .any(|message| process.stdout.contains(message))
}

fn replay_outcome(replay: &Value) -> Outcome {
    match replay["outcome"].as_str() {
        Some("accepted") => Outcome::Pass,
        Some("timeout") => Outcome::Timeout,
        Some("storage-limit" | "storage_limit") => Outcome::StorageLimit,
        Some("unavailable") => Outcome::Unavailable,
        Some("unsupported") => Outcome::Unsupported,
        _ => Outcome::Unverified,
    }
}

fn controls_outcome(controls: &[Value]) -> Outcome {
    if controls.iter().all(|control| control["rejected"] == true) {
        return Outcome::Pass;
    }
    [
        Outcome::Timeout,
        Outcome::StorageLimit,
        Outcome::Unavailable,
        Outcome::Unsupported,
    ]
    .into_iter()
    .find(|outcome| {
        controls
            .iter()
            .any(|control| control["rejected"] != true && replay_outcome(control) == *outcome)
    })
    .unwrap_or(Outcome::Unverified)
}

fn shape_controls(session: &Session, capture: &Capture, directory: &str) -> Result<Vec<Value>> {
    let mut controls = Vec::new();
    for name in [
        "missing_return",
        "incomplete_bound",
        "unsupported_instruction",
    ] {
        let mut altered: Capture = serde_json::from_value(serde_json::to_value(capture)?)?;
        match name {
            "missing_return" => {
                let last = altered.artifact.bytes.len() - 4;
                altered.artifact.bytes[last..].fill(0);
            }
            "unsupported_instruction" => {
                // A compressed instruction is outside the current four-byte proof scope.
                altered.artifact.bytes[0..4].copy_from_slice(&[0x01, 0x00, 0x13, 0x00]);
            }
            _ => altered.max_steps = 0,
        }
        altered.code_and_constants_sha256 = sha256(&altered.artifact.bytes);
        let relative = format!("{directory}/control-{name}/capture.json");
        session.write(&relative, &altered)?;
        let altered: Capture = serde_json::from_slice(&fs::read(session.root.join(&relative))?)?;
        let result = source(&altered, false);
        let (outcome, rejected, detail) = match result {
            Err(error) => {
                let expected = matches!(
                    (name, error.downcast_ref::<SourceFailure>()),
                    ("incomplete_bound", Some(SourceFailure::IncompleteBound))
                        | (
                            "missing_return" | "unsupported_instruction",
                            Some(SourceFailure::Unsupported)
                        )
                );
                (error_outcome(&error), expected, format!("{error:#}"))
            }
            Ok(_) => (
                Outcome::Unverified,
                false,
                "The altered artifact formed a claim".to_owned(),
            ),
        };
        controls.push(
            json!({"name": name, "rejected": rejected, "outcome": outcome,
            "layer": "claim_admission", "capture": relative, "detail": detail,
            "kernel_refutation": false}),
        );
    }
    Ok(controls)
}

fn nonproof(process: &crate::process::ProcessOutput) -> Outcome {
    match process.status {
        crate::process::ProcessStatus::Timeout => Outcome::Timeout,
        crate::process::ProcessStatus::StorageLimit => Outcome::StorageLimit,
        _ => Outcome::Unverified,
    }
}

fn write(session: &Session, relative: &str, text: &str) -> Result<()> {
    let path = session.root.join(relative);
    fs::create_dir_all(path.parent().context("The source path has no parent")?)?;
    let mut file = session.budget.create_stdout(&path)?;
    file.write_all(text.as_bytes())?;
    file.flush()?;
    session.check_storage()
}

#[derive(Debug)]
enum SourceFailure {
    Unsupported,
    IncompleteBound,
    OutOfClaimScope { bytes: usize },
}

impl std::fmt::Display for SourceFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Unsupported => "The current scalar proof needs four-byte instructions, no buffers or attached contract, and a final RISC-V return",
            Self::IncompleteBound => "The machine execution bound is incomplete",
            Self::OutOfClaimScope { bytes } => {
                return write!(
                    formatter,
                    "The retained Sail theorem covers one {CLAIM_ARTIFACT_BYTES}-byte scalar artifact. This capture has {bytes} bytes"
                );
            }
        })
    }
}

impl std::error::Error for SourceFailure {}

fn source(capture: &Capture, changed_spec: bool) -> Result<String> {
    source_inner(
        capture,
        &capture.artifact.bytes,
        capture.max_steps,
        changed_spec,
    )
}

fn source_inner(
    capture: &Capture,
    bytes: &[u8],
    max_steps: u64,
    changed_spec: bool,
) -> Result<String> {
    if capture.case.buffers.is_some()
        || capture.case.contract.is_some()
        || capture.case.steps.iter().any(|step| {
            matches!(
                step,
                crate::evaluator::Step::Load { .. } | crate::evaluator::Step::Store { .. }
            )
        })
    {
        return Err(SourceFailure::Unsupported.into());
    }
    if bytes.len() < 8
        || !bytes.len().is_multiple_of(4)
        || bytes.as_chunks::<4>().0.iter().any(|instruction| {
            instruction[0] & 0b11 != 0b11 || instruction[0] & 0b1_1111 == 0b1_1111
        })
        || bytes[bytes.len() - 4..] != [0x67, 0x80, 0, 0]
    {
        return Err(SourceFailure::Unsupported.into());
    }
    if bytes.len() != CLAIM_ARTIFACT_BYTES {
        return Err(SourceFailure::OutOfClaimScope { bytes: bytes.len() }.into());
    }
    if bytes.len() / 4 > max_steps as usize {
        return Err(SourceFailure::IncompleteBound.into());
    }
    let base = capture.artifact.code_address;
    let mut text = String::with_capacity(CLAIM_TEMPLATE.len() + bytes.len() * 48);
    text.push_str("import ExactArtifact\nnamespace CompilerLabCurrent\nopen LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem\nset_option maxRecDepth 1000000\nset_option maxHeartbeats 128000000\n");
    writeln!(text, "def capturedLength : Nat := {}", bytes.len()).unwrap();
    writeln!(
        text,
        "def capturedInstructionCount : Nat := {}",
        bytes.len() / 4
    )
    .unwrap();
    writeln!(text, "def capturedExecutionBound : Nat := {max_steps}").unwrap();
    text.push_str("def capturedLoaded (m : Std.ExtHashMap Nat (BitVec 8)) : Prop :=\n");
    for (index, byte) in bytes.iter().enumerate() {
        if index != 0 {
            text.push_str(" ∧\n");
        }
        write!(text, "  m[{}]? = some {byte}#8", base + index).unwrap();
    }
    text.push('\n');
    specification::append(&mut text, &capture.case, changed_spec);
    let (_, claim) = CLAIM_TEMPLATE
        .split_once("theorem captured_length")
        .context("The retained current-Sail claim template is absent")?;
    text.push_str("theorem captured_length");
    text.push_str(claim);
    if !changed_spec {
        text.push_str("\nnamespace CompilerLabCurrent\n");
        for (index, ([a, b], expected)) in capture
            .case
            .inputs
            .iter()
            .zip(capture.case.expected())
            .enumerate()
        {
            writeln!(text, "theorem evaluator_sample_{index} : capturedSpec {a}#64 {b}#64 = {expected}#64 := by decide").unwrap();
        }
        text.push_str("end CompilerLabCurrent\n");
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_bound_and_absent_return_cannot_form_claims() {
        let case = serde_json::from_str(include_str!("../assembly_proof/scalar.json")).unwrap();
        let mut capture = super::super::capture(&case, "speed", 0x8000_0000, 4096).unwrap();
        capture.max_steps = 0;
        assert!(matches!(
            source(&capture, false)
                .unwrap_err()
                .downcast_ref::<SourceFailure>(),
            Some(SourceFailure::IncompleteBound)
        ));
        capture.max_steps = 4096;
        let last = capture.artifact.bytes.len() - 4;
        capture.artifact.bytes[last..].fill(0);
        assert!(matches!(
            source(&capture, false)
                .unwrap_err()
                .downcast_ref::<SourceFailure>(),
            Some(SourceFailure::Unsupported)
        ));
    }

    #[test]
    fn captures_outside_the_retained_scalar_claim_are_out_of_scope() {
        let scalar = serde_json::from_str(include_str!("../assembly_proof/scalar.json")).unwrap();
        let capture = super::super::capture(&scalar, "speed", 0x8000_0000, 4096).unwrap();
        assert!(source(&capture, false).is_ok());
        let branch = serde_json::from_str(include_str!("../assembly_proof/branch.json")).unwrap();
        let wider = super::super::capture(&branch, "speed", 0x8000_0000, 4096).unwrap();
        assert_ne!(wider.artifact.bytes.len(), CLAIM_ARTIFACT_BYTES);
        let error = source(&wider, false).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<SourceFailure>(),
            Some(SourceFailure::OutOfClaimScope { .. })
        ));
        assert_eq!(error_outcome(&error), Outcome::Unsupported);
        assert!(format!("{error:#}").contains("covers one 52-byte scalar artifact"));
    }

    #[test]
    fn altered_artifact_controls_block_the_actual_claim_path() {
        let case = serde_json::from_str(include_str!("../assembly_proof/scalar.json")).unwrap();
        let capture = super::super::capture(&case, "speed", 0x8000_0000, 4096).unwrap();
        let work = tempfile::tempdir().unwrap();
        let session = crate::validation::CommonOptions {
            out: work.path().join("controls"),
            toolchain: "lean".to_owned(),
            timeout_ms: 1000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let controls = shape_controls(&session, &capture, "scalar").unwrap();
        assert_eq!(controls.len(), 3);
        for control in &controls {
            assert_eq!(control["rejected"], true, "{control}");
            assert_eq!(control["kernel_refutation"], false);
            let retained: Capture = serde_json::from_slice(
                &fs::read(session.root.join(control["capture"].as_str().unwrap())).unwrap(),
            )
            .unwrap();
            assert!(source(&retained, false).is_err());
            assert_eq!(
                retained.code_and_constants_sha256,
                sha256(&retained.artifact.bytes)
            );
        }
        assert_eq!(controls[0]["outcome"], "unsupported");
        assert_eq!(controls[1]["outcome"], "unverified");
        assert_eq!(controls[2]["outcome"], "unsupported");
    }

    #[test]
    fn control_timeouts_and_nonproof_outcomes_cannot_pass() {
        for (name, expected) in [
            ("accepted", Outcome::Unverified),
            ("unverified", Outcome::Unverified),
            ("unsupported", Outcome::Unsupported),
            ("timeout", Outcome::Timeout),
            ("storage-limit", Outcome::StorageLimit),
            ("unavailable", Outcome::Unavailable),
        ] {
            assert_eq!(
                controls_outcome(&[json!({"rejected":false, "outcome":name})]),
                expected
            );
        }
        assert_eq!(
            controls_outcome(&[json!({"rejected":true, "outcome":"unverified"})]),
            Outcome::Pass
        );
    }

    #[test]
    fn an_open_obligation_is_not_a_kernel_refutation() {
        let process = crate::process::ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: crate::process::ProcessStatus::Failure,
            exit_code: Some(1),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: "error: unsolved goals".to_owned(),
            stderr: String::new(),
            elapsed_ms: 1,
        };
        assert!(obligation_failed(&process));
        assert_eq!(nonproof(&process), Outcome::Unverified);
        let timeout = crate::process::ProcessOutput {
            status: crate::process::ProcessStatus::Timeout,
            ..process
        };
        assert!(!obligation_failed(&timeout));
        assert_eq!(nonproof(&timeout), Outcome::Timeout);
    }
}
