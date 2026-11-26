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
    /// Verus VIR from the Verus verification front end.
    Verus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum VirStage {
    /// Plain VIR.
    Vir,
    /// VIR before simplification.
    Simple,
    /// Polymorphized VIR.
    Poly,
    /// VIR in the SST form used by verification condition generation.
    Sst,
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
        /// Verus binary for the Verus producer. The command searches PATH when this option is absent.
        #[arg(long)]
        verus: Option<PathBuf>,
        /// Select the Verus VIR stage.
        #[arg(long, value_enum, default_value_t = VirStage::Vir)]
        vir_stage: VirStage,
        /// Use the Verus standard library instead of the minimal front end.
        #[arg(long)]
        vstd: bool,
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
    /// Compare Verus VIR snapshots of one corpus across two Verus binaries.
    ChurnVerus {
        #[arg(long)]
        corpus: PathBuf,
        #[arg(long)]
        before_verus: PathBuf,
        #[arg(long)]
        after_verus: PathBuf,
        #[arg(long, value_enum, default_value_t = VirStage::Vir)]
        vir_stage: VirStage,
        #[arg(long)]
        vstd: bool,
    },
}

struct CaptureTools<'a> {
    charon: Option<&'a Path>,
    crate_name: Option<&'a str>,
    verus: Option<&'a Path>,
    vir_stage: VirStage,
    vstd: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceIdentity {
    pub(crate) origin: String,
    pub(crate) blake3: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProducerIdentity {
    #[serde(default = "default_producer_kind")]
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) version: String,
    pub(crate) toolchain: String,
    pub(crate) rustc_blake3: String,
    pub(crate) sysroot: String,
}

fn default_producer_kind() -> String {
    "rustc-mir".to_owned()
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FunctionSnapshot {
    pub(crate) signature: String,
    pub(crate) body: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    pub(crate) schema: u32,
    pub(crate) source: SourceIdentity,
    pub(crate) producer: ProducerIdentity,
    pub(crate) functions: BTreeMap<String, FunctionSnapshot>,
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
            verus,
            vir_stage,
            vstd,
        } => capture(
            &mut session,
            &options.common,
            &source,
            producer,
            CaptureTools {
                charon: charon.as_deref(),
                crate_name: crate_name.as_deref(),
                verus: verus.as_deref(),
                vir_stage,
                vstd,
            },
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
        Action::ChurnVerus {
            corpus,
            before_verus,
            after_verus,
            vir_stage,
            vstd,
        } => churn_verus(
            &mut session,
            &corpus,
            &before_verus,
            &after_verus,
            vir_stage,
            vstd,
        ),
    }
}

