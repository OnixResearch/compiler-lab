use super::{Session, digest, sha256_bytes};
use crate::validation::repair_contract::Originals;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn retain(session: &Session, root: &Path, original: &Path, frozen: &str) -> Result<()> {
    let root = root.canonicalize()?;
    let original = original.canonicalize()?;
    let corpus: Value = serde_json::from_str(frozen)?;
    ensure!(corpus["schema"] == 1, "Unsupported corpus map schema");
    let cases = corpus["cases"]
        .as_array()
        .context("Missing frozen corpus cases")?;
    ensure!(cases.len() == 1, "The bounded corpus needs one named case");
    let case = &cases[0];
    ensure!(
        fs::metadata(&original)?.len() <= 1024 * 1024,
        "The original source exceeds the input limit"
    );
    let original_bytes = fs::read(&original)?;
    ensure!(
        case["original"]["blake3"] == digest(&original_bytes),
        "The frozen original source differs"
    );
    let candidate_path = root.join("candidate.rs");
    ensure!(
        fs::metadata(&candidate_path)?.len() <= 1024 * 1024,
        "The candidate source exceeds the input limit"
    );
    let candidate = fs::read(&candidate_path)?;
    ensure!(
        case["generated"]["candidate_blake3"] == digest(&candidate),
        "The frozen candidate source differs"
    );
    session.write("incompatible/original-input.json", &json!({
        "schema":1, "tasks":{"arg_free":{"source":original,"harness":null,"postcondition_style":"native"}}
    }))?;
    let originals = Originals::load(
        &session.root.join("incompatible/original-input.json"),
        &session.root.join("incompatible/frozen-originals"),
    )?;
    let original = originals
        .tasks
        .get("arg_free")
        .context("Missing frozen contract")?;
    let contract = original.compare(&candidate, false)?;
    session.write("incompatible/contract-comparison.json", &contract)?;
    session.write(
        "incompatible/candidate-source.json",
        &json!({"source":String::from_utf8(candidate)?,"blake3":contract.candidate_source_blake3}),
    )?;
    let reference = include_str!("../../../tests/fixtures/statement-audit/ArgFree.lean");
    ensure!(
        case["reference"]["sha256"] == sha256_bytes(reference.as_bytes()),
        "The frozen reference differs"
    );
    let manifest_path = root.join("generated/candidate.json");
    ensure!(
        fs::metadata(&manifest_path)?.len() <= 1024 * 1024,
        "The generated map exceeds the input limit"
    );
    let manifest_bytes = fs::read(&manifest_path)?;
    ensure!(
        case["generated"]["snapshot_manifest_sha256"] == sha256_bytes(&manifest_bytes),
        "The frozen generated map identity differs"
    );
    let manifest: Value = serde_json::from_slice(&manifest_bytes)?;
    ensure!(
        manifest["version"] == 2,
        "Unsupported generated obligation schema"
    );
    let obligations = manifest["obligations"]
        .as_array()
        .context("Missing generated obligations")?;
    validate_map(case, obligations)?;
    session.write("incompatible/generated-manifest.json", &manifest)?;
    let mut sources = BTreeMap::new();
    for obligation in obligations {
        let path = PathBuf::from(
            obligation["lean_file"]
                .as_str()
                .context("Missing generated module")?,
        )
        .canonicalize()?;
        ensure!(
            path.starts_with(root.join("generated")),
            "A generated source escaped its case"
        );
        if sources.contains_key(&path) {
            continue;
        }
        ensure!(
            fs::metadata(&path)?.len() <= 1024 * 1024,
            "The generated module exceeds the input limit"
        );
        let bytes = fs::read(&path)?;
        ensure!(
            case["generated"]["snapshot_module_sha256"] == sha256_bytes(&bytes),
            "The frozen generated module identity differs"
        );
        sources.insert(
            path,
            json!({"blake3":digest(&bytes),"source":String::from_utf8(bytes)?}),
        );
    }
    session.write("incompatible/generated-sources.json", &sources)?;
    session.check_storage()?;
    original.check_frozen()?;
    Ok(())
}

fn validate_map(case: &Value, obligations: &[Value]) -> Result<()> {
    let map = case["generated"]["obligation_map"]
        .as_array()
        .context("Missing frozen obligation map")?;
    ensure!(
        !map.is_empty() && map.len() == obligations.len(),
        "Missing or extra obligation mapping"
    );
    let mut expected = BTreeMap::new();
    let mut references = BTreeSet::new();
    for entry in map {
        let name = entry["name"]
            .as_str()
            .context("Missing mapped declaration")?;
        let reference = entry["reference"]
            .as_str()
            .context("Missing mapped reference")?;
        ensure!(
            references.insert(reference),
            "Duplicate reviewed reference mapping"
        );
        ensure!(
            expected.insert(name, &entry["statement_hash"]).is_none(),
            "Duplicate mapped obligation"
        );
    }
    let mut actual = BTreeSet::new();
    for obligation in obligations {
        let name = obligation["name"]
            .as_str()
            .context("Missing generated declaration")?;
        ensure!(actual.insert(name), "Duplicate generated obligation");
        let expected_hash = expected
            .get(name)
            .context("Unaccounted generated obligation")?;
        ensure!(
            **expected_hash == obligation["statement_hash"],
            "Stale mapped statement identity"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_reject_missing_duplicate_extra_and_stale_obligations() {
        let corpus: Value = serde_json::from_str(super::super::CORPUS).unwrap();
        let case = &corpus["cases"][0];
        let records = case["generated"]["obligation_map"].as_array().unwrap();
        assert!(validate_map(case, records).is_ok());
        let mut missing = records.clone();
        missing.pop();
        assert!(validate_map(case, &missing).is_err());
        let mut duplicate = records.clone();
        duplicate[1] = duplicate[0].clone();
        assert!(validate_map(case, &duplicate).is_err());
        let mut extra = records.clone();
        extra[0]["name"] = "unaccounted".into();
        assert!(validate_map(case, &extra).is_err());
        let mut stale = records.clone();
        stale[0]["statement_hash"] = "stale".into();
        assert!(validate_map(case, &stale).is_err());
    }
}
