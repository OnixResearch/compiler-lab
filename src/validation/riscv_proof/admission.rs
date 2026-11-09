use super::{Capture, PINS, TOOLCHAIN, sha256};
use crate::validation::Session;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

fn tool_records(evidence: &Value) -> Result<impl Iterator<Item = &Value>> {
    let identities = evidence["identities"]
        .as_object()
        .context("The checker identities are absent")?;
    for name in [
        "lean",
        "official",
        "exporter",
        "independent",
        "producer_replay",
        "replay_lean",
    ] {
        ensure!(
            identities.get(name).is_some_and(Value::is_object),
            "A checker identity is absent: {name}"
        );
    }
    for name in ["producer_runtime", "replay_runtime"] {
        ensure!(
            identities
                .get(name)
                .and_then(Value::as_array)
                .is_some_and(|files| !files.is_empty()),
            "The runtime identities are absent: {name}"
        );
    }
    Ok(identities.values().flat_map(|identity| {
        identity
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(identity))
    }))
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Replay {
    project: PathBuf,
    evidence: PathBuf,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    schema: u32,
    claim: String,
    capture_identity: String,
    capture: PathBuf,
    model_pins: PathBuf,
    model_identity: PathBuf,
    replays: Vec<Replay>,
    files: BTreeMap<PathBuf, String>,
}

fn file_hash(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path)
        .with_context(|| format!("The RISC-V evidence is absent at {}", path.display()))?;
    serde_json::from_slice(&bytes)
        .with_context(|| format!("Decode the RISC-V evidence {}", path.display()))
}

pub(super) fn retain(
    session: &Session,
    root: &Path,
    capture: &Capture,
    directory: &str,
) -> Result<PathBuf> {
    let relative = format!("{directory}/admission/capture.json");
    session.write(&relative, capture)?;
    let mut bundle = Bundle {
        schema: 1,
        claim: capture.claim.clone(),
        capture_identity: sha256(&serde_json::to_vec(capture)?),
        capture: session.root.join(relative).canonicalize()?,
        model_pins: root.join("pins.json"),
        model_identity: root.join("model-identities.json"),
        replays: Vec::new(),
        files: BTreeMap::new(),
    };
    let mut files = vec![
        bundle.capture.clone(),
        bundle.model_pins.clone(),
        bundle.model_identity.clone(),
    ];
    for index in 0..2 {
        let project = session
            .root
            .join(format!("{directory}/kernel-{index}"))
            .canonicalize()?;
        let evidence = project.join("independent-replay/recheck.json");
        let replay: Value = read_json(&evidence)?;
        ensure!(
            replay["outcome"] == "accepted",
            "The replay is not accepted"
        );
        files.extend([
            project.join("Artifact.lean"),
            project.join("lean-toolchain"),
            evidence.clone(),
        ]);
        for path in replay["module_artifacts"]
            .as_object()
            .context("The module identities are absent")?
            .keys()
        {
            files.push(PathBuf::from(path));
        }
        files.push(PathBuf::from(
            replay["export"]["path"]
                .as_str()
                .context("The export path is absent")?,
        ));
        for tool in tool_records(&replay)? {
            files.push(PathBuf::from(
                tool["path"].as_str().context("A checker path is absent")?,
            ));
        }
        bundle.replays.push(Replay { project, evidence });
    }
    for path in files {
        if !bundle.files.contains_key(&path) {
            bundle.files.insert(path.clone(), file_hash(&path)?);
        }
    }
    let relative = format!("{directory}/admission/bundle.json");
    session.write(&relative, &bundle)?;
    Ok(session.root.join(relative))
}

struct Block {
    outcome: &'static str,
    reason: &'static str,
    detail: String,
}

fn block(reason: &'static str, detail: impl ToString) -> Block {
    Block {
        outcome: "unverified",
        reason,
        detail: detail.to_string(),
    }
}

fn check_file(bundle: &Bundle, path: &Path) -> std::result::Result<(), Block> {
    let expected = bundle.files.get(path).ok_or_else(|| {
        block(
            "stale_evidence",
            format!("No identity binds {}", path.display()),
        )
    })?;
    let actual = file_hash(path).map_err(|error| {
        let missing = error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        block(
            if missing {
                "missing_file"
            } else {
                "unreadable_file"
            },
            format!("{}: {error:#}", path.display()),
        )
    })?;
    if actual != *expected {
        return Err(block(
            "altered_file",
            format!("The file identity differs: {}", path.display()),
        ));
    }
    Ok(())
}

