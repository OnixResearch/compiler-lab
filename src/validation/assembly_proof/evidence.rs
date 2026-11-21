use super::{
    Bundle, Control, HOL, KernelControl, MODEL, SEMANTICS, identity, read_json, read_limited,
    render, semantics_hash, specification, validate, write_bytes,
};
use crate::validation::Session;
use anyhow::{Result, ensure};
use std::fs;
use std::path::Path;

pub(super) fn read(root: &Path) -> Result<Bundle> {
    for name in [
        "bundle.json",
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
        ensure!(
            fs::symlink_metadata(root.join(name))?.file_type().is_file(),
            "Retained evidence is not a regular file: {name}"
        );
    }
    let bundle: Bundle = read_json(&root.join("bundle.json"), 4 * 1024 * 1024)?;
    validate(&bundle)?;
    ensure!(
        read_limited(&root.join("artifact.bin"), 1024 * 1024)? == bundle.artifact.bytes,
        "The retained artifact differs from its bundle bytes"
    );
    ensure!(
        read_limited(&root.join("case-specification.txt"), 8 * 1024 * 1024)?
            == specification::expression(&bundle.case).as_bytes(),
        "The retained case specification differs"
    );
    ensure!(
        read_limited(&root.join("certificate.ml"), 8 * 1024 * 1024)?
            == render(&bundle, KernelControl::None)?.as_bytes(),
        "The certificate differs from its bytes, specification, claim, or bound"
    );
    for (name, expected) in [
        ("lab_eval.ml", SEMANTICS.to_owned()),
        ("case-term.txt", specification::case_term(&bundle.case)),
        (
            "recursive-specification.txt",
            specification::recursive_expression(&bundle.case),
        ),
        (
            "unrolled-definitions.ml",
            specification::loop_definitions(&bundle.case),
        ),
    ] {
        ensure!(
            read_limited(&root.join(name), 8 * 1024 * 1024)? == expected.as_bytes(),
            "The retained {name} differs"
        );
    }
    for (name, expected) in [
        ("contract.json", serde_json::to_value(&bundle.contract)?),
        ("supplement.json", serde_json::to_value(&bundle.supplement)?),
        ("proof-identity.json", identity_record(&bundle)?),
    ] {
        let retained: serde_json::Value = read_json(&root.join(name), 4 * 1024 * 1024)?;
        ensure!(retained == expected, "The retained {name} differs");
    }
    Ok(bundle)
}

pub(super) fn identity_record(bundle: &Bundle) -> Result<serde_json::Value> {
    Ok(serde_json::json!({
        "schema": 2,
        "identity": identity(bundle)?,
        "claim": bundle.claim,
        "hol": HOL,
        "model": MODEL,
        "checker_identity": bundle.checker_identity,
        "semantics_sha256": semantics_hash(),
        "case": bundle.case,
        "artifact": bundle.artifact,
        "max_steps": bundle.max_steps,
        "contract": bundle.contract,
        "supplement": bundle.supplement,
        "boundary": "Fixed semantics, exact bytes, unchanged kernel axioms, exact claim, two fresh runs, and every rejection control."
    }))
}

pub(super) fn write(session: &Session, directory: &str, bundle: &Bundle) -> Result<()> {
    write_with_certificate(
        session,
        directory,
        bundle,
        &render(bundle, KernelControl::None)?,
    )
}

pub(super) fn write_with_certificate(
    session: &Session,
    directory: &str,
    bundle: &Bundle,
    certificate: &str,
) -> Result<()> {
    session.write(&format!("{directory}/bundle.json"), bundle)?;
    session.write(
        &format!("{directory}/proof-identity.json"),
        &identity_record(bundle)?,
    )?;
    session.write(&format!("{directory}/contract.json"), &bundle.contract)?;
    session.write(&format!("{directory}/supplement.json"), &bundle.supplement)?;
    for (name, text) in [
        ("lab_eval.ml", SEMANTICS.to_owned()),
        ("case-term.txt", specification::case_term(&bundle.case)),
        (
            "recursive-specification.txt",
            specification::recursive_expression(&bundle.case),
        ),
        (
            "unrolled-definitions.ml",
            specification::loop_definitions(&bundle.case),
        ),
    ] {
        write_bytes(session, &format!("{directory}/{name}"), text.as_bytes())?;
    }
    write_bytes(
        session,
        &format!("{directory}/certificate.ml"),
        certificate.as_bytes(),
    )?;
    write_bytes(
        session,
        &format!("{directory}/artifact.bin"),
        &bundle.artifact.bytes,
    )?;
    write_bytes(
        session,
        &format!("{directory}/case-specification.txt"),
        specification::expression(&bundle.case).as_bytes(),
    )
}

