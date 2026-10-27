use super::{
    Bundle, Control, read_json, read_limited, render, specification, validate, write_bytes,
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
            == render(&bundle, false)?.as_bytes(),
        "The certificate differs from its bytes, specification, claim, or bound"
    );
    Ok(bundle)
}

pub(super) fn write(session: &Session, directory: &str, bundle: &Bundle) -> Result<()> {
    write_with_certificate(session, directory, bundle, &render(bundle, false)?)
}

pub(super) fn write_with_certificate(
    session: &Session,
    directory: &str,
    bundle: &Bundle,
    certificate: &str,
) -> Result<()> {
    session.write(&format!("{directory}/bundle.json"), bundle)?;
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
                changed.case.steps.push(crate::evaluator::Step::Scalar {
                    op: crate::integer::Op::Add,
                    immediate: 1,
                });
            } else {
                match &mut changed.case.steps[0] {
                    crate::evaluator::Step::Scalar { immediate, .. }
                    | crate::evaluator::Step::Branch { immediate, .. }
                    | crate::evaluator::Step::Loop { immediate, .. } => {
                        *immediate = immediate.wrapping_add(1)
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
            let original = render(bundle, false)?;
            let changed = original.replace("C_RETURN s = lab_spec x y", "C_RETURN s = word 0");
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
    }
    Ok(())
}