fn capture(
    session: &mut Session,
    common: &CommonOptions,
    source: &Path,
    producer: Producer,
    tools: CaptureTools<'_>,
) -> Result<bool> {
    ensure!(
        !source.is_dir(),
        "The snapshot source path {} is a directory, and a capture needs one Rust source file",
        source.display()
    );
    ensure!(
        tools.charon.is_none() || producer == Producer::Charon,
        "The charon path needs --producer charon, and the producer is {:?}",
        producer
    );
    ensure!(
        tools.verus.is_none() || producer == Producer::Verus,
        "The verus path needs --producer verus, and the producer is {:?}",
        producer
    );
    ensure!(
        tools.crate_name.is_none() || producer == Producer::Charon,
        "The crate name needs --producer charon, and the producer is {:?}",
        producer
    );
    ensure!(
        !tools.vstd || producer == Producer::Verus,
        "The vstd flag needs --producer verus, and the producer is {:?}",
        producer
    );
    ensure!(
        tools.vir_stage == VirStage::Vir || producer == Producer::Verus,
        "The vir stage needs --producer verus, and the producer is {:?}",
        producer
    );
    let bytes = fs::read(source)
        .with_context(|| format!("Cannot read the snapshot source at {}", source.display()))?;
    ensure!(!bytes.is_empty(), "The snapshot source is empty");
    session.write(
        "source-origin.json",
        &serde_json::json!({"path": source, "blake3": blake3::hash(&bytes).to_hex().to_string()}),
    )?;
    let snapshot = match producer {
        Producer::Mir => capture_mir(session, common, source, &bytes),
        Producer::Charon => {
            let binary = match super::tools::locate(tools.charon, "charon") {
                Ok(binary) => binary,
                Err(error) => {
                    session.finish(
                        &serde_json::json!({
                            "schema": SCHEMA,
                            "outcome": Outcome::Unavailable,
                            "detail": super::sentence(format!("{error:#}")),
                        }),
                        false,
                    )?;
                    return Ok(false);
                }
            };
            capture_charon(session, &binary, source, &bytes, tools.crate_name)
        }
        Producer::Verus => {
            let binary = match super::tools::locate(tools.verus, "verus") {
                Ok(binary) => binary,
                Err(error) => {
                    session.finish(
                        &serde_json::json!({
                            "schema": SCHEMA,
                            "outcome": Outcome::Unavailable,
                            "detail": super::sentence(format!("{error:#}")),
                        }),
                        false,
                    )?;
                    return Ok(false);
                }
            };
            capture_verus(
                session,
                &binary,
                source,
                &bytes,
                tools.vir_stage,
                tools.vstd,
            )
        }
    };
    let snapshot = match snapshot {
        Ok(snapshot) => snapshot,
        Err(error) => {
            let outcome = if error.downcast_ref::<UnsupportedCompiler>().is_some() {
                Outcome::Unsupported
            } else {
                Outcome::Unverified
            };
            session.finish(
                &serde_json::json!({
                    "schema": SCHEMA,
                    "outcome": outcome,
                    "detail": super::sentence(format!("{error:#}")),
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
            "detail": capture_detail(&snapshot.producer.kind, snapshot.functions.len(), source),
        }),
        true,
    )
}

/// A capture names its function count and its source.
fn capture_detail(producer: &str, functions: usize, source: &Path) -> String {
    let noun = if functions == 1 {
        "function"
    } else {
        "functions"
    };
    super::sentence(format!(
        "The {producer} capture holds {functions} {noun} from {}.",
        source.display()
    ))
}

/// A diff names its agreement or its changed function counts.
fn diff_detail(identical: bool, added: usize, removed: usize, changed: usize) -> String {
    if identical {
        return "The two snapshots agree on every function.".to_owned();
    }
    let parts = [
        (added, "added"),
        (removed, "removed"),
        (changed, "changed"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, label)| format!("{count} {label}"))
    .collect::<Vec<_>>();
    let joined = match parts.as_slice() {
        [only] => only.clone(),
        [first, second] => format!("{first} and {second}"),
        _ => {
            let (last, rest) = parts.split_last().expect("a diff names a change");
            format!("{} and {last}", rest.join(", "))
        }
    };
    super::sentence(format!("The snapshots differ: {joined}"))
}

/// A compiler that refuses the unstable flags cannot produce a snapshot.
#[derive(Debug)]
struct UnsupportedCompiler(String);

impl std::fmt::Display for UnsupportedCompiler {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for UnsupportedCompiler {}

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
    if !process_passed(&output) {
        let line = first_stderr(&output);
        let cause = line.strip_prefix("error: ").unwrap_or(&line);
        let message = format!(
            "The compiler did not produce MIR for {}: {cause}",
            source.display()
        );
        if super::mir::unsupported_diagnostic(&output.stderr) {
            return Err(UnsupportedCompiler(message).into());
        }
        return Err(anyhow::anyhow!(message));
    }
    let source_path = session.root.join("source.rs");
    let normalized = output
        .stdout
        .replace(&source_path.display().to_string(), "<source>");
    let functions = parse_mir(&normalized)?;
    ensure!(
        !functions.is_empty(),
        "The MIR output holds no functions for {}",
        source.display()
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
        "The Charon version {version:?} is not supported"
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
pub(crate) fn charon_snapshot(
    session: &mut Session,
    binary: &Path,
    version: &str,
    source: &Path,
    bytes: &[u8],
    work: &Path,
    label: &str,
    crate_name: Option<&str>,
) -> Result<Snapshot> {
    let (_, root) = write_charon_llbc(session, binary, version, bytes, work, label, &[])?;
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn write_charon_llbc(
    session: &mut Session,
    binary: &Path,
    version: &str,
    bytes: &[u8],
    work: &Path,
    label: &str,
    extra_arguments: &[&str],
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
        .args(["--mir", "built", "--no-dedup-serialized-ast"])
        .args(extra_arguments)
        .arg("--")
        .arg(&source_path);
    let output = session.run(label, &mut command)?;
    if !process_passed(&output) {
        let line = output
            .stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty());
        return Err(anyhow::anyhow!(match line {
            Some(line) => format!("Charon did not produce LLBC: {line}"),
            None => format!(
                "Charon did not produce LLBC with {}, and it captured no message",
                output.status.label()
            ),
        }));
    }
    let json = fs::read(&output_path).with_context(|| {
        format!(
            "Cannot read the Charon LLBC output {}",
            output_path.display()
        )
    })?;
    let root: Value = serde_json::from_slice(&json).with_context(|| {
        format!(
            "Cannot decode the Charon LLBC output {}",
            output_path.display()
        )
    })?;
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
        encoded_version == version.split_whitespace().next().unwrap_or_default(),
        "The Charon binary {} produced version {}",
        binary.display(),
        encoded_version
    );
    ensure!(
        root.get("has_errors").and_then(Value::as_bool) == Some(false),
        "Charon reported errors: {}",
        llbc_error(&root)
    );
    Ok((output_path, root))
}

fn llbc_error(root: &Value) -> String {
    for key in ["errors", "error", "messages", "message"] {
        if let Some(value) = root.get(key) {
            if let Some(text) = value.as_str() {
                return text.to_owned();
            }
            if let Some(text) = value.as_array().and_then(|items| {
                items
                    .iter()
                    .find_map(serde_json::Value::as_str)
            }) {
                return text.to_owned();
            }
        }
    }
    "Charon reported errors".to_owned()
}

pub(crate) fn supported_charon(version: &str) -> bool {
    version.starts_with("0.1.")
}

fn capture_verus(
    session: &mut Session,
    binary: &Path,
    source: &Path,
    bytes: &[u8],
    stage: VirStage,
    vstd: bool,
) -> Result<Snapshot> {
    let raw_version = super::tools::version(session, "verus", binary)?;
    let version = parse_verus_version("probed", &raw_version)?;
    ensure!(
        version.starts_with("0."),
        "The Verus version {} is not supported",
        version
    );
    let work = session.root.join("verus");
    fs::create_dir_all(&work)?;
    verus_snapshot(
        session,
        binary,
        &version,
        source,
        bytes,
        &work,
        "snapshot-verus",
        stage,
        vstd,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn verus_snapshot(
    session: &mut Session,
    binary: &Path,
    version: &str,
    source: &Path,
    bytes: &[u8],
    work: &Path,
    label: &str,
    stage: VirStage,
    vstd: bool,
) -> Result<Snapshot> {
    fs::create_dir_all(work)?;
    let source_path = work.join("source.rs");
    fs::write(&source_path, bytes).context("Preserve the snapshot source")?;
    let log = work.join("vir");
    let mut command = Command::new(binary);
    command
        .args(["--log-all", "--log-dir"])
        .arg(&log)
        .args(["--no-verify", "--crate-type=lib"]);
    if !vstd {
        command.args(["--no-vstd", "--cfg", "verus_no_vstd"]);
    }
    command.arg(&source_path);
    let output = session.run(label, &mut command)?;
    if !process_passed(&output) {
        let line = output
            .stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty());
        return Err(anyhow::anyhow!(match line {
            Some(line) => format!("The Verus front end did not produce VIR: {line}"),
            None => format!(
                "The Verus front end did not produce VIR with {}, and it captured no message",
                output.status.label()
            ),
        }));
    }
    let mut candidates = Vec::new();
    for entry in
        fs::read_dir(&log).with_context(|| format!("Cannot read the Verus VIR at {}", log.display()))?
    {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "vir")
            && stage_matches(&path, stage)
        {
            candidates.push(path);
        }
    }
    candidates.sort();
    ensure!(
        candidates.len() == 1,
        "The Verus output at {} holds {} {} stage files",
        log.display(),
        candidates.len(),
        vir_stage_name(stage)
    );
    let text = fs::read_to_string(&candidates[0]).with_context(|| {
        format!(
            "Cannot read the Verus VIR output {}",
            candidates[0].display()
        )
    })?;
    let functions = vir_functions(&text)?;
    ensure!(
        !functions.is_empty(),
        "The Verus VIR output {} holds no functions",
        candidates[0].display()
    );
    Ok(Snapshot {
        schema: SCHEMA,
        source: SourceIdentity {
            origin: source.display().to_string(),
            blake3: blake3::hash(bytes).to_hex().to_string(),
        },
        producer: ProducerIdentity {
            kind: format!("verus-vir-{}", vir_stage_name(stage)),
            version: version.to_owned(),
            toolchain: "verus".to_owned(),
            rustc_blake3: hash_file(binary)?,
            sysroot: binary
                .parent()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
        },
        functions,
    })
}

pub(crate) fn parse_verus_version(side: &str, raw: &str) -> Result<String> {
    let version = raw
        .split(" | ")
        .find_map(|line| line.strip_prefix("Version: "))
        .or_else(|| {
            raw.lines()
                .find_map(|line| line.trim().strip_prefix("Version: "))
        })
        .with_context(|| format!("The {side} Verus version is absent"))?
        .trim()
        .to_owned();
    ensure!(!version.is_empty(), "The {side} Verus version is empty");
    Ok(version)
}

fn vir_stage_name(stage: VirStage) -> &'static str {
    match stage {
        VirStage::Vir => "vir",
        VirStage::Simple => "simple",
        VirStage::Poly => "poly",
        VirStage::Sst => "sst",
    }
}

fn stage_matches(path: &Path, stage: VirStage) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let stem = name.strip_suffix(".vir").unwrap_or(name);
    match stage {
        VirStage::Vir => {
            !stem.ends_with("-simple") && !stem.ends_with("-poly") && !stem.ends_with("-sst")
        }
        VirStage::Simple => stem.ends_with("-simple"),
        VirStage::Poly => stem.ends_with("-poly"),
        VirStage::Sst => stem.ends_with("-sst"),
    }
}

fn vir_functions(text: &str) -> Result<BTreeMap<String, FunctionSnapshot>> {
    let normalized = normalize_vir(text);
    let mut functions = BTreeMap::new();
    let mut offset = 0;
    while let Some(relative) = normalized[offset..].find("(Function") {
        let start = offset + relative;
        let segment =
            balanced_segment(&normalized, start).context("A Verus function is unclosed")?;
        let name = vir_function_name(segment).context("A Verus function has no name")?;
        let body_start = segment.find(" :body ").unwrap_or(segment.len());
        let signature = segment[..body_start].to_owned();
        let body = vir_tokens(&segment[body_start..]);
        let mut key = name.clone();
        let mut suffix = 1;
        while functions.contains_key(&key) {
            key = format!("{name}#{suffix}");
            suffix += 1;
        }
        functions.insert(key, FunctionSnapshot { signature, body });
        offset = start + segment.len();
    }
    Ok(functions)
}

fn vir_function_name(segment: &str) -> Option<String> {
    let needle = ":name (Fun :path ";
    let start = segment.find(needle)? + needle.len();
    let end = segment[start..]
        .find(|character: char| character.is_whitespace() || character == ')')
        .map(|relative| start + relative)
        .unwrap_or(segment.len());
    let name = segment[start..end].trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn normalize_vir(text: &str) -> String {
    let characters = text.chars().collect::<Vec<_>>();
    let mut stripped = String::with_capacity(text.len());
    let mut index = 0;
    while index < characters.len() {
        if characters[index] == '(' && characters.get(index + 1) == Some(&'@') {
            let mut quote = index + 2;
            while characters
                .get(quote)
                .is_some_and(|character| *character == '@' || character.is_whitespace())
            {
                quote += 1;
            }
            if characters.get(quote) == Some(&'"') {
                let mut close = quote + 1;
                while close < characters.len() && characters[close] != '"' {
                    close += 1;
                }
                stripped.push_str("(span \"<span>\"");
                index = close + 1;
                continue;
            }
        }
        stripped.push(characters[index]);
        index += 1;
    }
    let stripped = mask_rustc_ids(&stripped);
    canonical_join(&vir_tokens(&stripped))
}

fn canonical_join(tokens: &[String]) -> String {
    let mut joined = String::new();
    for token in tokens {
        match token.as_str() {
            "(" => {
                if !joined.is_empty() && !joined.ends_with('(') {
                    joined.push(' ');
                }
                joined.push('(');
            }
            ")" => joined.push(')'),
            word => {
                if !joined.is_empty() && !joined.ends_with('(') {
                    joined.push(' ');
                }
                joined.push_str(word);
            }
        }
    }
    joined
}

fn mask_rustc_ids(text: &str) -> String {
    let characters = text.chars().collect::<Vec<_>>();
    let mut masked = String::with_capacity(text.len());
    let mut index = 0;
    while index < characters.len() {
        if characters[index..].starts_with(&['R', 'u', 's', 't', 'c', 'I', 'd']) {
            masked.push_str("RustcId ");
            index += "RustcId".len();
            while characters
                .get(index)
                .is_some_and(|character| character.is_whitespace())
            {
                index += 1;
            }
            while characters
                .get(index)
                .is_some_and(|character| character.is_ascii_digit())
            {
                index += 1;
            }
            masked.push_str("<id>");
            continue;
        }
        masked.push(characters[index]);
        index += 1;
    }
    masked
}

fn balanced_segment(text: &str, start: usize) -> Option<&str> {
    let mut depth = 0_u32;
    let mut quoted = false;
    let mut escaped = false;
    for (offset, character) in text[start..].char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                quoted = false;
            }
            continue;
        }
        match character {
            '"' => quoted = true,
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(&text[start..start + offset + character.len_utf8()]);
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn vir_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for character in text.chars() {
        if character.is_whitespace() || character == '(' || character == ')' {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            if !character.is_whitespace() {
                tokens.push(character.to_string());
            }
        } else {
            current.push(character);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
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
    first_change: Option<String>,
}

#[derive(Debug, Serialize)]
struct ChurnReport {
    schema: u32,
    outcome: Outcome,
    producer: String,
    before_version: String,
    after_version: String,
    before_blake3: String,
    after_blake3: String,
    sources: Vec<ChurnEntry>,
    unstable: Vec<String>,
}

/// Name each absent binary in one detail, so an unavailable report is never bare.
fn absent_detail(errors: &[String]) -> String {
    errors
        .iter()
        .map(|error| super::sentence(error.trim_end_matches('.').trim_end().to_owned()))
        .collect::<Vec<_>>()
        .join(" ")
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
            let errors = [
                ("before", before.is_err(), before_charon),
                ("after", after.is_err(), after_charon),
            ]
            .into_iter()
            .filter(|(_, failed, _)| *failed)
            .map(|(stage, _, path)| {
                format!(
                    "The {stage} Charon binary is absent or not a file at {}",
                    path.display()
                )
            })
            .collect::<Vec<_>>();
            session.finish(
                &serde_json::json!({
                    "schema": SCHEMA,
                    "outcome": Outcome::Unavailable,
                    "detail": absent_detail(&errors),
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
        supported_charon(&before_version),
        "The before Charon version {before_version:?} is not supported"
    );
    ensure!(
        supported_charon(&after_version),
        "The after Charon version {after_version:?} is not supported"
    );
    let before_hash = hash_file(&before_binary)?;
    let after_hash = hash_file(&after_binary)?;
    churn_corpus(
        session,
        corpus,
        "charon-llbc",
        &before_version,
        &after_version,
        &before_hash,
        &after_hash,
        |session, after, source, bytes, work, label| {
            let (binary, version) = if after {
                (&after_binary, &after_version)
            } else {
                (&before_binary, &before_version)
            };
            charon_snapshot(
                session, binary, version, source, bytes, work, label, crate_name,
            )
        },
    )
}

fn churn_verus(
    session: &mut Session,
    corpus: &Path,
    before_verus: &Path,
    after_verus: &Path,
    stage: VirStage,
    vstd: bool,
) -> Result<bool> {
    let binaries = [
        super::tools::locate(Some(before_verus), "verus"),
        super::tools::locate(Some(after_verus), "verus"),
    ];
    let (before_binary, after_binary) = match binaries {
        [Ok(before), Ok(after)] => (before, after),
        [before, after] => {
            let errors = [
                ("before", before.is_err(), before_verus),
                ("after", after.is_err(), after_verus),
            ]
            .into_iter()
            .filter(|(_, failed, _)| *failed)
            .map(|(stage, _, path)| {
                format!(
                    "The {stage} Verus binary is absent or not a file at {}",
                    path.display()
                )
            })
            .collect::<Vec<_>>();
            session.finish(
                &serde_json::json!({
                    "schema": SCHEMA,
                    "outcome": Outcome::Unavailable,
                    "detail": absent_detail(&errors),
                    "errors": errors,
                }),
                false,
            )?;
            return Ok(false);
        }
    };
    let before_version = parse_verus_version(
        "before",
        &super::tools::version(session, "verus-before", &before_binary)?,
    )?;
    let after_version = parse_verus_version(
        "after",
        &super::tools::version(session, "verus-after", &after_binary)?,
    )?;
    ensure!(
        before_version.starts_with("0."),
        "The before Verus version {before_version:?} is not supported"
    );
    ensure!(
        after_version.starts_with("0."),
        "The after Verus version {after_version:?} is not supported"
    );
    let before_hash = hash_file(&before_binary)?;
    let after_hash = hash_file(&after_binary)?;
    churn_corpus(
        session,
        corpus,
        &format!("verus-vir-{}", vir_stage_name(stage)),
        &before_version,
        &after_version,
        &before_hash,
        &after_hash,
        |session, after, source, bytes, work, label| {
            let (binary, version) = if after {
                (&after_binary, &after_version)
            } else {
                (&before_binary, &before_version)
            };
            verus_snapshot(
                session, binary, version, source, bytes, work, label, stage, vstd,
            )
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn churn_corpus<F>(
    session: &mut Session,
    corpus: &Path,
    producer: &str,
    before_version: &str,
    after_version: &str,
    before_hash: &str,
    after_hash: &str,
    mut produce: F,
) -> Result<bool>
where
    F: FnMut(&mut Session, bool, &Path, &[u8], &Path, &str) -> Result<Snapshot>,
{
    let mut sources = fs::read_dir(corpus)
        .with_context(|| format!("Cannot read the corpus at {}", corpus.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    sources.retain(|path| path.extension().is_some_and(|extension| extension == "rs"));
    sources.sort();
    ensure!(!sources.is_empty(), "The churn corpus has no Rust sources");
    let mut entries = Vec::with_capacity(sources.len());
    let mut unstable = std::collections::BTreeSet::new();
    for (index, source) in sources.iter().enumerate() {
        let bytes = fs::read(source)
            .with_context(|| format!("Cannot read the churn source at {}", source.display()))?;
        ensure!(!bytes.is_empty(), "A churn source is empty");
        let mut snapshots = Vec::with_capacity(2);
        for (position, after) in [false, true].into_iter().enumerate() {
            let variant = if after { "after" } else { "before" };
            let work = session
                .root
                .join("churn")
                .join(format!("{index:04}-{variant}"));
            snapshots.push(produce(
                session,
                after,
                source,
                &bytes,
                &work,
                &format!("churn-{index:04}-{position}"),
            )?);
        }
        let report = compare(&snapshots[0], &snapshots[1]);
        unstable.extend(report.added.iter().cloned());
        unstable.extend(report.removed.iter().cloned());
        unstable.extend(report.changed.iter().map(|item| item.function.clone()));
        let first_change = report.changed.first().and_then(|item| {
            item.first_change
                .as_ref()
                .map(|(line, before, after)| format!("{line}: {before} -> {after}"))
        });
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
            first_change,
        });
    }
    session.write(
        "churn.json",
        &ChurnReport {
            schema: SCHEMA,
            outcome: Outcome::Pass,
            producer: producer.to_owned(),
            before_version: before_version.to_owned(),
            after_version: after_version.to_owned(),
            before_blake3: before_hash.to_owned(),
            after_blake3: after_hash.to_owned(),
            sources: entries,
            unstable: unstable.into_iter().collect(),
        },
    )?;
    session.finish(
        &serde_json::json!({
            "schema": SCHEMA,
            "outcome": Outcome::Pass,
            "churn": "churn.json",
            "producer": producer,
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
            "detail": diff_detail(
                report.identical,
                report.added.len(),
                report.removed.len(),
                report.changed.len()
            ),
        }),
        true,
    )
}

fn read_snapshot(path: &Path) -> Result<Snapshot> {
    ensure!(
        !path.is_dir(),
        "The snapshot path {} is a directory, and the snapshot is the snapshot.json file inside it",
        path.display()
    );
    let bytes =
        fs::read(path).with_context(|| format!("Cannot read the snapshot at {}", path.display()))?;
    let snapshot: Snapshot = serde_json::from_slice(&bytes)
        .with_context(|| format!("Cannot parse the snapshot at {}", path.display()))?;
    ensure!(
        snapshot.schema == SCHEMA,
        "The snapshot schema {} at {} is not supported",
        snapshot.schema,
        path.display()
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

    /// A capture names its functions, and a diff names its agreement or counts.
    #[test]
    fn a_snapshot_report_names_its_counts() {
        let one = capture_detail("mir", 1, Path::new("/tmp/tiny.rs"));
        assert!(one.contains("1 function"), "{one}");
        assert!(one.contains("/tmp/tiny.rs"), "{one}");
        assert!(one.ends_with('.'), "{one}");
        let many = capture_detail("charon", 3, Path::new("/tmp/tiny.rs"));
        assert!(many.contains("3 functions"), "{many}");
        assert!(diff_detail(true, 0, 0, 0).ends_with('.'));
        let changed = diff_detail(false, 1, 2, 3);
        assert!(changed.contains("1 added"), "{changed}");
        assert!(changed.contains("2 removed"), "{changed}");
        assert!(changed.contains("3 changed"), "{changed}");
        assert!(!changed.ends_with(".."), "{changed}");
    }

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

    /// A stable compiler refusal is unsupported, and another error stays unverified.
    #[test]
    fn a_stable_refusal_is_marked_unsupported() {
        let stable: anyhow::Error =
            UnsupportedCompiler("The compiler did not produce MIR: nightly only".to_owned()).into();
        assert!(stable.downcast_ref::<UnsupportedCompiler>().is_some());
        let other: anyhow::Error =
            anyhow::anyhow!("The MIR output holds no functions for source.rs");
        assert!(other.downcast_ref::<UnsupportedCompiler>().is_none());
        assert_eq!(
            stable.to_string(),
            "The compiler did not produce MIR: nightly only"
        );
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

    /// A diff detail names only the counts that changed.
    #[test]
    fn a_diff_detail_names_only_the_changed_counts() {
        assert_eq!(
            diff_detail(true, 0, 0, 0),
            "The two snapshots agree on every function."
        );
        assert_eq!(diff_detail(false, 0, 0, 1), "The snapshots differ: 1 changed.");
        assert_eq!(
            diff_detail(false, 1, 0, 1),
            "The snapshots differ: 1 added and 1 changed."
        );
        assert_eq!(
            diff_detail(false, 1, 1, 1),
            "The snapshots differ: 1 added, 1 removed and 1 changed."
        );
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

    #[test]
    fn vir_functions_read_name_signature_and_body() {
        let vir = "(@ \"/tmp/a.rs:1:1: 1:9 (#0)\" (Function :name (Fun :path probe::f) :params () :body (@ \"/tmp/a.rs:2:1: 2:5 (#0)\" (> Block () (VarIdent \"x\" (VarIdentDisambiguate RustcId 4)))) :extra ())\n(module_id probe::)";
        let functions = vir_functions(vir).expect("valid VIR");
        assert_eq!(functions.len(), 1);
        assert!(
            functions["probe::f"]
                .signature
                .contains(":name (Fun :path probe::f)")
        );
        assert!(
            functions["probe::f"]
                .body
                .contains(&"\"<span>\"".to_owned())
        );
        assert!(functions["probe::f"].body.contains(&"<id>".to_owned()));
        assert!(!functions["probe::f"].body.contains(&"4".to_owned()));
    }

    #[test]
    fn vir_stage_files_are_distinguished() {
        assert!(stage_matches(Path::new("crate.vir"), VirStage::Vir));
        assert!(stage_matches(
            Path::new("crate-simple.vir"),
            VirStage::Simple
        ));
        assert!(stage_matches(Path::new("crate-poly.vir"), VirStage::Poly));
        assert!(stage_matches(Path::new("crate-sst.vir"), VirStage::Sst));
        assert!(!stage_matches(Path::new("crate-simple.vir"), VirStage::Vir));
    }

    #[test]
    fn verus_version_lines_are_parsed() {
        let raw = "Verus | Version: 0.2026.07.12.0b42f4c | Profile: release";
        assert_eq!(
            parse_verus_version("probed", raw).expect("version"),
            "0.2026.07.12.0b42f4c"
        );
        assert!(parse_verus_version("probed", "Verus").is_err());
    }
}
