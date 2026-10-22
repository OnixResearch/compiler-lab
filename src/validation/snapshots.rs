//! Versioned MIR snapshots and function-level comparisons.

use super::{CommonOptions, Outcome, Session, Toolchain, hash_file, process_passed};
use anyhow::{Context, Result, ensure};
use clap::{Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Producer {
    /// Normalized MIR from the pinned rustc.
    Mir,
    /// Function bodies from a Charon LLBC file.
    Charon,
}

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(subcommand)]
    pub action: Action,
}

#[derive(Subcommand, Debug, Clone)]
pub enum Action {
    /// Capture one normalized snapshot.
    Capture {
        #[arg(long)]
        source: PathBuf,
        /// Select the snapshot producer.
        #[arg(long, value_enum, default_value_t = Producer::Mir)]
        producer: Producer,
        /// Charon binary for the Charon producer. The command searches PATH when this option is absent.
        #[arg(long)]
        charon: Option<PathBuf>,
        /// Keep only functions from this crate.
        #[arg(long)]
        crate_name: Option<String>,
    },
    /// Compare two retained snapshots.
    Diff {
        #[arg(long)]
        before: PathBuf,
        #[arg(long)]
        after: PathBuf,
    },
    /// Compare snapshots of one Rust corpus across two Charon binaries.
    Churn {
        #[arg(long)]
        corpus: PathBuf,
        #[arg(long)]
        before_charon: PathBuf,
        #[arg(long)]
        after_charon: PathBuf,
        /// Keep only functions from this crate.
        #[arg(long)]
        crate_name: Option<String>,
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
    #[serde(default = "default_producer_kind")]
    kind: String,
    #[serde(default)]
    version: String,
    toolchain: String,
    rustc_blake3: String,
    sysroot: String,
}

fn default_producer_kind() -> String {
    "rustc-mir".to_owned()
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
    producer_kind: String,
    producer_version: String,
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
        Action::Capture {
            source,
            producer,
            charon,
            crate_name,
        } => capture(
            &mut session,
            &options.common,
            &source,
            producer,
            charon.as_deref(),
            crate_name.as_deref(),
        ),
        Action::Diff { before, after } => diff(&session, &before, &after),
        Action::Churn {
            corpus,
            before_charon,
            after_charon,
            crate_name,
        } => churn(
            &mut session,
            &corpus,
            &before_charon,
            &after_charon,
            crate_name.as_deref(),
        ),
    }
}

