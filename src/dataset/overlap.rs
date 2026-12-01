//! Compare retained teacher bytes without consulting checker, feedback, or scoring files.

use super::{SCHEMA, digest};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

// Deserialize only the public identities needed from the digest-bound record.
#[derive(Deserialize)]
struct Record {
    schema: u32,
    semantic_identity: String,
    structural_identity: String,
    split: String,
    prompt: Prompt,
    teacher: Teacher,
}

#[derive(Deserialize)]
struct Prompt {
    target: String,
    abi: String,
    target_features: Vec<String>,
}

#[derive(Deserialize)]
struct Teacher {
    compiler: String,
    compiler_lab_executable_sha256: String,
    optimization: String,
    flags: String,
    isa_flags: Vec<String>,
    #[serde(default)]
    bytes_sha256: String,
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct Settings {
    compiler: String,
    compiler_lab_executable_sha256: String,
    target: String,
    abi: String,
    optimization: String,
    flags: String,
    isa_flags: Vec<String>,
}

fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn retained(path: &Path) -> Result<Vec<u8>> {
    ensure!(
        path.symlink_metadata()?.is_file(),
        "Not a retained regular file"
    );
    Ok(fs::read(path)?)
}

fn settings(root: &Path, entry: &Value, split: &str, id: &str) -> Result<(Settings, String)> {
    ensure!(entry["outcome"] == "pass", "No successful teacher record");
    ensure!(is_digest(id), "Invalid semantic identity");
    let bytes = retained(&root.join(split).join(id).join("record.json"))
        .context("Cannot read record.json")?;
    ensure!(
        entry["record_sha256"].as_str() == Some(&digest(&bytes)),
        "Stale record.json digest"
    );
    let record: Record = serde_json::from_slice(&bytes)?;
    ensure!(
        record.schema == SCHEMA
            && record.semantic_identity == id
            && record.split == split
            && entry["structural_identity"].as_str() == Some(&record.structural_identity),
        "Record membership differs"
    );
    let mut teacher = record.teacher;
    let prompt = record.prompt;
    ensure!(
        is_digest(&teacher.compiler_lab_executable_sha256)
            && [
                &teacher.compiler,
                &teacher.optimization,
                &teacher.flags,
                &prompt.target,
                &prompt.abi
            ]
            .iter()
            .all(|s| !s.trim().is_empty())
            && teacher.isa_flags.iter().all(|s| !s.trim().is_empty())
            && teacher.isa_flags == prompt.target_features,
        "Incomplete or conflicting teacher configuration"
    );
    teacher.isa_flags.sort_unstable();
    Ok((
        Settings {
            compiler: teacher.compiler,
            compiler_lab_executable_sha256: teacher.compiler_lab_executable_sha256,
            target: prompt.target,
            abi: prompt.abi,
            optimization: teacher.optimization,
            flags: teacher.flags,
            isa_flags: teacher.isa_flags,
        },
        teacher.bytes_sha256,
    ))
}

struct Member<'a> {
    id: &'a str,
    structural: &'a str,
    sha256: String,
}

impl Member<'_> {
    fn final_bytes(&self, root: &Path, split: &str) -> Result<Vec<u8>> {
        ensure!(
            is_digest(&self.sha256),
            "Missing or invalid teacher byte digest"
        );
        let bytes = retained(&root.join(split).join(self.id).join("final.bin"))
            .context("Cannot read final.bin")?;
        ensure!(
            !bytes.is_empty() && digest(&bytes) == self.sha256,
            "Empty or stale final.bin"
        );
        Ok(bytes)
    }
}

#[derive(Default)]
struct Group<'a> {
    train: Vec<Member<'a>>,
    eval: Vec<Member<'a>>,
}

struct ByteClass<'a> {
    bytes: Vec<u8>,
    ids: Vec<&'a str>,
}

