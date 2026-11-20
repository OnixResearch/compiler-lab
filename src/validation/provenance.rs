//! Per-function provenance across proof and executable front ends.
//!
//! A record stores one fingerprint per function and one layer. Attribution
//! compares two records. It names the first observation that changed.

use super::snapshots::{self, FunctionSnapshot, VirStage};
use super::{CommonOptions, Outcome, Session, process_passed, sentence, tools};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SCHEMA: u32 = 1;

/// Verus VIR producer fields that carry no function semantics.
const METADATA_FIELDS: &[&str] = &[
    ":async_ret",
    ":atomic_update",
    ":ens_has_return",
    ":extra_dependencies",
    ":hidden",
    ":impls_cannot_extend_spec",
    ":is_drop",
    ":inner_ret",
    ":outer_ret",
    ":ret",
    ":unwind_spec",
    ":exec_assume_termination",
];

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(subcommand)]
    pub action: Action,
}

#[derive(Subcommand, Debug, Clone)]
pub enum Action {
    /// Record VIR and LLBC fingerprints for one corpus.
    Records {
        #[arg(long)]
        corpus: PathBuf,
        /// Verus binary. The command searches PATH when this option is absent.
        #[arg(long)]
        verus: Option<PathBuf>,
        /// Charon binary. The command searches PATH when this option is absent.
        #[arg(long)]
        charon: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = StageChoice::Vir)]
        stage: StageChoice,
        /// Use the Verus standard library.
        #[arg(long)]
        vstd: bool,
        #[arg(long, default_value_t = 64, value_parser = clap::value_parser!(u32).range(1..=1024))]
        limit: u32,
        /// Verus-spec-check project for mutation coverage.
        #[arg(long)]
        spec_project: Option<PathBuf>,
        /// Cargo binary.
        #[arg(long, default_value = "cargo")]
        cargo: String,
        /// Shared Cargo target directory for the mutation harness.
        #[arg(long)]
        mutation_target_dir: Option<PathBuf>,
    },
    /// Compare two toolchain cells and attribute each changed function.
    Attrib {
        #[arg(long)]
        corpus: PathBuf,
        /// Second corpus. The command uses the first corpus when this option is absent.
        #[arg(long)]
        after_corpus: Option<PathBuf>,
        #[arg(long)]
        before_verus: PathBuf,
        #[arg(long)]
        after_verus: PathBuf,
        #[arg(long)]
        before_charon: PathBuf,
        #[arg(long)]
        after_charon: PathBuf,
        #[arg(long, value_enum, default_value_t = StageChoice::Vir)]
        stage: StageChoice,
        /// Use the Verus standard library.
        #[arg(long)]
        vstd: bool,
        #[arg(long, default_value_t = 64, value_parser = clap::value_parser!(u32).range(1..=1024))]
        limit: u32,
        /// Verus-spec-check project for the before mutation coverage.
        #[arg(long)]
        before_spec_project: Option<PathBuf>,
        /// Verus-spec-check project for the after mutation coverage.
        #[arg(long)]
        after_spec_project: Option<PathBuf>,
        /// Cargo binary.
        #[arg(long, default_value = "cargo")]
        cargo: String,
        /// Shared Cargo target directory for the mutation harness.
        #[arg(long)]
        mutation_target_dir: Option<PathBuf>,
    },
}

#[derive(clap::ValueEnum, Debug, Clone, Copy)]
pub enum StageChoice {
    Vir,
    Simple,
    Poly,
    Sst,
}