fn capture(
    session: &mut Session,
    common: &CommonOptions,
    source: &Path,
    producer: Producer,
    charon: Option<&Path>,
    crate_name: Option<&str>,
) -> Result<bool> {
    let bytes = fs::read(source)
        .with_context(|| format!("Read the snapshot source at {}", source.display()))?;
    ensure!(!bytes.is_empty(), "The snapshot source is empty");
    session.write(
        "source-origin.json",
        &serde_json::json!({"path": source, "blake3": blake3::hash(&bytes).to_hex().to_string()}),
    )?;
    let snapshot = match producer {
        Producer::Mir => capture_mir(session, common, source, &bytes),
        Producer::Charon => {
            let binary = match super::tools::locate(charon, "charon") {
                Ok(binary) => binary,
                Err(error) => {
                    session.finish(
                        &serde_json::json!({
                            "schema": SCHEMA,
                            "outcome": Outcome::Unavailable,
                            "error": format!("{error:#}"),
                        }),
                        false,
                    )?;
                    return Ok(false);
                }
            };
            capture_charon(session, &binary, source, &bytes, crate_name)
        }
    };
    let snapshot = match snapshot {
        Ok(snapshot) => snapshot,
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
    session.write("snapshot.json", &snapshot)?;
    session.finish(
        &serde_json::json!({
            "schema": SCHEMA,
            "outcome": Outcome::Pass,
            "snapshot": "snapshot.json",
            "producer": snapshot.producer.kind,
            "producer_version": snapshot.producer.version,
            "function_count": snapshot.functions.len(),
        }),
        true,
    )
}

fn capture_mir(
    session: &mut Session,
    common: &CommonOptions,
    source: &Path,
    bytes: &[u8],
) -> Result<Snapshot> {
    fs::write(session.root.join("source.rs"), bytes).context("Preserve the snapshot source")?;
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
    ensure!(
        process_passed(&output),
        "The compiler did not produce MIR: {}",
        first_stderr(&output)
    );
    let source_path = session.root.join("source.rs");
    let normalized = output
        .stdout
        .replace(&source_path.display().to_string(), "<source>");
    let functions = parse_mir(&normalized)?;
    ensure!(
        !functions.is_empty(),
        "The MIR output contains no functions"
    );
    Ok(Snapshot {
        schema: SCHEMA,
        source: SourceIdentity {
            origin: source.display().to_string(),
            blake3: blake3::hash(bytes).to_hex().to_string(),
        },
        producer: ProducerIdentity {
            kind: "rustc-mir".to_owned(),
            version: toolchain.name.clone(),
            toolchain: toolchain.name.clone(),
            rustc_blake3: toolchain.rustc_blake3.clone(),
            sysroot: toolchain.sysroot.display().to_string(),
        },
        functions,
    })
}

fn capture_charon(
    session: &mut Session,
    binary: &Path,
    source: &Path,
    bytes: &[u8],
    crate_name: Option<&str>,
) -> Result<Snapshot> {
    let version = super::tools::version(session, "charon", binary)?;
    ensure!(
        supported_charon(&version),
        "The Charon version {} is not supported",
        version
    );
    let work = session.root.join("charon");
    fs::create_dir_all(&work)?;
    charon_snapshot(
        session,
        binary,
        &version,
        source,
        bytes,
        &work,
        "snapshot-charon",
        crate_name,
    )
}

#[allow(clippy::too_many_arguments)]
fn charon_snapshot(
    session: &mut Session,
    binary: &Path,
    version: &str,
    source: &Path,
    bytes: &[u8],
    work: &Path,
    label: &str,
    crate_name: Option<&str>,
) -> Result<Snapshot> {
    let (_, root) = write_charon_llbc(session, binary, version, bytes, work, label)?;
    let functions = charon_functions(&root, crate_name)?;
    ensure!(!functions.is_empty(), "Charon produced no local functions");
    Ok(Snapshot {
        schema: SCHEMA,
        source: SourceIdentity {
            origin: source.display().to_string(),
            blake3: blake3::hash(bytes).to_hex().to_string(),
        },
        producer: ProducerIdentity {
            kind: "charon-llbc".to_owned(),
            version: version.to_owned(),
            toolchain: "charon".to_owned(),
            rustc_blake3: hash_file(binary)?,
            sysroot: binary
                .parent()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
        },
        functions,
    })
}

pub(crate) fn write_charon_llbc(
    session: &mut Session,
    binary: &Path,
    version: &str,
    bytes: &[u8],
    work: &Path,
    label: &str,
) -> Result<(PathBuf, Value)> {
    fs::create_dir_all(work)?;
    let source_path = work.join("source.rs");
    fs::write(&source_path, bytes).context("Preserve the snapshot source")?;
    let output_path = work.join("input.llbc");
    if output_path.exists() {
        fs::remove_file(&output_path)?;
    }
    let mut command = Command::new(binary);
    command
        .args(["rustc", "--dest-file"])
        .arg(&output_path)
        .args(["--mir", "built", "--no-dedup-serialized-ast", "--"])
        .arg(&source_path);
    let output = session.run(label, &mut command)?;
    ensure!(
        process_passed(&output),
        "Charon did not produce LLBC: {}",
        first_stderr(&output)
    );
    let json = fs::read(&output_path).context("Read the Charon LLBC output")?;
    let root: Value = serde_json::from_slice(&json).context("Decode the Charon LLBC output")?;
    let encoded_version = root
        .get("charon_version")
        .and_then(Value::as_str)
        .context("The Charon output has no version")?;
    ensure!(
        supported_charon(encoded_version),
        "The encoded Charon version {} is not supported",
        encoded_version
    );
    ensure!(
        encoded_version == version,
        "The Charon binary {} produced version {}",
        binary.display(),
        encoded_version
    );
    ensure!(
        root.get("has_errors").and_then(Value::as_bool) == Some(false),
        "Charon reported errors"
    );
    Ok((output_path, root))
}

pub(crate) fn supported_charon(version: &str) -> bool {
    version.starts_with("0.1.")
}

fn first_stderr(output: &super::ProcessOutput) -> String {
    output
        .stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no diagnostic")
        .to_owned()
}

fn charon_functions(
    root: &Value,
    crate_name: Option<&str>,
) -> Result<BTreeMap<String, FunctionSnapshot>> {
    let translated = root
        .get("translated")
        .context("The Charon output has no translated crate")?;
    let encoded_crate = translated
        .get("crate_name")
        .and_then(Value::as_str)
        .context("The Charon output has no crate name")?;
    let filter = crate_name.unwrap_or(encoded_crate);
    let declarations = translated
        .get("fun_decls")
        .and_then(Value::as_array)
        .context("The Charon output has no function declarations")?;
    let mut functions = BTreeMap::new();
    for declaration in declarations {
        if declaration.is_null() {
            continue;
        }
        let metadata = match declaration.get("item_meta") {
            Some(metadata) => metadata,
            None => continue,
        };
        let path = item_path(
            metadata
                .get("name")
                .context("A Charon function has no name")?,
        )?;
        if path.first().map(String::as_str) != Some(filter) {
            continue;
        }
        let def_id = declaration
            .get("def_id")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let mut key = path.join("::");
        if functions.contains_key(&key) {
            key = format!("{key}#{def_id}");
        }
        let signature = declaration
            .get("signature")
            .context("A Charon function has no signature")?;
        let body = declaration
            .get("body")
            .context("A Charon function has no body")?;
        ensure!(
            functions
                .insert(
                    key,
                    FunctionSnapshot {
                        signature: canonical_compact(signature)?,
                        body: canonical_lines(body)?,
                    },
                )
                .is_none(),
            "The Charon output repeats a function name"
        );
    }
    Ok(functions)
}

fn item_path(name: &Value) -> Result<Vec<String>> {
    let parts = name
        .as_array()
        .context("A Charon item name is not a list")?;
    let mut path = Vec::with_capacity(parts.len());
    for part in parts {
        let object = part
            .as_object()
            .context("A Charon name part is not an object")?;
        let (kind, value) = object
            .iter()
            .next()
            .context("A Charon name part is empty")?;
        let component = match kind.as_str() {
            "Ident" => value
                .as_array()
                .and_then(|array| array.first())
                .and_then(Value::as_str)
                .context("A Charon identifier is not text")?
                .to_owned(),
            "Impl" => "<impl>".to_owned(),
            "Trait" => format!(
                "<trait:{}>",
                value
                    .as_u64()
                    .context("A Charon trait ID is not a number")?
            ),
            other => format!("<{other}>"),
        };
        path.push(component);
    }
    ensure!(!path.is_empty(), "A Charon item name is empty");
    Ok(path)
}

fn canonicalize(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut entries = object.iter().collect::<Vec<_>>();
            entries.sort_by(|left, right| left.0.cmp(right.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| {
                        let value = if value.is_u64()
                            && matches!(key.as_str(), "id" | "Regular" | "file_id" | "line" | "col")
                        {
                            Value::String(format!("<{key}>"))
                        } else {
                            canonicalize(value)
                        };
                        (key.clone(), value)
                    })
                    .collect(),
            )
        }
        Value::Array(array) => Value::Array(array.iter().map(canonicalize).collect()),
        other => other.clone(),
    }
}

