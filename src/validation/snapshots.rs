//! Versioned MIR snapshots and function-level comparisons.

use super::{CommonOptions, Outcome, Session, Toolchain, process_passed};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const SCHEMA: u32 = 1;

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(subcommand)]
    pub action: Action,
}

#[derive(Subcommand, Debug, Clone)]
pub enum Action {
    /// Capture one normalized MIR snapshot.
    Capture {
        #[arg(long)]
        source: PathBuf,
    },
    /// Compare two retained MIR snapshots.
    Diff {
        #[arg(long)]
        before: PathBuf,
        #[arg(long)]
        after: PathBuf,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceIdentity {
    origin: String,
    blake3: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProducerIdentity {
    toolchain: String,
    rustc_blake3: String,
    sysroot: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FunctionSnapshot {
    signature: String,
    body: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    schema: u32,
    source: SourceIdentity,
    producer: ProducerIdentity,
    functions: BTreeMap<String, FunctionSnapshot>,
}

#[derive(Debug, Serialize)]
struct FunctionDifference {
    function: String,
    before_lines: usize,
    after_lines: usize,
    first_change: Option<(usize, String, String)>,
}

#[derive(Debug, Serialize)]
struct DiffReport {
    schema: u32,
    identical: bool,
    added: Vec<String>,
    removed: Vec<String>,
    changed: Vec<FunctionDifference>,
    before: SourceIdentityView,
    after: SourceIdentityView,
}

#[derive(Debug, Serialize)]
struct SourceIdentityView {
    source_blake3: String,
    producer_rustc_blake3: String,
    function_count: usize,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let request = serde_json::json!({
        "out": options.common.out,
        "toolchain": options.common.toolchain,
        "action": format!("{:?}", options.action),
        "timeout_ms": options.common.timeout_ms,
        "max_storage_mib": options.common.max_storage_mib,
        "min_free_mib": options.common.min_free_mib,
    });
    session.write("request.json", &request)?;
    match options.action {
        Action::Capture { source } => capture(&mut session, &options.common, &source),
        Action::Diff { before, after } => diff(&session, &before, &after),
    }
}

fn capture(session: &mut Session, common: &CommonOptions, source: &Path) -> Result<bool> {
    let bytes = fs::read(source)
        .with_context(|| format!("Read the snapshot source at {}", source.display()))?;
    ensure!(!bytes.is_empty(), "The snapshot source is empty");
    session.write(
        "source-origin.json",
        &serde_json::json!({"path": source, "blake3": blake3::hash(&bytes).to_hex().to_string()}),
    )?;
    fs::write(session.root.join("source.rs"), &bytes).context("Preserve the snapshot source")?;
    let toolchain = Toolchain::resolve(session, &common.toolchain)?;
    let mut command = toolchain.rustc_command();
    command
        .args([
            "--edition=2021",
            "--crate-type=lib",
            "--color=never",
            "-Zunpretty=mir",
        ])
        .arg(session.root.join("source.rs"));
    let output = session.run("snapshot-mir", &mut command)?;
    if !process_passed(&output) {
        session.finish(
            &serde_json::json!({
                "schema": SCHEMA,
                "outcome": Outcome::from_process(&output),
                "error": "The compiler did not produce MIR",
            }),
            false,
        )?;
        return Ok(false);
    }
    let source_path = session.root.join("source.rs");
    let normalized = output
        .stdout
        .replace(&source_path.display().to_string(), "<source>");
    let functions = match parse_mir(&normalized) {
        Ok(functions) if !functions.is_empty() => functions,
        Ok(_) => {
            session.finish(
                &serde_json::json!({
                    "schema": SCHEMA,
                    "outcome": Outcome::Unverified,
                    "error": "The MIR output contains no functions",
                }),
                false,
            )?;
            return Ok(false);
        }
        Err(error) => {
            session.finish(
                &serde_json::json!({
                    "schema": SCHEMA,
                    "outcome": Outcome::Unverified,
                    "error": format!("{error:#}"),
                }),
                false,
            )?;
            return Ok(false);
        }
    };
    let snapshot = Snapshot {
        schema: SCHEMA,
        source: SourceIdentity {
            origin: source.display().to_string(),
            blake3: blake3::hash(&bytes).to_hex().to_string(),
        },
        producer: ProducerIdentity {
            toolchain: toolchain.name.clone(),
            rustc_blake3: toolchain.rustc_blake3.clone(),
            sysroot: toolchain.sysroot.display().to_string(),
        },
        functions,
    };
    session.write("snapshot.json", &snapshot)?;
    session.finish(
        &serde_json::json!({
            "schema": SCHEMA,
            "outcome": Outcome::Pass,
            "snapshot": "snapshot.json",
            "function_count": snapshot.functions.len(),
        }),
        true,
    )
}

fn diff(session: &Session, before: &Path, after: &Path) -> Result<bool> {
    let before_snapshot = read_snapshot(before)?;
    let after_snapshot = read_snapshot(after)?;
    let report = compare(&before_snapshot, &after_snapshot);
    session.write("diff.json", &report)?;
    session.finish(
        &serde_json::json!({
            "schema": SCHEMA,
            "outcome": Outcome::Pass,
            "diff": "diff.json",
            "identical": report.identical,
        }),
        true,
    )
}

fn read_snapshot(path: &Path) -> Result<Snapshot> {
    let bytes =
        fs::read(path).with_context(|| format!("Read the snapshot at {}", path.display()))?;
    let snapshot: Snapshot = serde_json::from_slice(&bytes)
        .with_context(|| format!("Decode the snapshot at {}", path.display()))?;
    ensure!(
        snapshot.schema == SCHEMA,
        "The snapshot schema {} is not supported",
        snapshot.schema
    );
    Ok(snapshot)
}

fn parse_mir(stdout: &str) -> Result<BTreeMap<String, FunctionSnapshot>> {
    let mut functions = BTreeMap::new();
    let mut current: Option<(String, String, Vec<String>)> = None;
    let mut const_eval = false;
    for raw in stdout.lines() {
        if raw.trim().starts_with("// MIR FOR CTFE") {
            const_eval = true;
            continue;
        }
        if const_eval {
            continue;
        }
        let line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("fn ") {
            ensure!(
                current.is_none(),
                "The MIR output contains a nested function"
            );
            let name = rest
                .split('(')
                .next()
                .context("The MIR function has no name")?
                .to_owned();
            ensure!(!name.is_empty(), "The MIR function name is empty");
            current = Some((name, line.clone(), vec![line]));
            continue;
        }
        if let Some((name, signature, body)) = current.as_mut() {
            body.push(line.clone());
            if line == "}" {
                let body = std::mem::take(body);
                ensure!(
                    functions
                        .insert(
                            name.clone(),
                            FunctionSnapshot {
                                signature: signature.clone(),
                                body,
                            },
                        )
                        .is_none(),
                    "The MIR output repeats a function name"
                );
                current = None;
            }
        }
    }
    ensure!(current.is_none(), "The MIR output ends inside a function");
    Ok(functions)
}

fn compare(before: &Snapshot, after: &Snapshot) -> DiffReport {
    let added = after
        .functions
        .keys()
        .filter(|name| !before.functions.contains_key(*name))
        .cloned()
        .collect::<Vec<_>>();
    let removed = before
        .functions
        .keys()
        .filter(|name| !after.functions.contains_key(*name))
        .cloned()
        .collect::<Vec<_>>();
    let changed = before
        .functions
        .iter()
        .filter_map(|(name, old)| {
            let new = after.functions.get(name)?;
            if old.signature == new.signature && old.body == new.body {
                return None;
            }
            let first_change = old
                .body
                .iter()
                .zip(&new.body)
                .enumerate()
                .find(|(_, (left, right))| left != right)
                .map(|(index, (left, right))| (index, left.clone(), right.clone()));
            Some(FunctionDifference {
                function: name.clone(),
                before_lines: old.body.len(),
                after_lines: new.body.len(),
                first_change,
            })
        })
        .collect::<Vec<_>>();
    DiffReport {
        schema: SCHEMA,
        identical: added.is_empty() && removed.is_empty() && changed.is_empty(),
        added,
        removed,
        changed,
        before: SourceIdentityView {
            source_blake3: before.source.blake3.clone(),
            producer_rustc_blake3: before.producer.rustc_blake3.clone(),
            function_count: before.functions.len(),
        },
        after: SourceIdentityView {
            source_blake3: after.source.blake3.clone(),
            producer_rustc_blake3: after.producer.rustc_blake3.clone(),
            function_count: after.functions.len(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(source: &str, functions: &[(&str, &[&str])]) -> Snapshot {
        Snapshot {
            schema: SCHEMA,
            source: SourceIdentity {
                origin: "fixture.rs".into(),
                blake3: source.into(),
            },
            producer: ProducerIdentity {
                toolchain: "fixture".into(),
                rustc_blake3: "fixture-compiler".into(),
                sysroot: "/fixture".into(),
            },
            functions: functions
                .iter()
                .map(|(name, body)| {
                    (
                        (*name).to_owned(),
                        FunctionSnapshot {
                            signature: format!("fn {name}(_1: u64) -> u64 {{"),
                            body: body.iter().map(|line| (*line).to_owned()).collect(),
                        },
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn parses_functions_and_ignores_comments() {
        let mir = "// WARNING: human consumers only\n\nfn one(_1: u64) -> u64 {\n    _0 = _1;\n}\n\nfn two() {\n}\n";
        let functions = parse_mir(mir).expect("valid MIR");
        assert_eq!(functions.len(), 2);
        assert_eq!(functions["one"].body[1], "_0 = _1;");
        assert!(functions["two"].body.last().is_some_and(|line| line == "}"));
    }

    #[test]
    fn const_eval_mir_does_not_repeat_functions() {
        let mir = "fn one() {\n}\n\n// MIR FOR CTFE\nfn one() {\n}\n";
        let functions = parse_mir(mir).expect("valid MIR");
        assert_eq!(functions.len(), 1);
    }

    #[test]
    fn rejects_nested_and_incomplete_functions() {
        assert!(parse_mir("fn one() {\nfn two() {\n}\n").is_err());
        assert!(parse_mir("fn one() {\n").is_err());
    }

    #[test]
    fn diff_reports_added_removed_and_changed_functions() {
        let before = snapshot(
            "before",
            &[("stable", &["fn", "}"]), ("removed", &["fn", "}"])],
        );
        let after = snapshot(
            "after",
            &[("stable", &["fn", "}"]), ("added", &["fn", "}"])],
        );
        let report = compare(&before, &after);
        assert!(report.added.contains(&"added".to_owned()));
        assert!(report.removed.contains(&"removed".to_owned()));
        assert!(!report.identical);

        let changed_before = snapshot("changed-before", &[("stable", &["fn", "x = 1;", "}"])]);
        let changed_after = snapshot("changed-after", &[("stable", &["fn", "x = 2;", "}"])]);
        let report = compare(&changed_before, &changed_after);
        assert!(!report.identical);
        assert_eq!(report.changed.len(), 1);
        assert_eq!(report.changed[0].function, "stable");
    }

    #[test]
    fn unknown_snapshot_fields_are_rejected() {
        let encoded = serde_json::json!({
            "schema": SCHEMA,
            "source": {"origin": "a", "blake3": "b"},
            "producer": {"toolchain": "c", "rustc_blake3": "d", "sysroot": "e"},
            "functions": {},
            "unexpected": true,
        });
        assert!(serde_json::from_value::<Snapshot>(encoded).is_err());
    }
}