// r[impl dataset_overlap.comparison]
// r[impl dataset_overlap.split_policy]
pub(super) fn report(root: &Path, entries: &[Value]) -> Result<Value> {
    let mut groups: BTreeMap<Settings, Group<'_>> = BTreeMap::new();
    let mut unassigned_training = BTreeMap::new();
    let mut evaluation = BTreeMap::new();
    for entry in entries {
        let id = entry["semantic_identity"]
            .as_str()
            .context("Missing corpus identity")?;
        let structural = entry["structural_identity"]
            .as_str()
            .context("Missing structural identity")?;
        let split = entry["split"].as_str().context("Missing split")?;
        ensure!(matches!(split, "train" | "eval"), "Unknown dataset split");
        match settings(root, entry, split, id) {
            Ok((config, sha256)) => {
                let group = groups.entry(config).or_default();
                let members = if split == "train" {
                    &mut group.train
                } else {
                    &mut group.eval
                };
                members.push(Member {
                    id,
                    structural,
                    sha256,
                });
            }
            Err(error) if split == "train" => {
                // The missing configuration could belong to any comparison group.
                unassigned_training.insert(id, format!("{error:#}"));
            }
            Err(error) => {
                evaluation.insert(
                    id,
                    json!({"structural_identity": structural,
                    "status": "unknown", "detail": format!("{error:#}")}),
                );
            }
        }
    }

    let mut configurations = BTreeMap::new();
    let (mut seen, mut unseen) = (0, 0);
    for (config, group) in groups {
        let config_id = digest(&serde_json::to_vec(&config)?);
        let train_count = group.train.len();
        let mut incomplete = BTreeMap::new();
        let mut index: BTreeMap<(usize, String), Vec<ByteClass<'_>>> = BTreeMap::new();
        for member in group.train {
            match member.final_bytes(root, "train") {
                Ok(bytes) => {
                    let candidates = index.entry((bytes.len(), member.sha256)).or_default();
                    if let Some(class) = candidates.iter_mut().find(|c| c.bytes == bytes) {
                        class.ids.push(member.id);
                    } else {
                        candidates.push(ByteClass {
                            bytes,
                            ids: vec![member.id],
                        });
                    }
                }
                Err(error) => {
                    incomplete.insert(member.id, format!("{error:#}"));
                }
            }
        }
        for class in index.values_mut().flatten() {
            class.ids.sort_unstable();
        }
        let complete = train_count != 0 && incomplete.is_empty() && unassigned_training.is_empty();
        for member in group.eval {
            let mut row = json!({"structural_identity": member.structural, "configuration_sha256": config_id,
                "complete_training_group": complete, "status": "unknown"});
            match member.final_bytes(root, "eval") {
                Ok(bytes) => {
                    let key = (bytes.len(), member.sha256);
                    row["bytes"] = json!(key.0);
                    row["bytes_sha256"] = json!(key.1);
                    let matched = index
                        .get(&key)
                        .and_then(|bucket| bucket.iter().find(|class| class.bytes == bytes));
                    if let Some(class) = matched {
                        seen += 1;
                        row["status"] = json!("seen");
                        row["matching_training_records"] = json!(class.ids);
                    } else if complete {
                        unseen += 1;
                        row["status"] = json!("unseen");
                    } else {
                        row["detail"] = json!(if train_count == 0 {
                            "No comparable training group"
                        } else {
                            "Incomplete training evidence"
                        });
                    }
                }
                Err(error) => {
                    row["detail"] = json!(format!("{error:#}"));
                }
            }
            evaluation.insert(member.id, row);
        }
        configurations.insert(
            config_id,
            json!({"settings": config, "training_records": train_count,
            "incomplete_training": incomplete}),
        );
    }
    Ok(
        json!({"schema": "compiler-lab.teacher-byte-overlap/v1", "configurations": configurations,
        "unassigned_training": unassigned_training, "evaluation": evaluation,
        "counts": {"seen": seen, "unseen": unseen, "unknown": evaluation.len() - seen - unseen}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Public artifact fixtures only. There is no checker or private evaluator directory.
    fn publish(root: &Path, name: &str, split: &str, target: &str, bytes: &[u8]) -> Result<Value> {
        let id = digest(name.as_bytes());
        let structural = digest(format!("group:{name}").as_bytes());
        let dir = root.join(split).join(&id);
        fs::create_dir_all(&dir)?;
        let record = serde_json::to_vec(&json!({"schema": SCHEMA, "split": split,
            "semantic_identity": id, "structural_identity": structural,
            "prompt": {"target": target, "abi": "system_v", "target_features": []},
            "teacher": {"compiler": "fixture", "compiler_lab_executable_sha256": digest(b"lab"),
                "optimization": "speed", "flags": "opt_level=speed", "isa_flags": [], "bytes_sha256": digest(bytes)}
        }))?;
        fs::write(dir.join("record.json"), &record)?;
        fs::write(dir.join("final.bin"), bytes)?;
        Ok(
            json!({"outcome": "pass", "semantic_identity": id, "structural_identity": structural,
            "record_sha256": digest(&record), "split": split}),
        )
    }

    // r[verify dataset_overlap.comparison]
    #[test]
    fn byte_matches_require_a_comparable_group() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let entries = [
            publish(root, "b", "train", "x86_64", &[1, 2])?,
            publish(root, "different-target", "eval", "aarch64", &[1, 2])?,
            publish(root, "a", "train", "x86_64", &[1, 2])?,
            publish(root, "same", "eval", "x86_64", &[1, 2])?,
            publish(root, "different-bytes", "eval", "x86_64", &[2, 1])?,
        ];
        let checked = report(root, &entries)?;
        let rows = &checked["evaluation"];
        let mut expected_ids = [digest(b"b"), digest(b"a")];
        expected_ids.sort();
        assert_eq!(
            rows[digest(b"same")]["matching_training_records"],
            json!(expected_ids)
        );
        assert_eq!(rows[digest(b"different-target")]["status"], "unknown");
        assert_eq!(rows[digest(b"different-bytes")]["status"], "unseen");
        assert_eq!(
            checked["counts"],
            json!({"seen": 1, "unseen": 1, "unknown": 1})
        );
        Ok(())
    }

    // r[verify dataset_overlap.split_policy]
    #[test]
    fn missing_or_stale_files_cannot_establish_novelty() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let entries = [
            publish(root, "ok", "train", "x86_64", &[1])?,
            publish(root, "missing", "train", "x86_64", &[2])?,
            publish(root, "stale", "train", "x86_64", &[3])?,
            publish(root, "duplicate", "eval", "x86_64", &[1])?,
            publish(root, "maybe", "eval", "x86_64", &[2])?,
            publish(root, "invalid", "eval", "x86_64", &[1])?,
        ];
        fs::remove_file(
            root.join("train")
                .join(digest(b"missing"))
                .join("final.bin"),
        )?;
        fs::write(
            root.join("train").join(digest(b"stale")).join("final.bin"),
            [2],
        )?;
        fs::write(
            root.join("eval").join(digest(b"invalid")).join("final.bin"),
            [4],
        )?;
        let checked = report(root, &entries)?;
        let rows = &checked["evaluation"];
        assert_eq!(
            rows[digest(b"duplicate")]["matching_training_records"],
            json!([digest(b"ok")])
        );
        assert_eq!(rows[digest(b"duplicate")]["complete_training_group"], false);
        assert_eq!(rows[digest(b"maybe")]["status"], "unknown");
        assert_eq!(rows[digest(b"invalid")]["status"], "unknown");
        let key = rows[digest(b"maybe")]["configuration_sha256"]
            .as_str()
            .unwrap();
        let incomplete = &checked["configurations"][key]["incomplete_training"];
        assert!(
            incomplete[digest(b"stale")]
                .as_str()
                .unwrap()
                .contains("stale final.bin")
        );
        assert!(
            incomplete[digest(b"missing")]
                .as_str()
                .unwrap()
                .contains("Cannot read final.bin")
        );
        assert_eq!(
            checked["counts"],
            json!({"seen": 1, "unseen": 0, "unknown": 2})
        );
        Ok(())
    }
}