fn canonical_compact(value: &Value) -> Result<String> {
    Ok(serde_json::to_string(&canonicalize(value))?)
}

fn canonical_lines(value: &Value) -> Result<Vec<String>> {
    let encoded = serde_json::to_string_pretty(&canonicalize(value))?;
    let mut lines = encoded.lines().map(str::to_owned).collect::<Vec<_>>();
    ensure!(!lines.is_empty(), "A canonical producer value is empty");
    if lines.is_empty() {
        lines.push(String::new());
    }
    Ok(lines)
}

#[derive(Debug, Serialize)]
struct ChurnEntry {
    source: String,
    identical: bool,
    added: Vec<String>,
    removed: Vec<String>,
    changed: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ChurnReport {
    schema: u32,
    outcome: Outcome,
    before_version: String,
    after_version: String,
    before_charon_blake3: String,
    after_charon_blake3: String,
    sources: Vec<ChurnEntry>,
    unstable: Vec<String>,
}

fn churn(
    session: &mut Session,
    corpus: &Path,
    before_charon: &Path,
    after_charon: &Path,
    crate_name: Option<&str>,
) -> Result<bool> {
    let binaries = [
        super::tools::locate(Some(before_charon), "charon"),
        super::tools::locate(Some(after_charon), "charon"),
    ];
    let (before_binary, after_binary) = match binaries {
        [Ok(before), Ok(after)] => (before, after),
        [before, after] => {
            let errors = [before.err(), after.err()]
                .into_iter()
                .flatten()
                .map(|error| format!("{error:#}"))
                .collect::<Vec<_>>();
            session.finish(
                &serde_json::json!({
                    "schema": SCHEMA,
                    "outcome": Outcome::Unavailable,
                    "errors": errors,
                }),
                false,
            )?;
            return Ok(false);
        }
    };
    let before_version = super::tools::version(session, "charon-before", &before_binary)?;
    let after_version = super::tools::version(session, "charon-after", &after_binary)?;
    ensure!(
        supported_charon(&before_version) && supported_charon(&after_version),
        "A Charon version is not supported"
    );
    let mut sources = fs::read_dir(corpus)
        .with_context(|| format!("Read the corpus at {}", corpus.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    sources.retain(|path| path.extension().is_some_and(|extension| extension == "rs"));
    sources.sort();
    ensure!(!sources.is_empty(), "The churn corpus has no Rust sources");
    let mut entries = Vec::with_capacity(sources.len());
    let mut unstable = std::collections::BTreeSet::new();
    for (index, source) in sources.iter().enumerate() {
        let bytes = fs::read(source)
            .with_context(|| format!("Read the churn source at {}", source.display()))?;
        ensure!(!bytes.is_empty(), "A churn source is empty");
        let mut snapshots = Vec::with_capacity(2);
        for (variant, binary, version) in [
            ("before", &before_binary, &before_version),
            ("after", &after_binary, &after_version),
        ] {
            let work = session
                .root
                .join("churn")
                .join(format!("{index:04}-{variant}"));
            snapshots.push(charon_snapshot(
                session,
                binary,
                version,
                source,
                &bytes,
                &work,
                &format!("churn-{index:04}-{variant}"),
                crate_name,
            )?);
        }
        let report = compare(&snapshots[0], &snapshots[1]);
        unstable.extend(report.added.iter().cloned());
        unstable.extend(report.removed.iter().cloned());
        unstable.extend(report.changed.iter().map(|item| item.function.clone()));
        entries.push(ChurnEntry {
            source: source.display().to_string(),
            identical: report.identical,
            added: report.added,
            removed: report.removed,
            changed: report
                .changed
                .into_iter()
                .map(|item| item.function)
                .collect(),
        });
    }
    session.write(
        "churn.json",
        &ChurnReport {
            schema: SCHEMA,
            outcome: Outcome::Pass,
            before_version,
            after_version,
            before_charon_blake3: hash_file(&before_binary)?,
            after_charon_blake3: hash_file(&after_binary)?,
            sources: entries,
            unstable: unstable.into_iter().collect(),
        },
    )?;
    session.finish(
        &serde_json::json!({
            "schema": SCHEMA,
            "outcome": Outcome::Pass,
            "churn": "churn.json",
            "source_count": sources.len(),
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
            producer_kind: before.producer.kind.clone(),
            producer_version: before.producer.version.clone(),
            producer_rustc_blake3: before.producer.rustc_blake3.clone(),
            function_count: before.functions.len(),
        },
        after: SourceIdentityView {
            source_blake3: after.source.blake3.clone(),
            producer_kind: after.producer.kind.clone(),
            producer_version: after.producer.version.clone(),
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
                kind: "rustc-mir".into(),
                version: "fixture".into(),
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

    #[test]
    fn charon_functions_filter_dependencies_and_canonicalize() {
        let root: Value = serde_json::json!({
            "charon_version": "0.1.184",
            "has_errors": false,
            "translated": {
                "crate_name": "probe",
                "fun_decls": [
                    {
                        "def_id": 1,
                        "item_meta": {"name": [{"Ident": ["probe", 0]}, {"Ident": ["local", 0]}]},
                        "signature": {"b": 2, "a": 1},
                        "body": {"z": 3, "a": 1}
                    },
                    {
                        "def_id": 2,
                        "item_meta": {"name": [{"Ident": ["core", 0]}, {"Ident": ["foreign", 0]}]},
                        "signature": {},
                        "body": {}
                    }
                ]
            }
        });
        let functions = charon_functions(&root, None).expect("valid Charon output");
        assert_eq!(functions.len(), 1);
        assert_eq!(functions["probe::local"].signature, "{\"a\":1,\"b\":2}");
        assert_eq!(functions["probe::local"].body[1], "  \"a\": 1,");
        assert!(!functions.contains_key("core::foreign"));
    }

    #[test]
    fn unsupported_charon_versions_are_rejected() {
        assert!(supported_charon("0.1.184"));
        assert!(!supported_charon("0.2.0"));
        assert!(!supported_charon(""));
    }
}