fn bound_hash(bundle: &Bundle, path: &Path, expected: &str) -> std::result::Result<(), Block> {
    if bundle.files.get(path).map(String::as_str) != Some(expected) {
        return Err(block(
            "stale_evidence",
            format!("The evidence identity differs: {}", path.display()),
        ));
    }
    Ok(())
}

fn check_bundle(
    bundle: &Bundle,
    capture: &Capture,
    source: &str,
) -> std::result::Result<(), Block> {
    if bundle.schema != 1
        || bundle.claim != super::super::CLAIM
        || capture.claim != super::super::CLAIM
    {
        return Err(block("changed_claim", "The exact-artifact claim differs"));
    }
    let identity =
        sha256(&serde_json::to_vec(capture).map_err(|error| block("invalid_capture", error))?);
    if bundle.capture_identity != identity {
        return Err(block(
            "stale_evidence",
            "The replay evidence binds another capture",
        ));
    }
    if bundle.replays.len() != 2 || bundle.replays[0].project == bundle.replays[1].project {
        return Err(block(
            "stale_evidence",
            "Two distinct fresh replay projects are required",
        ));
    }
    // Check the claim sources first. Controls must not scan large exports unnecessarily.
    for replay in &bundle.replays {
        let path = replay.project.join("Artifact.lean");
        check_file(bundle, &path)?;
        bound_hash(bundle, &path, &sha256(source.as_bytes()))?;
        bound_hash(
            bundle,
            &replay.project.join("lean-toolchain"),
            &sha256(TOOLCHAIN.as_bytes()),
        )?;
        if replay.evidence != replay.project.join("independent-replay/recheck.json") {
            return Err(block(
                "stale_evidence",
                "The replay evidence belongs to another project",
            ));
        }
    }
    for path in bundle.files.keys() {
        check_file(bundle, path)?;
    }
    let retained: Capture =
        read_json(&bundle.capture).map_err(|error| block("invalid_capture", error))?;
    let retained_identity =
        sha256(&serde_json::to_vec(&retained).map_err(|error| block("invalid_capture", error))?);
    if retained_identity != identity {
        return Err(block(
            "stale_evidence",
            "The retained capture differs from the admission candidate",
        ));
    }
    for path in [&bundle.capture, &bundle.model_pins, &bundle.model_identity] {
        if !bundle.files.contains_key(path) {
            return Err(block(
                "stale_evidence",
                "A capture or model identity is absent",
            ));
        }
    }
    let pins: Value =
        read_json(&bundle.model_pins).map_err(|error| block("invalid_model_identity", error))?;
    if pins
        != serde_json::from_str::<Value>(PINS)
            .map_err(|error| block("invalid_model_identity", error))?
    {
        return Err(block("stale_evidence", "The generated model pins differ"));
    }
    let mut declarations = vec!["CompilerLabCurrent.captured_correct".to_owned()];
    declarations.extend(
        (0..capture.case.inputs.len())
            .map(|index| format!("CompilerLabCurrent.evaluator_sample_{index}")),
    );
    for replay in &bundle.replays {
        check_file(bundle, &replay.evidence)?;
        let evidence: Value =
            read_json(&replay.evidence).map_err(|error| block("invalid_replay", error))?;
        if evidence["outcome"] != "accepted" || evidence["accepted"] != true {
            let outcome = match evidence["outcome"].as_str() {
                Some("timeout") => "timeout",
                Some("storage-limit") => "storage-limit",
                Some("unavailable") => "unavailable",
                Some("unsupported") => "unsupported",
                _ => "unverified",
            };
            return Err(Block {
                outcome,
                reason: "replay_nonproof",
                detail: "The replay did not accept the exact claim".to_owned(),
            });
        }
        if evidence["controls_passed"] != true || evidence["checker_disagreement"] != false {
            return Err(block(
                "replay_nonproof",
                "The replay controls or checker agreement do not permit admission",
            ));
        }
        if evidence["module"] != "Artifact"
            || evidence["declarations"] != json!(declarations)
            || evidence["toolchain"] != TOOLCHAIN
        {
            return Err(block(
                "stale_evidence",
                "The replay claim or toolchain differs",
            ));
        }
        let artifacts = evidence["module_artifacts"]
            .as_object()
            .ok_or_else(|| block("stale_evidence", "The replay module identities are absent"))?;
        let module = replay.project.join("Artifact.olean");
        if !artifacts.contains_key(
            module
                .to_str()
                .ok_or_else(|| block("invalid_replay", "The module path is not UTF-8"))?,
        ) {
            return Err(block(
                "stale_evidence",
                "The replay binds another compiled module",
            ));
        }
        for (path, digest) in artifacts {
            bound_hash(
                bundle,
                Path::new(path),
                digest
                    .as_str()
                    .ok_or_else(|| block("invalid_replay", "A module digest is invalid"))?,
            )?;
        }
        let export = replay.project.join("independent-replay/accepted.ndjson");
        if evidence["export"]["path"].as_str() != export.to_str() {
            return Err(block(
                "stale_evidence",
                "The replay binds another exported closure",
            ));
        }
        bound_hash(
            bundle,
            &export,
            evidence["export"]["sha256"]
                .as_str()
                .ok_or_else(|| block("invalid_replay", "The export digest is absent"))?,
        )?;
        for tool in tool_records(&evidence).map_err(|error| block("invalid_replay", error))? {
            let path = tool["path"]
                .as_str()
                .ok_or_else(|| block("invalid_replay", "A checker path is absent"))?;
            let digest = tool["sha256"]
                .as_str()
                .ok_or_else(|| block("invalid_replay", "A checker digest is absent"))?;
            if tool["source_revision"].as_str().is_none_or(str::is_empty) {
                return Err(block(
                    "invalid_replay",
                    "A checker source identity is absent",
                ));
            }
            bound_hash(bundle, Path::new(path), digest)?;
        }
    }
    Ok(())
}

