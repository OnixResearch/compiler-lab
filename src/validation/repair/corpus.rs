//! Check pinned repair artifacts through the shared acceptance gate.

use super::{
    AcceptanceOptions, Row, VerifierOptions, check_candidate, decode_statuses, prepare_context,
};
use crate::validation::repair_contract::PostconditionStyle;
use crate::validation::{Outcome, Session, safe_relative};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Args, Debug, Clone)]
pub struct Options {
    /// Fixed corpus manifest with pinned source identities.
    #[arg(long)]
    pub manifest: PathBuf,
    /// External ExVerus checkout for artifacts that cannot enter this repository.
    #[arg(long)]
    pub exverus_root: Option<PathBuf>,
    #[command(flatten)]
    pub verifier: VerifierOptions,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    name: String,
    upstream: Upstream,
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Upstream {
    repository: String,
    revision: String,
    license_note: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    task: String,
    domains: Vec<String>,
    original: Artifact,
    candidate: Artifact,
    source: Source,
    expected: Option<Expected>,
    #[serde(default)]
    postcondition_style: PostconditionStyle,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Source {
    Saved {
        record: Artifact,
        model: String,
        phase: String,
    },
    PublishedReference,
    Control {
        purpose: String,
    },
}

impl Source {
    fn external_status(&self) -> &'static str {
        match self {
            Self::Saved { .. } => "verification_pass",
            Self::PublishedReference => "published-reference",
            Self::Control { .. } => "synthetic-control",
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    root: Root,
    path: PathBuf,
    blake3: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Root {
    Corpus,
    Exverus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Expected {
    Proved,
    Unknown,
    Unsupported,
    ContractRejected,
}

impl Expected {
    fn matches(self, row: &Row) -> bool {
        let status = match self {
            Self::Proved => "proved",
            Self::Unknown => "unknown",
            Self::Unsupported => "unsupported",
            Self::ContractRejected => "contract-rejected",
        };
        row.proof_status == status && row.accepted == (self == Self::Proved)
    }
}

#[derive(Debug, Serialize)]
struct Snapshot {
    source: PathBuf,
    path: PathBuf,
    blake3: String,
}

#[derive(Debug, Serialize)]
struct Input {
    case: Case,
    candidate: PathBuf,
    snapshots: Vec<Snapshot>,
}

#[derive(Debug, Serialize)]
struct Inputs {
    manifest_blake3: String,
    name: String,
    upstream: Upstream,
    originals: PathBuf,
    cases: Vec<Input>,
}

#[derive(Debug, Default, Serialize)]
struct Counts {
    checked: usize,
    accepted: usize,
    unknown: usize,
    unsupported: usize,
    contract_rejected: usize,
    checker_errors: usize,
}

impl Counts {
    fn observe(&mut self, row: &Row) {
        self.checked += 1;
        match row.proof_status.as_str() {
            "proved" if row.accepted => self.accepted += 1,
            "unknown" if !row.accepted => self.unknown += 1,
            "unsupported" if !row.accepted => self.unsupported += 1,
            "contract-rejected" if !row.accepted => self.contract_rejected += 1,
            _ => self.checker_errors += 1,
        }
    }
}

#[derive(Debug, Default, Serialize)]
struct Summary {
    saved_candidates: Counts,
    published_references: Counts,
    controls: Counts,
    expectations_checked: usize,
    expectations_failed: usize,
}

impl Summary {
    fn observe(&mut self, case: &Case, row: &Row) -> Option<bool> {
        match &case.source {
            Source::Saved { .. } => self.saved_candidates.observe(row),
            Source::PublishedReference => self.published_references.observe(row),
            Source::Control { .. } => self.controls.observe(row),
        }
        case.expected.map(|expected| {
            self.expectations_checked += 1;
            let matched = expected.matches(row);
            self.expectations_failed += usize::from(!matched);
            matched
        })
    }

    fn passed(&self) -> bool {
        self.expectations_failed == 0
            && self.saved_candidates.checker_errors == 0
            && self.published_references.checker_errors == 0
            && self.controls.checker_errors == 0
    }
}

#[derive(Serialize)]
struct CaseResult<'a> {
    input: &'a Case,
    expectation_met: Option<bool>,
    check: Row,
}

#[derive(Serialize)]
struct Report<'a> {
    schema: u32,
    runner: &'static str,
    scope: &'static str,
    outcome: Outcome,
    corpus: &'a str,
    manifest_blake3: &'a str,
    checker_blake3: &'a str,
    originals_manifest_blake3: &'a str,
    summary: Summary,
    cases: Vec<CaseResult<'a>>,
}

pub(super) fn run(session: &mut Session, options: Options) -> Result<bool> {
    let inputs = load(session, &options.manifest, options.exverus_root.as_deref())?;
    session.write("corpus.json", &inputs)?;
    if let Err(error) = options.verifier.validate() {
        return session.finish(
            &serde_json::json!({
                "schema": 1,
                "runner": "repair-corpus-baseline",
                "outcome": Outcome::Unavailable,
                "corpus": inputs.name,
                "detail": error,
            }),
            false,
        );
    }
    let acceptance = AcceptanceOptions {
        verifier: options.verifier,
        originals: inputs.originals.clone(),
        allow_implementation_repair: false,
        semantic_policy: None,
        semantic: None,
    };
    let context = prepare_context(session, &acceptance, None)?;
    let mut summary = Summary::default();
    let mut cases = Vec::with_capacity(inputs.cases.len());
    for (index, input) in inputs.cases.iter().enumerate() {
        let row = Row::new(
            input.case.id.clone(),
            input.case.source.external_status().to_owned(),
        );
        let row =
            match check_candidate(session, &acceptance, &context, row, &input.candidate, index) {
                Ok(row) => row,
                Err(error) => {
                    let mut row = Row::new(
                        input.case.id.clone(),
                        input.case.source.external_status().to_owned(),
                    );
                    row.proof_status = "checker-error".to_owned();
                    row.reason = format!("{error:#}");
                    row
                }
            };
        let expectation_met = summary.observe(&input.case, &row);
        cases.push(CaseResult {
            input: &input.case,
            expectation_met,
            check: row,
        });
    }
    context.checker.verify_identity()?;
    let passed = summary.passed();
    let outcome = if passed {
        Outcome::Pass
    } else if summary.expectations_failed > 0 {
        Outcome::Fail
    } else {
        Outcome::HarnessError
    };
    session.finish(
        &Report {
            schema: 1,
            runner: "repair-corpus-baseline",
            scope: "A baseline pass checks execution and declared controls. It does not prove every candidate.",
            outcome,
            corpus: &inputs.name,
            manifest_blake3: &inputs.manifest_blake3,
            checker_blake3: &context.checker.evidence.closure_blake3,
            originals_manifest_blake3: &context.originals.manifest_blake3,
            summary,
            cases,
        },
        passed,
    )
}

fn load(session: &Session, manifest: &Path, exverus: Option<&Path>) -> Result<Inputs> {
    let bytes = fs::read(manifest).map_err(|error| {
        crate::process::map_not_found(
            error,
            || {
                format!(
                    "The fixed repair manifest is absent at {}",
                    manifest.display()
                )
            },
            || {
                format!(
                    "The fixed repair manifest is unreadable at {}",
                    manifest.display()
                )
            },
        )
    })?;
    let manifest_blake3 = super::super::repair_contract::digest(&bytes);
    let manifest_data: Manifest =
        serde_json::from_slice(&bytes).context("Decode the repair corpus")?;
    validate(&manifest_data)?;
    let base = manifest
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()?;
    let exverus = exverus.map(Path::canonicalize).transpose()?;
    let mut originals = BTreeMap::new();
    let mut cases = Vec::with_capacity(manifest_data.cases.len());
    for case in manifest_data.cases {
        let destination = session.root.join("corpus").join(&case.id);
        let original =
            case.original
                .snapshot(&base, exverus.as_deref(), &destination.join("original.rs"))?;
        let candidate = case.candidate.snapshot(
            &base,
            exverus.as_deref(),
            &destination.join("candidate.rs"),
        )?;
        let mut snapshots = vec![original, candidate];
        if let Source::Saved { record, phase, .. } = &case.source {
            ensure!(
                case.candidate.root == Root::Exverus,
                "A saved candidate must use the ExVerus root"
            );
            let record =
                record.snapshot(&base, exverus.as_deref(), &destination.join("status.json"))?;
            let mut statuses = decode_statuses(&record.path)?;
            let status = statuses
                .remove(&case.task)
                .context("The saved status has no corpus task")?;
            ensure!(
                status.verification_status == "verification_pass",
                "The saved external status did not pass"
            );
            let candidate_path = status
                .last_repaired_code_path
                .context("The saved external status has no candidate path")?;
            ensure!(
                candidate_path.ends_with(&case.candidate.path),
                "The saved status names a different candidate"
            );
            let value: serde_json::Value = serde_json::from_slice(&fs::read(&record.path)?)?;
            ensure!(
                value[&case.task]["last_phase"].as_str() == Some(phase.as_str()),
                "The saved repair phase differs"
            );
            snapshots.push(record);
        }
        originals.insert(
            case.id.clone(),
            serde_json::json!({
                "source": snapshots[0].path,
                "postcondition_style": case.postcondition_style,
            }),
        );
        let candidate = snapshots[1].path.clone();
        cases.push(Input {
            case,
            candidate,
            snapshots,
        });
    }
    session.write(
        "originals-input.json",
        &serde_json::json!({"schema": 1, "tasks": originals}),
    )?;
    Ok(Inputs {
        manifest_blake3,
        name: manifest_data.name,
        upstream: manifest_data.upstream,
        originals: session.root.join("originals-input.json"),
        cases,
    })
}

fn validate(manifest: &Manifest) -> Result<()> {
    ensure!(manifest.schema == 1, "The repair corpus schema must be 1");
    ensure!(!manifest.name.is_empty(), "The repair corpus name is empty");
    ensure!(!manifest.cases.is_empty(), "The repair corpus has no cases");
    let mut ids = BTreeSet::new();
    for case in &manifest.cases {
        ensure!(
            !case.id.is_empty()
                && case.id.len() <= 80
                && case
                    .id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
            "A corpus case identifier is not safe: {}",
            case.id
        );
        ensure!(
            ids.insert(&case.id),
            "The repair corpus repeats case {}",
            case.id
        );
        ensure!(
            !case.task.is_empty() && !case.domains.is_empty(),
            "A corpus case needs a task and domains"
        );
        if matches!(case.source, Source::Control { .. }) {
            ensure!(
                case.expected.is_some(),
                "A synthetic control needs an expected verdict"
            );
        }
    }
    Ok(())
}

impl Artifact {
    fn snapshot(
        &self,
        corpus: &Path,
        exverus: Option<&Path>,
        destination: &Path,
    ) -> Result<Snapshot> {
        safe_relative(&self.path)?;
        let root = match self.root {
            Root::Corpus => corpus,
            Root::Exverus => exverus.context("The corpus needs --exverus-root")?,
        };
        let source = root
            .join(&self.path)
            .canonicalize()
            .with_context(|| format!("Locate corpus artifact {}", self.path.display()))?;
        ensure!(
            source.starts_with(root),
            "A corpus artifact escaped its root"
        );
        let bytes = fs::read(&source)?;
        let blake3 = super::super::repair_contract::digest(&bytes);
        ensure!(
            blake3 == self.blake3,
            "The pinned artifact identity differs: {}",
            source.display()
        );
        fs::create_dir_all(destination.parent().context("The snapshot has no parent")?)?;
        fs::write(destination, bytes)?;
        Ok(Snapshot {
            source,
            path: destination.to_owned(),
            blake3,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positive_control_does_not_accept_an_unresolved_proof() {
        let mut row = Row::new("positive".to_owned(), "verification_pass".to_owned());
        row.proof_status = "unknown".to_owned();
        assert!(!Expected::Proved.matches(&row));
        row.proof_status = "proved".to_owned();
        assert!(!Expected::Proved.matches(&row));
        row.accepted = true;
        assert!(Expected::Proved.matches(&row));
    }

    #[test]
    fn contract_control_requires_contract_rejection() {
        let mut row = Row::new("negative".to_owned(), "synthetic-control".to_owned());
        row.proof_status = "unknown".to_owned();
        assert!(!Expected::ContractRejected.matches(&row));
        row.proof_status = "contract-rejected".to_owned();
        assert!(Expected::ContractRejected.matches(&row));
        row.accepted = true;
        assert!(!Expected::ContractRejected.matches(&row));
    }

    #[test]
    fn checker_errors_fail_the_baseline_without_an_expectation() {
        let mut summary = Summary::default();
        summary.published_references.checker_errors = 1;
        assert!(!summary.passed());
    }

    #[test]
    fn changed_source_cannot_enter_the_frozen_corpus() {
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().canonicalize().unwrap();
        let source = root_path.join("source.rs");
        fs::write(&source, "original").unwrap();
        let artifact = Artifact {
            root: Root::Corpus,
            path: "source.rs".into(),
            blake3: super::super::super::repair_contract::digest(b"original"),
        };
        fs::write(&source, "changed").unwrap();
        let destination = root_path.join("snapshot/source.rs");
        assert!(artifact.snapshot(&root_path, None, &destination).is_err());
        assert!(!destination.exists());
    }

    #[cfg(unix)]
    #[test]
    fn source_links_cannot_escape_the_corpus_root() {
        let corpus = tempfile::tempdir().unwrap();
        let corpus_path = corpus.path().canonicalize().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("source.rs"), "outside").unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("source.rs"),
            corpus.path().join("source.rs"),
        )
        .unwrap();
        let artifact = Artifact {
            root: Root::Corpus,
            path: "source.rs".into(),
            blake3: super::super::super::repair_contract::digest(b"outside"),
        };
        assert!(
            artifact
                .snapshot(&corpus_path, None, &corpus.path().join("snapshot.rs"))
                .is_err()
        );
    }
}