#[derive(Clone, Copy)]
enum Mutation {
    StaleBytes,
    StaleSpec,
    Claim,
    Statement,
    ArtifactFile,
    SpecFile,
    MissingArtifact,
    MissingSpec,
    RetainedFile(&'static str),
    MissingSemantics,
    CheckerIdentity,
}

pub(super) fn controls(
    session: &Session,
    directory: &str,
    bundle: &Bundle,
) -> Result<Vec<Control>> {
    let mut controls = Vec::new();
    for (name, mutation) in [
        ("stale-bytes", Mutation::StaleBytes),
        ("stale-specification", Mutation::StaleSpec),
        ("changed-claim", Mutation::Claim),
        ("changed-statement", Mutation::Statement),
        ("changed-retained-artifact", Mutation::ArtifactFile),
        ("changed-retained-specification", Mutation::SpecFile),
        ("missing-retained-artifact", Mutation::MissingArtifact),
        ("missing-retained-specification", Mutation::MissingSpec),
        ("changed-lab-eval", Mutation::RetainedFile("lab_eval.ml")),
        ("missing-lab-eval", Mutation::MissingSemantics),
        ("changed-case-term", Mutation::RetainedFile("case-term.txt")),
        (
            "changed-unrolled-definitions",
            Mutation::RetainedFile("unrolled-definitions.ml"),
        ),
        (
            "changed-recursive-specification",
            Mutation::RetainedFile("recursive-specification.txt"),
        ),
        ("changed-contract", Mutation::RetainedFile("contract.json")),
        (
            "changed-supplement",
            Mutation::RetainedFile("supplement.json"),
        ),
        (
            "changed-replay-identity",
            Mutation::RetainedFile("proof-identity.json"),
        ),
        ("changed-checker-identity", Mutation::CheckerIdentity),
    ] {
        let target = format!("{directory}/controls/{name}");
        write(session, &target, bundle)?;
        alter(session, &target, bundle, mutation)?;
        let result = read(&session.root.join(&target));
        let control = Control {
            name: name.into(),
            rejected: result.is_err(),
            detail: match result {
                Ok(_) => "The offline evidence validator accepted altered evidence.".into(),
                Err(error) => format!(
                    "The offline evidence validator rejected the submitted evidence: {error:#}"
                ),
            },
        };
        session.write(&format!("{target}/rejection.json"), &control)?;
        controls.push(control);
    }
    Ok(controls)
}

fn alter(session: &Session, directory: &str, bundle: &Bundle, mutation: Mutation) -> Result<()> {
    let mut changed: Bundle = serde_json::from_slice(&serde_json::to_vec(bundle)?)?;
    match mutation {
        Mutation::StaleBytes => {
            changed.artifact.bytes[0] ^= 1;
            session.write(&format!("{directory}/bundle.json"), &changed)?;
            write_bytes(
                session,
                &format!("{directory}/artifact.bin"),
                &changed.artifact.bytes,
            )?;
        }
        Mutation::StaleSpec => {
            if changed.case.steps.is_empty() {
                changed
                    .case
                    .steps
                    .push(crate::evaluator::Step::scalar(crate::integer::Op::Add, 1));
            } else {
                match &mut changed.case.steps[0] {
                    crate::evaluator::Step::Scalar { immediate, .. }
                    | crate::evaluator::Step::Branch { immediate, .. }
                    | crate::evaluator::Step::Loop { immediate, .. }
                    | crate::evaluator::Step::Narrow { immediate, .. } => {
                        *immediate = immediate.wrapping_add(1)
                    }
                    crate::evaluator::Step::Switch { default, .. } => {
                        default.1 = default.1.wrapping_add(1);
                    }
                    crate::evaluator::Step::Load { .. }
                    | crate::evaluator::Step::Store { .. }
                    | crate::evaluator::Step::Save { .. } => {
                        changed
                            .case
                            .steps
                            .push(crate::evaluator::Step::scalar(crate::integer::Op::Add, 1));
                    }
                }
            }
            session.write(&format!("{directory}/bundle.json"), &changed)?;
            write_bytes(
                session,
                &format!("{directory}/case-specification.txt"),
                specification::expression(&changed.case).as_bytes(),
            )?;
        }
        Mutation::Claim => {
            changed.claim.push_str("-changed");
            session.write(&format!("{directory}/bundle.json"), &changed)?;
        }
        Mutation::Statement => {
            let original = render(bundle, KernelControl::None)?;
            let changed =
                original.replace("C_RETURN s = lab_eval lab_case x y", "C_RETURN s = word 0");
            ensure!(
                changed != original,
                "The statement control did not change the certificate"
            );
            write_bytes(
                session,
                &format!("{directory}/certificate.ml"),
                changed.as_bytes(),
            )?;
        }
        Mutation::ArtifactFile => {
            changed.artifact.bytes[0] ^= 1;
            write_bytes(
                session,
                &format!("{directory}/artifact.bin"),
                &changed.artifact.bytes,
            )?;
        }
        Mutation::SpecFile => {
            let changed = format!("({}) + 1", specification::expression(&bundle.case));
            write_bytes(
                session,
                &format!("{directory}/case-specification.txt"),
                changed.as_bytes(),
            )?;
        }
        Mutation::MissingArtifact => {
            fs::remove_file(session.root.join(directory).join("artifact.bin"))?
        }
        Mutation::MissingSpec => {
            fs::remove_file(session.root.join(directory).join("case-specification.txt"))?
        }
        Mutation::RetainedFile(name) => {
            write_bytes(session, &format!("{directory}/{name}"), b"changed")?;
        }
        Mutation::MissingSemantics => {
            fs::remove_file(session.root.join(directory).join("lab_eval.ml"))?;
        }
        Mutation::CheckerIdentity => {
            changed.checker_identity["kernel_binary_blake3"] = serde_json::json!("changed");
            session.write(&format!("{directory}/bundle.json"), &changed)?;
        }
    }
    Ok(())
}