fn check_controls(controls: &[Value]) -> std::result::Result<(), Block> {
    for name in [
        "changed_bytes",
        "wrong_result",
        "changed_specification",
        "wrong_evaluator_sample",
        "missing_return",
        "incomplete_bound",
        "unsupported_instruction",
        "unexpected_axiom",
        "changed_claim",
        "stale_evidence",
        "altered_file",
        "missing_file",
    ] {
        if !controls.iter().any(|control| control["name"] == name) {
            return Err(block(
                "missing_control",
                format!("The required control is absent: {name}"),
            ));
        }
    }
    let outcome = super::controls_outcome(controls);
    if outcome != crate::validation::Outcome::Pass {
        let outcome = match outcome {
            crate::validation::Outcome::Timeout => "timeout",
            crate::validation::Outcome::StorageLimit => "storage-limit",
            crate::validation::Outcome::Unavailable => "unavailable",
            crate::validation::Outcome::Unsupported => "unsupported",
            _ => "unverified",
        };
        return Err(Block {
            outcome,
            reason: "control_nonproof",
            detail: "A required control did not block admission for its expected reason".to_owned(),
        });
    }
    Ok(())
}

pub(super) fn admit(path: &Path, capture: &Capture, source: &str, controls: &[Value]) -> Value {
    let result = read_json::<Bundle>(path)
        .map_err(|error| block("invalid_bundle", error))
        .and_then(|bundle| check_bundle(&bundle, capture, source))
        .and_then(|()| check_controls(controls));
    match result {
        Ok(()) => json!({"outcome":"accepted", "accepted":true, "bundle":path}),
        Err(error) => json!({"outcome":error.outcome, "accepted":false, "reason":error.reason,
            "detail":error.detail, "bundle":path, "kernel_refutation":false}),
    }
}