impl StageChoice {
    fn stage(self) -> VirStage {
        match self {
            StageChoice::Vir => VirStage::Vir,
            StageChoice::Simple => VirStage::Simple,
            StageChoice::Poly => VirStage::Poly,
            StageChoice::Sst => VirStage::Sst,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    producer: String,
    version: String,
    blake3: String,
    #[serde(default)]
    signature: Vec<String>,
    #[serde(default)]
    body: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FunctionRecord {
    layers: BTreeMap<String, Layer>,
    #[serde(default)]
    mutation: Option<MutationScore>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct MutationScore {
    killed: u64,
    total: u64,
    surviving: u64,
    percent: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordSource {
    source: String,
    source_blake3: String,
    functions: BTreeMap<String, FunctionRecord>,
    errors: BTreeMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: u32,
    label: String,
    observations: Observations,
    sources: Vec<RecordSource>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Observations {
    verdicts: Observation,
    mutation: Observation,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Observation {
    outcome: String,
    detail: String,
}

impl Observations {
    fn absent() -> Self {
        Self {
            verdicts: Observation {
                outcome: "unavailable".to_owned(),
                detail: "No cross-verifier adapter ran for this record".to_owned(),
            },
            mutation: Observation {
                outcome: "unavailable".to_owned(),
                detail: "No mutation harness ran for this record".to_owned(),
            },
        }
    }
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write(
        "request.json",
        &serde_json::json!({
            "out": options.common.out,
            "toolchain": options.common.toolchain,
            "action": format!("{:?}", options.action),
            "timeout_ms": options.common.timeout_ms,
        }),
    )?;
    match options.action {
        Action::Records {
            corpus,
            verus,
            charon,
            stage,
            vstd,
            limit,
            spec_project,
            cargo,
            mutation_target_dir,
        } => records(
            &mut session,
            &corpus,
            verus.as_deref(),
            charon.as_deref(),
            stage.stage(),
            vstd,
            limit,
            "record",
            "provenance.json",
            spec_project.as_deref(),
            &cargo,
            mutation_target_dir.as_deref(),
        ),
        Action::Attrib {
            corpus,
            after_corpus,
            before_verus,
            after_verus,
            before_charon,
            after_charon,
            stage,
            vstd,
            limit,
            before_spec_project,
            after_spec_project,
            cargo,
            mutation_target_dir,
        } => attrib(
            &mut session,
            &corpus,
            after_corpus.as_deref().unwrap_or(&corpus),
            &before_verus,
            &after_verus,
            &before_charon,
            &after_charon,
            stage.stage(),
            vstd,
            limit,
            before_spec_project.as_deref(),
            after_spec_project.as_deref(),
            &cargo,
            mutation_target_dir.as_deref(),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn records(
    session: &mut Session,
    corpus: &Path,
    verus: Option<&Path>,
    charon: Option<&Path>,
    stage: VirStage,
    vstd: bool,
    limit: u32,
    label: &str,
    file: &str,
    spec_project: Option<&Path>,
    cargo: &str,
    mutation_target_dir: Option<&Path>,
) -> Result<bool> {
    let resolved = (|| -> Result<(std::path::PathBuf, std::path::PathBuf, String, String)> {
        let verus = tools::locate(verus, "verus").context("Cannot locate the Verus tool")?;
        let charon = tools::locate(charon, "charon").context("Cannot locate the Charon tool")?;
        let verus_version =
            snapshots::parse_verus_version("probed", &tools::version(session, "verus", &verus)?)?;
        let charon_version = tools::version(session, "charon", &charon)?;
        Ok((verus, charon, verus_version, charon_version))
    })();
    let (verus, charon, verus_version, charon_version) = match resolved {
        Ok(tools) => tools,
        Err(error) => {
            session.finish(
                &serde_json::json!({
                    "schema": SCHEMA,
                    "outcome": Outcome::Unavailable,
                    "detail": sentence(format!("{error:#}")),
                }),
                false,
            )?;
            return Ok(false);
        }
    };
    ensure!(
        snapshots::supported_charon(&charon_version),
        "The Charon version {} is not supported",
        charon_version
    );
    let mut paths = Vec::new();
    super::ecosystem::collect_sources(corpus, &mut paths)?;
    paths.sort();
    paths.truncate(limit as usize);
    ensure!(
        !paths.is_empty(),
        "The provenance corpus has no Rust sources"
    );
    let mut sources = Vec::with_capacity(paths.len());
    let mut function_count = 0;
    for (index, path) in paths.iter().enumerate() {
        let bytes = fs::read(path).with_context(|| format!("Read {}", path.display()))?;
        let mut errors = BTreeMap::new();
        let mut layers = BTreeMap::new();
        let verus_work = session.root.join(format!("work/{index:04}/verus"));
        match snapshots::verus_snapshot(
            session,
            &verus,
            &verus_version,
            path,
            &bytes,
            &verus_work,
            &format!("provenance-verus-{index:04}"),
            stage,
            vstd,
        ) {
            Ok(snapshot) => {
                layers.insert("vir".to_owned(), snapshot);
            }
            Err(error) => {
                errors.insert("vir".to_owned(), error.to_string());
            }
        }
        let charon_work = session.root.join(format!("work/{index:04}/charon"));
        match snapshots::charon_snapshot(
            session,
            &charon,
            &charon_version,
            path,
            &bytes,
            &charon_work,
            &format!("provenance-charon-{index:04}"),
            None,
        ) {
            Ok(snapshot) => {
                layers.insert("llbc".to_owned(), snapshot);
            }
            Err(error) => {
                errors.insert("llbc".to_owned(), error.to_string());
            }
        }
        ensure!(
            !layers.is_empty(),
            "Neither front end accepted {}: {:?}",
            path.display(),
            errors
        );
        let mut functions = BTreeMap::new();
        for (layer, snapshot) in &layers {
            for (path, function) in &snapshot.functions {
                let fingerprint = fingerprint(function)?;
                functions
                    .entry(path.clone())
                    .or_insert_with(|| FunctionRecord {
                        layers: BTreeMap::new(),
                        mutation: None,
                    })
                    .layers
                    .insert(
                        layer.clone(),
                        Layer {
                            producer: snapshot.producer.kind.clone(),
                            version: snapshot.producer.version.clone(),
                            blake3: fingerprint,
                            signature: snapshots::vir_tokens(&function.signature),
                            body: function.body.clone(),
                        },
                    );
            }
        }
        function_count += functions.len();
        let relative = path
            .strip_prefix(corpus)
            .unwrap_or(path)
            .display()
            .to_string();
        sources.push(RecordSource {
            source: relative,
            source_blake3: blake3::hash(&bytes).to_hex().to_string(),
            functions,
            errors,
        });
    }
    let mut observations = Observations::absent();
    let mut passed = true;
    if let Some(project) = spec_project {
        match mutation_scores(session, project, cargo, mutation_target_dir) {
            Ok((scores, overall)) => {
                for source in &mut sources {
                    for (function, record) in &mut source.functions {
                        let name = function.rsplit("::").next().unwrap_or(function);
                        record.mutation = scores.get(name).cloned();
                    }
                }
                observations.mutation = Observation {
                    outcome: "available".to_owned(),
                    detail: overall,
                };
            }
            Err(error) => {
                observations.mutation = Observation {
                    outcome: "fail".to_owned(),
                    detail: sentence(format!("{error:#}")),
                };
                passed = false;
            }
        }
    }
    let record = Record {
        schema: SCHEMA,
        label: label.to_owned(),
        observations,
        sources,
    };
    session.write(file, &record)?;
    session.finish(
        &serde_json::json!({
            "schema": SCHEMA,
            "outcome": Outcome::Pass,
            "record": file,
            "source_count": record.sources.len(),
            "function_count": function_count,
            "verus_version": verus_version,
            "charon_version": charon_version,
            "observations": record.observations,
        }),
        passed,
    )
}

#[allow(clippy::too_many_arguments)]
fn attrib(
    session: &mut Session,
    corpus: &Path,
    after_corpus: &Path,
    before_verus: &Path,
    after_verus: &Path,
    before_charon: &Path,
    after_charon: &Path,
    stage: VirStage,
    vstd: bool,
    limit: u32,
    before_spec_project: Option<&Path>,
    after_spec_project: Option<&Path>,
    cargo: &str,
    mutation_target_dir: Option<&Path>,
) -> Result<bool> {
    for (verus, charon) in [(before_verus, before_charon), (after_verus, after_charon)] {
        let probe = (|| -> Result<()> {
            let verus = tools::locate(Some(verus), "verus").context("Cannot locate the Verus tool")?;
            let charon = tools::locate(Some(charon), "charon").context("Cannot locate the Charon tool")?;
            tools::version(session, "verus", &verus)?;
            tools::version(session, "charon", &charon)?;
            Ok(())
        })();
        if let Err(error) = probe {
            session.finish(
                &serde_json::json!({
                    "schema": SCHEMA,
                    "outcome": Outcome::Unavailable,
                    "detail": sentence(format!("{error:#}")),
                }),
                false,
            )?;
            return Ok(false);
        }
    }
    let before = build_record(
        session,
        corpus,
        before_verus,
        before_charon,
        stage,
        vstd,
        limit,
        "before",
        "before.json",
        before_spec_project,
        cargo,
        mutation_target_dir,
    )?;
    let after = build_record(
        session,
        after_corpus,
        after_verus,
        after_charon,
        stage,
        vstd,
        limit,
        "after",
        "after.json",
        after_spec_project,
        cargo,
        mutation_target_dir,
    )?;
    let report = compare(&before, &after)?;
    session.write("attribution.json", &report)?;
    fs::write(
        session.root.join("attribution.md"),
        render_markdown(&report),
    )
    .context("Write the attribution summary")?;
    session.finish(
        &serde_json::json!({
            "schema": SCHEMA,
            "outcome": Outcome::Pass,
            "attribution": "attribution.json",
            "summary": report.summary,
            "before_verus": before.label,
            "after_verus": after.label,
        }),
        true,
    )
}

fn mutation_scores(
    session: &mut Session,
    project: &Path,
    cargo: &str,
    target_dir: Option<&Path>,
) -> Result<(BTreeMap<String, MutationScore>, String)> {
    ensure!(
        project.join("Cargo.toml").is_file(),
        "The spec project has no manifest at {}",
        project.join("Cargo.toml").display()
    );
    let cargo = tools::locate(None, cargo).context("Cannot locate Cargo")?;
    let mut command = Command::new(cargo);
    command
        .current_dir(project)
        .args(["test", "--", "--nocapture"]);
    if let Some(target_dir) = target_dir {
        command.env("CARGO_TARGET_DIR", target_dir);
    }
    let output = session.run("mutation-coverage", &mut command)?;
    ensure!(
        process_passed(&output),
        "The mutation harness failed: {}",
        first_line(&output.stderr)
    );
    let text = format!("{}\n{}", output.stdout, output.stderr);
    parse_mutation_report(&text)
}

fn parse_mutation_report(text: &str) -> Result<(BTreeMap<String, MutationScore>, String)> {
    let mut scores = BTreeMap::new();
    let mut overall = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with("overall:") {
            overall = Some(line.to_owned());
            continue;
        }
        if !line.contains("ensures clause kills") {
            continue;
        }
        let tokens = line.split_whitespace().collect::<Vec<_>>();
        let Some(name) = tokens.first() else {
            continue;
        };
        let ratio = tokens
            .iter()
            .find(|token| token.contains('/') && !token.contains('%'))
            .context("The mutation line has no ratio")?;
        let (killed, total) = ratio
            .split_once('/')
            .context("The mutation ratio is malformed")?;
        let killed = killed.parse::<u64>().context("Parse killed mutants")?;
        let total = total.parse::<u64>().context("Parse total mutants")?;
        ensure!(total > 0, "The mutation line has no mutants");
        ensure!(killed <= total, "The mutation ratio exceeds one");
        let percent = killed
            .checked_mul(100)
            .context("The mutation percent is too large")?
            / total;
        scores.insert(
            (*name).to_owned(),
            MutationScore {
                killed,
                total,
                surviving: total - killed,
                percent,
            },
        );
    }
    ensure!(
        !scores.is_empty(),
        "The mutation harness reported no functions"
    );
    let count = scores.len();
    Ok((
        scores,
        overall.unwrap_or_else(|| format!("{count} functions scored")),
    ))
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no output")
        .to_owned()
}

#[allow(clippy::too_many_arguments)]
fn build_record(
    session: &mut Session,
    corpus: &Path,
    verus: &Path,
    charon: &Path,
    stage: VirStage,
    vstd: bool,
    limit: u32,
    label: &str,
    file: &str,
    spec_project: Option<&Path>,
    cargo: &str,
    mutation_target_dir: Option<&Path>,
) -> Result<Record> {
    let passed = records(
        session,
        corpus,
        Some(verus),
        Some(charon),
        stage,
        vstd,
        limit,
        label,
        file,
        spec_project,
        cargo,
        mutation_target_dir,
    )?;
    ensure!(passed, "The provenance record failed");
    let raw = fs::read(session.root.join(file)).context("Read the provenance record")?;
    let mut record: Record =
        serde_json::from_slice(&raw).context("Decode the provenance record")?;
    record.label = format!(
        "{label}: verus={} charon={}",
        version_summary(&record, "vir"),
        version_summary(&record, "llbc")
    );
    Ok(record)
}

fn version_summary(record: &Record, layer: &str) -> String {
    record
        .sources
        .iter()
        .flat_map(|source| source.functions.values())
        .filter_map(|function| function.layers.get(layer))
        .map(|layer| layer.version.clone())
        .next()
        .unwrap_or_else(|| "unavailable".to_owned())
}

fn fingerprint(function: &FunctionSnapshot) -> Result<String> {
    let mut joined = String::new();
    let signature = snapshots::vir_tokens(&function.signature);
    for token in semantic_body(&signature)
        .into_iter()
        .chain(semantic_body(&function.body))
    {
        joined.push('\u{1f}');
        joined.push_str(&token);
    }
    Ok(blake3::hash(joined.as_bytes()).to_hex().to_string())
}

fn semantic_body(body: &[String]) -> Vec<String> {
    let mut tokens = Vec::with_capacity(body.len());
    let mut index = 0;
    while index < body.len() {
        if METADATA_FIELDS.contains(&body[index].as_str()) {
            index += 1;
            if body.get(index).is_some_and(|token| token == "(") {
                index = skip_value(body, index);
            } else {
                index += 1;
            }
            continue;
        }
        tokens.push(body[index].clone());
        index += 1;
    }
    tokens
}

fn skip_value(body: &[String], start: usize) -> usize {
    let mut depth = 0_u32;
    for (offset, token) in body[start..].iter().enumerate() {
        match token.as_str() {
            "(" => depth += 1,
            ")" => {
                depth -= 1;
                if depth == 0 {
                    return start + offset + 1;
                }
            }
            _ => {}
        }
    }
    body.len()
}

#[derive(Debug, Serialize)]
struct AttributionReport {
    schema: u32,
    before: String,
    after: String,
    observations: Observations,
    summary: Summary,
    functions: Vec<Attribution>,
}

#[derive(Debug, Serialize, Default)]
struct Summary {
    sources: usize,
    functions: usize,
    unchanged: usize,
    changed: usize,
    added: usize,
    removed: usize,
    source_only: usize,
    proof_front_end: usize,
    executable_front_end: usize,
    both_front_ends: usize,
    source_and_front_end: usize,
    producer_nondeterminism: usize,
    guarded_drift: usize,
    blind_spot: usize,
}

#[derive(Debug, Serialize)]
struct Attribution {
    source: String,
    function: String,
    change: String,
    changed_layers: Vec<String>,
    first_change: Option<String>,
    mutation: Option<MutationScore>,
    observation: Option<String>,
    before_layers: Vec<LayerView>,
    after_layers: Vec<LayerView>,
}

#[derive(Debug, Serialize)]
struct LayerView {
    layer: String,
    producer: String,
    version: String,
    blake3: String,
}

fn compare(before: &Record, after: &Record) -> Result<AttributionReport> {
    let before_sources = before
        .sources
        .iter()
        .map(|source| (source.source.as_str(), source))
        .collect::<BTreeMap<_, _>>();
    let after_sources = after
        .sources
        .iter()
        .map(|source| (source.source.as_str(), source))
        .collect::<BTreeMap<_, _>>();
    let mut summary = Summary {
        sources: before_sources.len(),
        ..Summary::default()
    };
    let mut attributions = Vec::new();
    for (source, before_source) in &before_sources {
        let after_source = after_sources
            .get(source)
            .with_context(|| format!("The after record has no source {source}"))?;
        let source_changed = before_source.source_blake3 != after_source.source_blake3;
        let paths = before_source
            .functions
            .keys()
            .chain(after_source.functions.keys())
            .cloned()
            .collect::<BTreeSet<_>>();
        summary.functions += paths.len();
        for path in paths {
            match (
                before_source.functions.get(&path),
                after_source.functions.get(&path),
            ) {
                (Some(before_function), Some(after_function)) => {
                    let changed_layers = changed_layers(before_function, after_function);
                    if changed_layers.is_empty() {
                        if source_changed {
                            summary.source_only += 1;
                            summary.changed += 1;
                            let entry = attribution(
                                source,
                                &path,
                                "source",
                                &[],
                                before_function,
                                after_function,
                            );
                            record_observation(&mut summary, &entry);
                            attributions.push(entry);
                        } else {
                            summary.unchanged += 1;
                        }
                        continue;
                    }
                    let change = classify(source_changed, &changed_layers);
                    match change {
                        "proof-front-end" => summary.proof_front_end += 1,
                        "executable-front-end" => summary.executable_front_end += 1,
                        "both-front-ends" => summary.both_front_ends += 1,
                        "source-and-front-end" => summary.source_and_front_end += 1,
                        "producer-nondeterminism" => summary.producer_nondeterminism += 1,
                        _ => {}
                    }
                    summary.changed += 1;
                    let entry = attribution(
                        source,
                        &path,
                        change,
                        &changed_layers,
                        before_function,
                        after_function,
                    );
                    record_observation(&mut summary, &entry);
                    attributions.push(entry);
                }
                (None, Some(after_function)) => {
                    summary.added += 1;
                    attributions.push(attribution(
                        source,
                        &path,
                        "added",
                        &[],
                        &FunctionRecord {
                            layers: BTreeMap::new(),
                            mutation: None,
                        },
                        after_function,
                    ));
                }
                (Some(before_function), None) => {
                    summary.removed += 1;
                    attributions.push(attribution(
                        source,
                        &path,
                        "removed",
                        &[],
                        before_function,
                        &FunctionRecord {
                            layers: BTreeMap::new(),
                            mutation: None,
                        },
                    ));
                }
                (None, None) => {}
            }
        }
    }
    Ok(AttributionReport {
        schema: SCHEMA,
        before: before.label.clone(),
        after: after.label.clone(),
        observations: after.observations.clone(),
        summary,
        functions: attributions,
    })
}

fn record_observation(summary: &mut Summary, entry: &Attribution) {
    match entry.observation.as_deref() {
        Some("guarded-drift") => summary.guarded_drift += 1,
        Some("blind-spot") => summary.blind_spot += 1,
        _ => {}
    }
}

fn changed_layers(before: &FunctionRecord, after: &FunctionRecord) -> Vec<String> {
    before
        .layers
        .keys()
        .chain(after.layers.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|layer| {
            before.layers.get(layer).map(|layer| &layer.blake3)
                != after.layers.get(layer).map(|layer| &layer.blake3)
        })
        .collect()
}

fn classify(source_changed: bool, changed: &[String]) -> &'static str {
    if source_changed {
        return if changed.is_empty() {
            "source"
        } else {
            "source-and-front-end"
        };
    }
    match changed {
        [layer] if layer == "vir" => "proof-front-end",
        [layer] if layer == "llbc" => "executable-front-end",
        _ => "both-front-ends",
    }
}

fn attribution(
    source: &str,
    function: &str,
    change: &str,
    changed_layers: &[String],
    before: &FunctionRecord,
    after: &FunctionRecord,
) -> Attribution {
    let first_change = changed_layers
        .first()
        .and_then(|layer| first_change(layer, before, after));
    Attribution {
        source: source.to_owned(),
        function: function.to_owned(),
        change: change.to_owned(),
        changed_layers: changed_layers.to_vec(),
        first_change,
        mutation: after.mutation.clone(),
        observation: after.mutation.as_ref().map(|score| {
            if score.surviving == 0 {
                "guarded-drift".to_owned()
            } else {
                "blind-spot".to_owned()
            }
        }),
        before_layers: layer_views(before),
        after_layers: layer_views(after),
    }
}

fn first_change(layer: &str, before: &FunctionRecord, after: &FunctionRecord) -> Option<String> {
    let before_layer = before.layers.get(layer)?;
    let after_layer = after.layers.get(layer)?;
    let before = semantic_body(&before_layer.signature)
        .into_iter()
        .chain(semantic_body(&before_layer.body))
        .collect::<Vec<_>>();
    let after = semantic_body(&after_layer.signature)
        .into_iter()
        .chain(semantic_body(&after_layer.body))
        .collect::<Vec<_>>();
    let shared = before.len().min(after.len());
    for index in 0..shared {
        if before[index] != after[index] {
            return Some(format!("{}: {} -> {}", index, before[index], after[index]));
        }
    }
    if before.len() > shared {
        return Some(format!("{}: removed {}", shared, before[shared]));
    }
    if after.len() > shared {
        return Some(format!("{}: inserted {}", shared, after[shared]));
    }
    None
}

fn layer_views(function: &FunctionRecord) -> Vec<LayerView> {
    function
        .layers
        .iter()
        .map(|(layer, details)| LayerView {
            layer: layer.clone(),
            producer: details.producer.clone(),
            version: details.version.clone(),
            blake3: details.blake3.clone(),
        })
        .collect()
}

fn render_markdown(report: &AttributionReport) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "# Front-end attribution\n");
    let _ = writeln!(text, "- Before: {}", report.before);
    let _ = writeln!(text, "- After: {}\n", report.after);
    let _ = writeln!(text, "| Measure | Count |");
    let _ = writeln!(text, "| --- | --- |");
    let _ = writeln!(text, "| Sources | {} |", report.summary.sources);
    let _ = writeln!(text, "| Functions | {} |", report.summary.functions);
    let _ = writeln!(text, "| Unchanged | {} |", report.summary.unchanged);
    let _ = writeln!(text, "| Changed | {} |", report.summary.changed);
    let _ = writeln!(text, "| Added | {} |", report.summary.added);
    let _ = writeln!(text, "| Removed | {} |", report.summary.removed);
    let _ = writeln!(
        text,
        "| Proof front end | {} |",
        report.summary.proof_front_end
    );
    let _ = writeln!(
        text,
        "| Executable front end | {} |",
        report.summary.executable_front_end
    );
    let _ = writeln!(
        text,
        "| Both front ends | {} |",
        report.summary.both_front_ends
    );
    let _ = writeln!(
        text,
        "| Source and front end | {} |",
        report.summary.source_and_front_end
    );
    let _ = writeln!(
        text,
        "| Producer nondeterminism | {} |",
        report.summary.producer_nondeterminism
    );
    let _ = writeln!(text, "| Guarded drift | {} |", report.summary.guarded_drift);
    let _ = writeln!(text, "| Blind spot | {} |", report.summary.blind_spot);
    let _ = writeln!(text, "\n## Functions\n");
    let _ = writeln!(
        text,
        "| Source | Function | Change | Layers | First change | Mutation | Observation |"
    );
    let _ = writeln!(text, "| --- | --- | --- | --- | --- | --- | --- |");
    for function in &report.functions {
        let mutation = function
            .mutation
            .as_ref()
            .map(|score| format!("{}/{}", score.killed, score.total))
            .unwrap_or_else(|| "-".to_owned());
        let _ = writeln!(
            text,
            "| {} | {} | {} | {} | {} | {} | {} |",
            function.source,
            function.function,
            function.change,
            function.changed_layers.join(", "),
            function.first_change.as_deref().unwrap_or("-"),
            mutation,
            function.observation.as_deref().unwrap_or("-")
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unstartable_tool_keeps_an_unavailable_record() {
        let root = tempfile::tempdir().expect("A temporary directory");
        let binary = root.path().join("not-executable");
        std::fs::write(&binary, "not a program\n").expect("The fake binary writes");
        let out = root.path().join("out");
        let options = Options {
            common: CommonOptions {
                out: out.clone(),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 5_000,
                max_storage_mib: 2048,
                min_free_mib: 0,
                check_lifecycle: false,
            },
            action: Action::Records {
                corpus: root.path().to_path_buf(),
                verus: Some(binary.clone()),
                charon: Some(binary),
                stage: StageChoice::Vir,
                vstd: false,
                limit: 4,
                spec_project: None,
                cargo: "cargo".to_owned(),
                mutation_target_dir: None,
            },
        };
        let passed = run(options).expect("The check records its outcome");
        assert!(!passed, "A tool that cannot start is not a pass");
        let report = std::fs::read_to_string(out.join("report.json")).expect("The report reads");
        assert!(
            report.contains("\"unavailable\""),
            "The report keeps the outcome"
        );
    }

    fn layer(hash: &str) -> Layer {
        Layer {
            producer: "probe".to_owned(),
            version: "1".to_owned(),
            blake3: hash.to_owned(),
            signature: Vec::new(),
            body: Vec::new(),
        }
    }

    fn function(vir: &str, llbc: &str) -> FunctionRecord {
        FunctionRecord {
            layers: BTreeMap::from([
                ("vir".to_owned(), layer(vir)),
                ("llbc".to_owned(), layer(llbc)),
            ]),
            mutation: None,
        }
    }

    #[test]
    fn attribution_names_the_changed_front_end() {
        assert_eq!(
            changed_layers(&function("a", "b"), &function("c", "b")),
            vec!["vir"]
        );
        assert_eq!(classify(false, &["vir".to_owned()]), "proof-front-end");
        assert_eq!(
            classify(false, &["llbc".to_owned()]),
            "executable-front-end"
        );
        assert_eq!(
            classify(false, &["vir".to_owned(), "llbc".to_owned()]),
            "both-front-ends"
        );
        assert_eq!(classify(true, &["vir".to_owned()]), "source-and-front-end");
        assert_eq!(classify(true, &[]), "source");
    }

    #[test]
    fn mutation_report_names_killed_and_total() {
        let text = "mutation coverage report\n\
            strong_double ensures clause kills 5/5 body mutants (100%)\n\
            weak_double ensures clause kills 3/5 body mutants (60%)\n\
            overall: 8 / 10 (80%)\n";
        let (scores, overall) = parse_mutation_report(text).expect("parse report");
        let weak = scores.get("weak_double").expect("weak score");
        assert_eq!((weak.killed, weak.total, weak.surviving), (3, 5, 2));
        assert_eq!(overall, "overall: 8 / 10 (80%)");
    }

    #[test]
    fn producer_metadata_does_not_change_semantic_tokens() {
        let old = [
            ":params".to_owned(),
            "(".to_owned(),
            ")".to_owned(),
            ":async_ret".to_owned(),
            "None".to_owned(),
        ];
        let new = [
            ":params".to_owned(),
            "(".to_owned(),
            ")".to_owned(),
            ":hidden".to_owned(),
            "(".to_owned(),
            ")".to_owned(),
        ];
        assert_eq!(semantic_body(&old), semantic_body(&new));
        let old = [":body".to_owned(), "ReadPlace".to_owned()];
        let new = [":body".to_owned(), "Binary".to_owned()];
        assert_ne!(semantic_body(&old), semantic_body(&new));
    }

    #[test]
    fn layers_with_errors_do_not_change_fingerprints() {
        let before = function("a", "b");
        let after = function("a", "b");
        assert!(changed_layers(&before, &after).is_empty());
    }
}