pub(super) fn controls(
    session: &Session,
    path: &Path,
    capture: &Capture,
    source: &str,
    directory: &str,
) -> Result<Vec<Value>> {
    let original: Bundle = read_json(path)?;
    let mut controls = Vec::new();
    for name in [
        "changed_claim",
        "stale_evidence",
        "altered_file",
        "missing_file",
    ] {
        let mut bundle = original.clone();
        let relative = format!("{directory}/control-{name}");
        if name == "changed_claim" {
            bundle.claim.push_str("-changed");
        } else if name == "stale_evidence" {
            let mut altered: Capture = read_json(&original.capture)?;
            altered.max_steps += 1;
            session.write(&format!("{relative}/other-capture.json"), &altered)?;
            bundle.capture_identity = sha256(&serde_json::to_vec(&altered)?);
        } else {
            let old_source = bundle.replays[0].project.join("Artifact.lean");
            let project = session.root.join(&relative);
            fs::create_dir_all(&project)?;
            let project = project.canonicalize()?;
            let new_source = project.join("Artifact.lean");
            let digest = bundle
                .files
                .remove(&old_source)
                .context("The claim source identity is absent")?;
            bundle.files.insert(new_source, digest);
            bundle.replays[0].project = project;
            if name == "altered_file" {
                super::write(
                    session,
                    &format!("{relative}/Artifact.lean"),
                    &format!("{source}\n-- The control changes the retained source.\n"),
                )?;
            }
        }
        let relative = format!("{relative}/bundle.json");
        session.write(&relative, &bundle)?;
        let admission = admit(&session.root.join(&relative), capture, source, &[]);
        controls.push(json!({"name":name, "rejected":admission["accepted"] == false && admission["reason"] == name,
            "layer":"artifact_admission", "kernel_refutation":false, "admission":admission}));
    }
    Ok(controls)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate() -> Capture {
        let case = serde_json::from_str(include_str!("../assembly_proof/scalar.json")).unwrap();
        super::super::super::capture(&case, "speed", 0x8000_0000, 4096).unwrap()
    }

    #[test]
    fn admission_requires_two_replays_and_the_exact_claim_and_capture() {
        let capture = candidate();
        let work = tempfile::tempdir().unwrap();
        let path = work.path().join("bundle.json");
        let mut bundle = Bundle {
            schema: 1,
            claim: capture.claim.clone(),
            capture_identity: sha256(&serde_json::to_vec(&capture).unwrap()),
            capture: work.path().join("capture.json"),
            model_pins: work.path().join("pins.json"),
            model_identity: work.path().join("model-identities.json"),
            replays: vec![],
            files: BTreeMap::new(),
        };
        fs::write(&path, serde_json::to_vec(&bundle).unwrap()).unwrap();
        assert_eq!(admit(&path, &capture, "", &[])["reason"], "stale_evidence");
        bundle.claim.push_str("-changed");
        fs::write(&path, serde_json::to_vec(&bundle).unwrap()).unwrap();
        assert_eq!(admit(&path, &capture, "", &[])["reason"], "changed_claim");
        bundle.claim = capture.claim.clone();
        fs::write(&path, serde_json::to_vec(&bundle).unwrap()).unwrap();
        let mut altered: Capture =
            serde_json::from_slice(&serde_json::to_vec(&capture).unwrap()).unwrap();
        altered.max_steps -= 1;
        assert_eq!(admit(&path, &altered, "", &[])["reason"], "stale_evidence");
        altered.max_steps = capture.max_steps;
        altered.memory.result_register = 11;
        assert_eq!(admit(&path, &altered, "", &[])["reason"], "stale_evidence");
        altered.memory.result_register = capture.memory.result_register;
        altered.artifact.bytes[2] ^= 1;
        assert_eq!(admit(&path, &altered, "", &[])["reason"], "stale_evidence");
    }

    #[test]
    fn admission_rejects_actual_changed_and_absent_source_files() {
        let capture = candidate();
        let work = tempfile::tempdir().unwrap();
        let first = work.path().join("kernel-0");
        let second = work.path().join("kernel-1");
        fs::create_dir(&first).unwrap();
        let source = first.join("Artifact.lean");
        let text = super::super::source(&capture, false).unwrap();
        fs::write(&source, &text).unwrap();
        let bundle = Bundle {
            schema: 1,
            claim: capture.claim.clone(),
            capture_identity: sha256(&serde_json::to_vec(&capture).unwrap()),
            capture: work.path().join("capture.json"),
            model_pins: work.path().join("pins.json"),
            model_identity: work.path().join("model-identities.json"),
            replays: vec![
                Replay {
                    evidence: first.join("independent-replay/recheck.json"),
                    project: first,
                },
                Replay {
                    evidence: second.join("independent-replay/recheck.json"),
                    project: second,
                },
            ],
            files: BTreeMap::from([(source.clone(), file_hash(&source).unwrap())]),
        };
        let path = work.path().join("bundle.json");
        fs::write(&path, serde_json::to_vec(&bundle).unwrap()).unwrap();
        fs::write(&source, format!("{text}\n-- The source differs.\n")).unwrap();
        let altered = admit(&path, &capture, &text, &[]);
        assert_eq!(altered["accepted"], false);
        assert_eq!(altered["reason"], "altered_file");
        fs::remove_file(&source).unwrap();
        let missing = admit(&path, &capture, &text, &[]);
        assert_eq!(missing["accepted"], false);
        assert_eq!(missing["reason"], "missing_file");
        assert_eq!(missing["outcome"], "unverified");
    }
}
