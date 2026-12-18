use crate::{
    coverage::{FeedbackTiming, InstrumentedCompiler, is_storage_stop},
    coverage_cache::{CacheReport, CacheSettings, PreparationTiming},
    lab, reduce,
};
use anyhow::{Context, Result, ensure};
use compiler_lab::{
    case::{self, Case, GenerationProfile, OperationMask},
    coverage_map::HitSet,
    coverage_runtime::CounterTimings,
    process::{ProcessOutput, ProcessStatus, run_command_with_budget},
    storage::{StorageBudget, StorageLimits, StorageUsage, remove_owned_tree},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

/// Corpus-retention criterion for guided campaigns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
#[value(rename_all = "kebab-case")]
pub enum Retention {
    /// Retain a case when it adds executed compiler region entries.
    #[default]
    CompilerRegion,
    /// Retain a case when it adds exercised semantic-trace targets.
    Semantic,
    /// Retain a case when either criterion adds entries.
    Both,
}

impl Retention {
    pub(crate) fn includes_semantic(self) -> bool {
        matches!(self, Self::Semantic | Self::Both)
    }

    /// One retention decision for both criteria.
    pub(crate) fn retains(self, new_regions: usize, new_targets: usize) -> bool {
        match self {
            Self::CompilerRegion => new_regions > 0,
            Self::Semantic => new_targets > 0,
            Self::Both => new_regions > 0 || new_targets > 0,
        }
    }
}

/// Parent-selection policy for guided campaigns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
#[value(rename_all = "kebab-case")]
pub enum Policy {
    /// Keep the current round-robin parent choice.
    #[default]
    RoundRobin,
    /// Choose the retained parent with the highest novelty per second.
    NoveltyPerCost,
    /// Choose the retained parent with a fixed linear novelty and cost score.
    FrozenLinear,
    /// Choose a retained parent from a seed and trial hash.
    SeededRandom,
    /// Choose from a ranked external action file.
    External,
}

const FEATURE_VERSION: &str = "guided-parent-v3";
const FROZEN_WEIGHTS: [f64; 3] = [0.7, 0.3, 0.0001];

#[derive(Serialize)]
pub struct Settings {
    pub cases: u32,
    pub seed: u64,
    pub size: usize,
    pub generation: GenerationProfile,
    /// The frozen operation subset for this campaign.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask: Option<OperationMask>,
    pub timeout_ms: u64,
    pub max_reduction_evaluations: u32,
    pub storage_limits: StorageLimits,
    pub cache: CacheSettings,
    /// Witness-search budget for the semantic-trace profile. Zero turns it off.
    pub semantic_budget: u32,
    pub retention: Retention,
    pub policy: Policy,
    pub policy_actions: Option<PathBuf>,
    pub policy_adapter: Option<PathBuf>,
    pub policy_timeout_ms: u64,
    pub policy_budget: Option<u32>,
    pub replay_decisions: Option<PathBuf>,
    /// Test aid: replace the instrumented compiler with this program.
    pub compiler_fault: Option<PathBuf>,
}

#[derive(Serialize)]
struct Config<'a> {
    schema: u32,
    manifest: &'a Path,
    metric: &'static str,
    source_filters: [String; 2],
    settings: &'a Settings,
    semantic: Option<SemanticPolicy>,
    compiler: &'static str,
    host_os: &'static str,
    host_arch: &'static str,
}

/// The semantic-trace policy that one campaign records.
#[derive(Clone, Debug, Serialize)]
struct SemanticPolicy {
    profile: &'static str,
    strategies: &'static str,
    budget: u32,
    seed: u64,
    retention: Retention,
    unreachable_evidence: &'static str,
}

#[derive(Clone)]
struct CorpusCase {
    index: u32,
    case: Case,
    new_regions: usize,
    new_targets: usize,
    total_ns: u64,
}

#[derive(Clone, Serialize, Deserialize, Default)]
struct Decision {
    trial: u32,
    action: String,
    parent: Option<u32>,
    reason: String,
    observation_blake3: String,
    /// The mask digest for this decision, when a mask is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mask_digest: Option<String>,
    /// The trial identity that joins the mask and the case bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trial_blake3: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    adapter_outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    adapter_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    adapter_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    request: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    response: Option<PathBuf>,
}

#[derive(Clone, Serialize, Deserialize)]
struct DecisionLog {
    schema: u32,
    policy: Policy,
    feature_version: String,
    policy_blake3: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mask: Option<OperationMask>,
    #[serde(default)]
    policy_actions_blake3: Option<String>,
    #[serde(default)]
    policy_adapter_blake3: Option<String>,
    decisions: Vec<Decision>,
}

struct Choice {
    action: String,
    parent: Option<u32>,
    reason: String,
    observation_blake3: String,
}

#[derive(Clone, Deserialize)]
struct ActionCandidate {
    action: String,
    #[serde(default)]
    parent: Option<u32>,
    #[serde(default)]
    score: Option<serde_json::Value>,
}

#[derive(Clone, Deserialize)]
struct ActionTrial {
    trial: u32,
    #[serde(default)]
    timeout: bool,
    candidates: Vec<ActionCandidate>,
}

#[derive(Clone, Deserialize)]
struct PolicyActions {
    schema: u32,
    kind: String,
    actions: Vec<ActionTrial>,
}

#[derive(Serialize)]
struct Trial {
    index: u32,
    seed: u64,
    parent: Option<u32>,
    passed: bool,
    outcome: String,
    retained: bool,
    new_region_entries: usize,
    total_region_entries: usize,
    new_semantic_targets: usize,
    total_semantic_targets: usize,
    bundle: Option<PathBuf>,
    failure: Option<PathBuf>,
    coverage_error: Option<String>,
    report_error: Option<String>,
    reduction: Option<ProcessOutput>,
    artifacts_removed: bool,
    timing: TrialTiming,
}

#[derive(Default, Serialize)]
struct Report {
    schema: u32,
    /// The frozen operation subset for this campaign.
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_mask: Option<OperationMask>,
    requested_cases: u32,
    completed_cases: u32,
    passed_cases: u32,
    failed_cases: u32,
    coverage_failures: u32,
    baseline_region_entries: usize,
    covered_region_entries: usize,
    baseline_semantic_targets: usize,
    covered_semantic_targets: usize,
    corpus_size: usize,
    complete: bool,
    passed: bool,
    outcome: lab::Outcome,
    storage_limits: StorageLimits,
    storage_usage: Option<StorageUsage>,
    storage_limited: bool,
    stop_reason: Option<String>,
    /// The campaign summary at the top level, where a generic reader looks.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    results: Vec<Trial>,
    build_cache: Option<CacheReport>,
    preparation: Option<PreparationTiming>,
    #[serde(skip_serializing_if = "Option::is_none")]
    decisions: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    policy_actions_blake3: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    policy_actions_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    policy_adapter_blake3: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    policy_adapter_error: Option<String>,
    policy_budget: u32,
    policy_calls: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    compiler_fault: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compiler_fault_blake3: Option<String>,
    timing: CampaignTiming,
}

#[derive(Default, Serialize)]
struct TrialTiming {
    generation_ns: u64,
    semantic_ns: u64,
    replay_ns: u64,
    feedback: Option<FeedbackTiming>,
    report_ns: u64,
    total_ns: u64,
}

#[derive(Default, Serialize)]
struct CampaignTiming {
    total_ns: u64,
    generation_ns: u64,
    semantic_ns: u64,
    replay_ns: u64,
    decode_ns: u64,
    evaluate_ns: u64,
    feedback_write_ns: u64,
    report_ns: u64,
    counters: CounterTimings,
}

impl CampaignTiming {
    fn record(&mut self, timing: &TrialTiming) {
        self.generation_ns += timing.generation_ns;
        self.semantic_ns += timing.semantic_ns;
        self.replay_ns += timing.replay_ns;
        self.report_ns += timing.report_ns;
        if let Some(feedback) = &timing.feedback {
            self.decode_ns += feedback.decode_ns;
            self.evaluate_ns += feedback.evaluate_ns;
            self.feedback_write_ns += feedback.write_ns;
            let counters = &feedback.counters;
            self.counters.worker_engine_ns += counters.worker_engine_ns;
            self.counters.worker_capture_ns += counters.worker_capture_ns;
            self.counters.worker_encode_ns += counters.worker_encode_ns;
            self.counters.worker_decode_ns += counters.worker_decode_ns;
            self.counters.merge_ns += counters.merge_ns;
            self.counters.parent_capture_ns += counters.parent_capture_ns;
            self.counters.parent_encode_ns += counters.parent_encode_ns;
            self.counters.worker_payload_bytes += counters.worker_payload_bytes;
        }
    }
}

/// One guided case line, and every count agrees with its noun.
fn case_line(
    index: usize,
    status: &str,
    entries: usize,
    targets: usize,
    retained: usize,
) -> String {
    format!(
        "case {index}: {status}, {}, {}, {}",
        lab::counted(entries, "new region entry", "new region entries"),
        lab::counted(targets, "new semantic target", "new semantic targets"),
        lab::counted(retained, "retained case", "retained cases")
    )
}

/// A guided report names its retained cases or its first stop cause.
fn report_detail(report: &Report) -> Option<String> {
    if !report.passed {
        if let Some(reason) = &report.stop_reason {
            let trimmed = reason.trim();
            if trimmed.starts_with("Storage limit reached:")
                || trimmed.starts_with("The storage budget stopped the command:")
                || trimmed.starts_with("[compiler-lab:")
            {
                let cause = compiler_lab::rust_backend::storage_cause(reason);
                return Some(compiler_lab::validation::sentence(format!(
                    "The storage budget stopped the command: {cause}"
                )));
            }
            return Some(compiler_lab::validation::sentence(reason.clone()));
        }
        return report
            .results
            .iter()
            .find(|trial| trial.outcome != "pass")
            .map(|trial| {
                let requested = report.requested_cases as usize;
                let detail = if requested == 0 {
                    format!("The guided campaign ended with {}", trial.outcome)
                } else {
                    let open = requested.saturating_sub(report.passed_cases as usize);
                    format!(
                        "The guided campaign ended with {}, and {open} of {requested} cases did not pass",
                        trial.outcome
                    )
                };
                compiler_lab::validation::sentence(detail)
            });
    }
    Some(compiler_lab::validation::sentence(format!(
        "The {} passed, and the retained corpus holds {} and {}.",
        lab::counted(report.passed_cases as usize, "guided case", "guided cases"),
        lab::counted(report.corpus_size, "case", "cases"),
        lab::counted(
            report.covered_region_entries,
            "region entry",
            "region entries"
        )
    )))
}

fn elapsed_ns(started: Instant) -> u64 {
    started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
}

fn observation(policy: Policy, trial: u32, seed: u64, corpus: &[CorpusCase]) -> serde_json::Value {
    let eligible: Vec<serde_json::Value> = corpus
        .iter()
        .map(|parent| {
            serde_json::json!({
                "parent": parent.index,
                "new_regions": parent.new_regions,
                "new_targets": parent.new_targets,
            })
        })
        .collect();
    serde_json::json!({
        "schema": 1,
        "feature_version": FEATURE_VERSION,
        "policy": policy,
        "trial": trial,
        "seed": seed,
        "exploration_every": 4,
        "eligible": eligible,
    })
}

fn observation_hash(
    policy: Policy,
    trial: u32,
    seed: u64,
    corpus: &[CorpusCase],
) -> Result<String> {
    Ok(blake3::hash(&serde_json::to_vec(&observation(
        policy, trial, seed, corpus,
    ))?)
    .to_hex()
    .to_string())
}

fn policy_blake3(
    policy: Policy,
    actions_blake3: Option<&str>,
    adapter_blake3: Option<&str>,
) -> Result<String> {
    let parameters = if policy == Policy::External {
        let mut value = serde_json::json!({
            "parameters": policy_parameters(policy),
            "actions_blake3": actions_blake3,
        });
        if let Some(adapter_blake3) = adapter_blake3 {
            value["adapter_blake3"] = serde_json::Value::from(adapter_blake3);
        }
        value
    } else {
        policy_parameters(policy)
    };
    Ok(blake3::hash(&serde_json::to_vec(&serde_json::json!({
        "policy": policy,
        "feature_version": FEATURE_VERSION,
        "parameters": parameters,
    }))?)
    .to_hex()
    .to_string())
}

fn load_actions(path: &Path) -> Result<(PolicyActions, String)> {
    let bytes = fs::read(path)
        .with_context(|| format!("The policy actions are absent at {}", path.display()))?;
    let actions: PolicyActions =
        serde_json::from_slice(&bytes).context("The policy actions do not decode")?;
    ensure!(actions.schema == 1, "The policy action schema is not 1");
    ensure!(
        actions.kind == "guided-policy-actions",
        "The policy action kind is unsupported"
    );
    let digest = blake3::hash(&bytes).to_hex().to_string();
    Ok((actions, digest))
}

struct AdapterRun {
    actions: Option<PolicyActions>,
    outcome: String,
    elapsed_ms: Option<u64>,
    request: Option<PathBuf>,
    response: Option<PathBuf>,
    detail: Option<String>,
    fallback: Option<String>,
}

impl AdapterRun {
    fn budget_exhausted() -> Self {
        Self {
            actions: None,
            outcome: "adapter-budget-exhausted".to_owned(),
            elapsed_ms: None,
            request: None,
            response: None,
            detail: Some("The policy adapter call budget is exhausted".to_owned()),
            fallback: Some("policy-budget-exhausted".to_owned()),
        }
    }
}

fn bounded_text(text: &str) -> String {
    text.chars().take(4096).collect()
}

fn adapter_request(settings: &Settings, trial: u32, corpus: &[CorpusCase]) -> serde_json::Value {
    let mut request = observation(settings.policy, trial, settings.seed, corpus);
    request["kind"] = serde_json::Value::from("guided-policy-request");
    request["allowed_actions"] = serde_json::json!(["fresh", "mutate"]);
    request["campaign_cases"] = serde_json::Value::from(settings.cases);
    request["storage_limits"] = serde_json::to_value(settings.storage_limits).unwrap_or_default();
    request["policy_timeout_ms"] = serde_json::Value::from(settings.policy_timeout_ms);
    request["eligible"] = corpus
        .iter()
        .map(|parent| {
            serde_json::json!({
                "parent": parent.index,
                "new_regions": parent.new_regions,
                "new_targets": parent.new_targets,
                "total_ns": parent.total_ns,
            })
        })
        .collect();
    request
}

fn run_adapter(
    program: &Path,
    request: &serde_json::Value,
    trial: u32,
    out: &Path,
    budget: &StorageBudget,
    timeout: Duration,
) -> AdapterRun {
    let directory = out.join("policy");
    let request_path = directory.join(format!("{trial:04}-request.json"));
    let response_path = directory.join(format!("{trial:04}-response.json"));
    let process_path = directory.join(format!("{trial:04}-process.json"));
    let mut run = AdapterRun {
        actions: None,
        outcome: "adapter-error".to_owned(),
        elapsed_ms: None,
        request: Some(request_path.clone()),
        response: Some(response_path.clone()),
        detail: None,
        fallback: Some("adapter-error".to_owned()),
    };
    if let Err(error) = fs::create_dir_all(&directory) {
        run.outcome = "adapter-request-error".to_owned();
        run.detail = Some(format!("{error:#}"));
        run.fallback = Some("adapter-request-error".to_owned());
        return run;
    }
    if let Err(error) = fs::write(
        &request_path,
        serde_json::to_vec_pretty(request).unwrap_or_default(),
    ) {
        run.outcome = "adapter-request-error".to_owned();
        run.detail = Some(format!("{error:#}"));
        run.fallback = Some("adapter-request-error".to_owned());
        return run;
    }
    if !program.is_file() {
        run.outcome = "adapter-unavailable".to_owned();
        run.detail = Some(format!(
            "The policy adapter is absent at {}",
            program.display()
        ));
        run.fallback = Some("adapter-unavailable".to_owned());
        return run;
    }
    let mut command = Command::new(program);
    command.arg(&request_path).arg(&response_path);
    let output = match run_command_with_budget(&mut command, timeout, budget) {
        Ok(output) => output,
        Err(error) => {
            run.detail = Some(format!("{error:#}"));
            return run;
        }
    };
    run.elapsed_ms = Some(output.elapsed_ms);
    run.detail = Some(bounded_text(&output.stderr));
    let _ = fs::write(
        &process_path,
        serde_json::to_vec_pretty(&serde_json::json!({
            "program": program,
            "request": request_path,
            "response": response_path,
            "status": output.status,
            "exit_code": output.exit_code,
            "elapsed_ms": output.elapsed_ms,
            "stdout": bounded_text(&output.stdout),
            "stderr": bounded_text(&output.stderr),
        }))
        .unwrap_or_default(),
    );
    if output.status == ProcessStatus::Timeout {
        run.outcome = "adapter-timeout".to_owned();
        run.fallback = Some("adapter-timeout".to_owned());
        return run;
    }
    if output.status == ProcessStatus::StorageLimit {
        run.outcome = "adapter-storage-limit".to_owned();
        run.fallback = Some("adapter-storage-limit".to_owned());
        return run;
    }
    if output.exit_code != Some(0) {
        return run;
    }
    let bytes = match fs::read(&response_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            run.outcome = "adapter-no-response".to_owned();
            run.detail = Some(format!("{error:#}"));
            run.fallback = Some("adapter-no-response".to_owned());
            return run;
        }
    };
    if bytes.len() > 1024 * 1024 {
        run.outcome = "adapter-response-too-large".to_owned();
        run.detail = Some("The policy response exceeds 1 MiB".to_owned());
        run.fallback = Some("adapter-response-too-large".to_owned());
        return run;
    }
    let response: ActionTrial = match serde_json::from_slice(&bytes) {
        Ok(response) => response,
        Err(error) => {
            run.outcome = "adapter-invalid-response".to_owned();
            run.detail = Some(format!("{error:#}"));
            run.fallback = Some("adapter-invalid-response".to_owned());
            return run;
        }
    };
    if response.trial != trial {
        run.outcome = "adapter-trial-mismatch".to_owned();
        run.detail = Some(format!(
            "The policy response names trial {} rather than {trial}",
            response.trial
        ));
        run.fallback = Some("adapter-trial-mismatch".to_owned());
        return run;
    }
    run.actions = Some(PolicyActions {
        schema: 1,
        kind: "guided-policy-actions".to_owned(),
        actions: vec![response],
    });
    run.outcome = "adapter-response".to_owned();
    run.detail = None;
    run.fallback = None;
    run
}

fn policy_parameters(policy: Policy) -> serde_json::Value {
    match policy {
        Policy::FrozenLinear => serde_json::json!({
            "novelty": FROZEN_WEIGHTS[0],
            "target": FROZEN_WEIGHTS[1],
            "cost_ms": FROZEN_WEIGHTS[2],
        }),
        Policy::SeededRandom => serde_json::json!({
            "algorithm": "blake3-seeded-index-v1",
        }),
        Policy::External => serde_json::json!({
            "adapter": "ranked-actions-v1",
        }),
        _ => serde_json::Value::Null,
    }
}

#[cfg(test)]
fn choose_parent(policy: Policy, trial: u32, seed: u64, corpus: &[CorpusCase]) -> Result<Choice> {
    choose_parent_with(policy, trial, seed, corpus, None)
}

#[cfg(test)]
fn choose_parent_with(
    policy: Policy,
    trial: u32,
    seed: u64,
    corpus: &[CorpusCase],
    actions: Option<&PolicyActions>,
) -> Result<Choice> {
    choose_parent_with_fallback(policy, trial, seed, corpus, actions, None)
}

fn choose_parent_with_fallback(
    policy: Policy,
    trial: u32,
    seed: u64,
    corpus: &[CorpusCase],
    actions: Option<&PolicyActions>,
    fallback_reason: Option<&str>,
) -> Result<Choice> {
    let observation_blake3 = observation_hash(policy, trial, seed, corpus)?;
    if trial.is_multiple_of(4) {
        return Ok(Choice {
            action: "fresh".to_owned(),
            parent: None,
            reason: "exploration".to_owned(),
            observation_blake3,
        });
    }
    if corpus.is_empty() {
        return Ok(Choice {
            action: "fresh".to_owned(),
            parent: None,
            reason: "empty-corpus".to_owned(),
            observation_blake3,
        });
    }
    let parent = match policy {
        Policy::RoundRobin => corpus[(trial.saturating_sub(1) as usize) % corpus.len()].index,
        Policy::SeededRandom => {
            let mut hasher = blake3::Hasher::new();
            hasher.update(b"guided-seeded-random-v1");
            hasher.update(&seed.to_le_bytes());
            hasher.update(&trial.to_le_bytes());
            let digest = hasher.finalize();
            let value = u64::from_le_bytes(
                digest.as_bytes()[..8]
                    .try_into()
                    .expect("eight digest bytes"),
            );
            corpus[(value % corpus.len() as u64) as usize].index
        }
        Policy::NoveltyPerCost | Policy::FrozenLinear => corpus
            .iter()
            .max_by(|left, right| {
                score(policy, left)
                    .total_cmp(&score(policy, right))
                    .then(right.index.cmp(&left.index))
            })
            .map(|parent| parent.index)
            .context("The corpus is empty")?,
        Policy::External => {
            let mut reason = fallback_reason.unwrap_or("missing-actions");
            let mut chosen = None;
            if let Some(actions) = actions {
                if let Some(entry) = actions.actions.iter().find(|entry| entry.trial == trial) {
                    if entry.timeout {
                        reason = "adapter-timeout";
                    } else {
                        reason = "no-eligible-action";
                        let mut best: Option<(f64, &ActionCandidate)> = None;
                        for candidate in &entry.candidates {
                            let score = candidate
                                .score
                                .as_ref()
                                .and_then(serde_json::Value::as_f64)
                                .filter(|value| value.is_finite());
                            let Some(score) = score else {
                                reason = "invalid-score";
                                continue;
                            };
                            let eligible = match candidate.action.as_str() {
                                "fresh" => candidate.parent.is_none(),
                                "mutate" => candidate.parent.is_some_and(|parent| {
                                    corpus.iter().any(|entry| entry.index == parent)
                                }),
                                _ => false,
                            };
                            if !eligible {
                                reason = if candidate.action == "mutate" {
                                    "stale-parent"
                                } else {
                                    "invalid-action"
                                };
                                continue;
                            }
                            if best.is_none_or(|(best_score, _)| score > best_score) {
                                best = Some((score, candidate));
                            }
                        }
                        chosen = best.map(|(_, candidate)| candidate);
                    }
                } else {
                    reason = fallback_reason.unwrap_or("missing-trial");
                }
            }
            if let Some(candidate) = chosen {
                return Ok(Choice {
                    action: candidate.action.clone(),
                    parent: candidate.parent,
                    reason: "external".to_owned(),
                    observation_blake3,
                });
            }
            let parent = corpus[(trial.saturating_sub(1) as usize) % corpus.len()].index;
            return Ok(Choice {
                action: "mutate".to_owned(),
                parent: Some(parent),
                reason: format!("fallback:{reason}"),
                observation_blake3,
            });
        }
    };
    ensure!(
        corpus.iter().any(|candidate| candidate.index == parent),
        "The policy chose a parent outside the corpus"
    );
    Ok(Choice {
        action: "mutate".to_owned(),
        parent: Some(parent),
        reason: "eligible-parent".to_owned(),
        observation_blake3,
    })
}

fn replay_decision(
    decisions: &[Decision],
    trial: u32,
    policy: Policy,
    seed: u64,
    corpus: &[CorpusCase],
    mask: Option<&OperationMask>,
) -> Result<Choice> {
    let decision = decisions
        .iter()
        .find(|decision| decision.trial == trial)
        .with_context(|| format!("The retained decision log has no trial {trial}"))?;
    if let Some(mask) = mask {
        ensure!(
            decision.mask_digest.as_deref() == Some(mask.digest()),
            "The retained decision operation mask differs at trial {trial}"
        );
    }
    let observation_blake3 = observation_hash(policy, trial, seed, corpus)?;
    ensure!(
        decision.observation_blake3 == observation_blake3,
        "The corpus diverged at trial {trial}"
    );
    match decision.action.as_str() {
        "fresh" => ensure!(
            decision.parent.is_none(),
            "The retained fresh decision names a parent"
        ),
        "mutate" => {
            let parent = decision
                .parent
                .context("The retained mutation decision has no parent")?;
            ensure!(
                corpus.iter().any(|candidate| candidate.index == parent),
                "The retained mutation parent is outside the corpus"
            );
        }
        action => anyhow::bail!("The retained decision action {action} is unsupported"),
    }
    Ok(Choice {
        action: decision.action.clone(),
        parent: decision.parent,
        reason: decision.reason.clone(),
        observation_blake3,
    })
}

fn score(policy: Policy, parent: &CorpusCase) -> f64 {
    let novelty = (parent.new_regions + parent.new_targets) as f64;
    match policy {
        Policy::RoundRobin | Policy::SeededRandom | Policy::External => 0.0,
        Policy::NoveltyPerCost => {
            let seconds = (parent.total_ns.max(1) as f64) / 1_000_000_000.0;
            novelty / seconds
        }
        Policy::FrozenLinear => {
            let cost_ms = (parent.total_ns as f64) / 1_000_000.0;
            FROZEN_WEIGHTS[0] * parent.new_regions as f64
                + FROZEN_WEIGHTS[1] * parent.new_targets as f64
                - FROZEN_WEIGHTS[2] * cost_ms
        }
    }
}

fn copy_bundle(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir(destination)?;
    for name in [
        "case.json",
        "config.json",
        "operation-mask.json",
        "case.rs",
        "case.clif",
        "case.c",
        "case.cpp",
        "case.zig",
        "case.go",
        "Case.java",
        "case.ml",
        "case.hs",
        "case.js",
        "case.bend",
        "case.bend.c",
        "case.v",
        "case.vo",
        "CaseRocq.ml",
        "CaseRocq.mli",
        "Extract.v",
        "DriverRocq.ml",
        "case.fst",
        "case.fst.checked",
        "Case.ml",
        "DriverFstar.ml",
        "tools.json",
        "case.swift",
        "Case.kt",
        "case.wasm",
        "report.json",
    ] {
        let path = source.join(name);
        if path.is_file() {
            fs::copy(path, destination.join(name))?;
        }
    }
    Ok(())
}

pub fn run(manifest: &Path, out: &Path, settings: Settings) -> Result<bool> {
    let mut settings = settings;
    let started = Instant::now();
    ensure!(
        (1..=100_000).contains(&settings.cases),
        "Invalid guided case count"
    );
    ensure!(
        (3..=case::MAX_STEPS).contains(&settings.size),
        "Invalid guided case size"
    );
    ensure!(
        (1..=3_600_000).contains(&settings.timeout_ms),
        "Invalid process timeout"
    );
    ensure!(
        settings.max_reduction_evaluations > 0,
        "The reduction limit must be positive"
    );
    ensure!(
        settings.retention != Retention::Semantic || settings.semantic_budget > 0,
        "Semantic retention needs a positive --budget"
    );
    ensure!(
        (1..=3_600_000).contains(&settings.policy_timeout_ms),
        "Invalid policy adapter timeout"
    );
    ensure!(
        settings.policy_adapter.is_none() || settings.policy == Policy::External,
        "The policy adapter needs --policy external"
    );
    ensure!(
        settings.policy_adapter.is_none() || settings.policy_actions.is_none(),
        "The policy actions and adapter are exclusive"
    );
    if let Some(mask) = &settings.mask {
        mask.validate_profile(settings.generation)?;
    }
    if let Some(fault) = &settings.compiler_fault {
        ensure!(
            fault.is_file(),
            "The compiler fault program is absent at {}",
            fault.display()
        );
    }
    let (replay_decisions, replay_actions_blake3, replay_adapter_blake3) = if let Some(path) =
        &settings.replay_decisions
    {
        let bytes = fs::read(path)
            .with_context(|| format!("The retained decisions are absent at {}", path.display()))?;
        let log: DecisionLog =
            serde_json::from_slice(&bytes).context("The retained decisions do not decode")?;
        ensure!(log.schema == 1, "The retained decision schema is not 1");
        ensure!(
            log.feature_version == FEATURE_VERSION,
            "The retained decision feature version differs"
        );
        ensure!(
            log.policy_blake3
                == policy_blake3(
                    log.policy,
                    log.policy_actions_blake3.as_deref(),
                    log.policy_adapter_blake3.as_deref(),
                )?,
            "The retained decision policy digest differs"
        );
        let selected_digest = settings.mask.as_ref().map(|mask| mask.digest().to_owned());
        match (selected_digest.as_deref(), log.mask.as_ref()) {
            (Some(selected), Some(recorded)) => ensure!(
                selected == recorded.digest(),
                "The retained decision operation mask differs"
            ),
            (None, Some(recorded)) => settings.mask = Some(recorded.clone()),
            (Some(_), None) => {
                anyhow::bail!("The retained decision log has no operation mask")
            }
            (None, None) => {}
        }
        if let Some(mask) = &settings.mask {
            mask.validate_profile(settings.generation)?;
        }
        settings.policy = log.policy;
        (
            Some(log.decisions),
            log.policy_actions_blake3,
            log.policy_adapter_blake3,
        )
    } else {
        (None, None, None)
    };
    let (actions, actions_blake3, actions_error) = if replay_decisions.is_some() {
        (None, replay_actions_blake3, None)
    } else if let Some(path) = &settings.policy_actions {
        match load_actions(path) {
            Ok((actions, digest)) => (Some(actions), Some(digest), None),
            Err(error) => (None, None, Some(format!("{error:#}"))),
        }
    } else {
        (None, None, None)
    };
    let adapter_blake3 = if replay_decisions.is_some() {
        replay_adapter_blake3
    } else {
        settings
            .policy_adapter
            .as_ref()
            .and_then(|path| fs::read(path).ok())
            .map(|bytes| blake3::hash(&bytes).to_hex().to_string())
    };
    let adapter_error = if replay_decisions.is_some() {
        None
    } else {
        settings
            .policy_adapter
            .as_ref()
            .filter(|path| !path.is_file())
            .map(|path| format!("The policy adapter is absent at {}", path.display()))
    };
    let fault_blake3 = settings
        .compiler_fault
        .as_ref()
        .and_then(|path| fs::read(path).ok())
        .map(|bytes| blake3::hash(&bytes).to_hex().to_string());
    let policy_budget = settings.policy_budget.unwrap_or(settings.cases);
    ensure!(
        replay_decisions.is_some() || settings.policy == Policy::External || actions.is_none(),
        "The policy actions need --policy external"
    );
    let manifest = manifest
        .canonicalize()
        .with_context(|| format!("The lab manifest is absent at {}", manifest.display()))?;
    ensure!(
        manifest.is_file(),
        "The lab manifest is not a file at {}",
        manifest.display()
    );
    lab::reserve_directory(out)?;
    let out = out.canonicalize()?;
    let budget = StorageBudget::new(&out, settings.storage_limits)?;
    for name in ["instrumentation", "trials", "corpus", "failures"] {
        fs::create_dir(out.join(name))?;
    }
    let semantic = if settings.semantic_budget > 0 {
        Some(SemanticPolicy {
            profile: compiler_lab::semantic_trace::PROFILE,
            strategies: compiler_lab::semantic_trace::STRATEGIES,
            budget: settings.semantic_budget,
            seed: settings.seed,
            retention: settings.retention,
            unreachable_evidence: "No supported checker supplied unreachability evidence",
        })
    } else {
        None
    };
    lab::write_json(
        &out.join("config.json"),
        &Config {
            schema: 6,
            manifest: &manifest,
            metric: if settings.semantic_budget > 0 {
                "executed cranelift-codegen source regions and semantic-trace targets"
            } else {
                "executed cranelift-codegen and frontend switch source region entries"
            },
            source_filters: compiler_lab::coverage_map::compiler_source_filters(
                cranelift_codegen::VERSION,
            ),
            settings: &settings,
            semantic,
            compiler: compiler_lab::coverage_map::source_package_version(
                cranelift_codegen::VERSION,
            ),
            host_os: std::env::consts::OS,
            host_arch: std::env::consts::ARCH,
        },
    )?;
    let mut config = lab::RunConfig {
        timeout_ms: settings.timeout_ms,
        mask: settings.mask.clone(),
        ..Default::default()
    };
    // A mask needs the matching scalar-v2 profile in the saved replay bundle.
    if settings.mask.is_some() {
        config.generation = settings.generation;
    }
    let timeout = Duration::from_millis(settings.timeout_ms)
        .saturating_mul(5)
        .saturating_add(Duration::from_secs(5));
    let mut corpus = Vec::<CorpusCase>::new();
    let mut coverage = HitSet::default();
    let mut semantic_coverage = std::collections::BTreeSet::new();
    let mut compiler = None;
    let mut report = Report {
        schema: 6,
        operation_mask: settings.mask.clone(),
        requested_cases: settings.cases,
        outcome: lab::Outcome::Unverified,
        storage_limits: settings.storage_limits,
        results: Vec::with_capacity(settings.cases as usize),
        policy_actions_blake3: actions_blake3.clone(),
        policy_actions_error: actions_error.clone(),
        policy_adapter_blake3: adapter_blake3.clone(),
        policy_adapter_error: adapter_error.clone(),
        policy_budget,
        policy_calls: 0,
        compiler_fault: settings.compiler_fault.clone(),
        compiler_fault_blake3: fault_blake3.clone(),
        ..Default::default()
    };
    let mut decisions = Vec::<Decision>::new();
    let mut adapter_calls = 0u32;
    let policy_blake3 = policy_blake3(
        settings.policy,
        actions_blake3.as_deref(),
        adapter_blake3.as_deref(),
    )?;
    lab::write_json(&out.join("guided.json"), &report)?;
    let campaign = (|| -> Result<()> {
        budget.check()?;
        compiler = Some(InstrumentedCompiler::prepare(
            &manifest,
            &out.join("instrumentation"),
            &budget,
            &settings.cache,
        )?);
        let compiler = compiler
            .as_ref()
            .context("The instrumented compiler is absent")?;
        report.build_cache = Some(compiler.cache.clone());
        report.preparation = Some(compiler.preparation.clone());
        let compiler_program = settings.compiler_fault.as_ref().unwrap_or(&compiler.binary);
        for index in 0..settings.cases {
            budget.check()?;
            let trial_started = Instant::now();
            let generation_started = Instant::now();
            let seed = settings.seed.wrapping_add(u64::from(index));
            let mut adapter_run = None;
            let choice = if let Some(decisions) = &replay_decisions {
                replay_decision(
                    decisions,
                    index,
                    settings.policy,
                    settings.seed,
                    &corpus,
                    settings.mask.as_ref(),
                )?
            } else {
                if let Some(program) = &settings.policy_adapter
                    && !index.is_multiple_of(4)
                    && !corpus.is_empty()
                {
                    if adapter_calls < policy_budget {
                        adapter_calls += 1;
                        let request = adapter_request(&settings, index, &corpus);
                        adapter_run = Some(run_adapter(
                            program,
                            &request,
                            index,
                            &out,
                            &budget,
                            Duration::from_millis(settings.policy_timeout_ms),
                        ));
                    } else {
                        adapter_run = Some(AdapterRun::budget_exhausted());
                    }
                }
                let selected = adapter_run
                    .as_ref()
                    .and_then(|run| run.actions.as_ref())
                    .or(actions.as_ref());
                let fallback = adapter_run.as_ref().and_then(|run| run.fallback.as_deref());
                choose_parent_with_fallback(
                    settings.policy,
                    index,
                    settings.seed,
                    &corpus,
                    selected,
                    fallback,
                )?
            };
            let Choice {
                action,
                parent,
                reason,
                observation_blake3,
            } = choice;
            let (case, parent) = match parent {
                Some(parent) => {
                    let entry = corpus
                        .iter()
                        .find(|entry| entry.index == parent)
                        .context("The chosen parent is absent from the corpus")?;
                    (
                        crate::operation_masks::mutate_case(
                            &entry.case,
                            seed,
                            settings.mask.as_ref(),
                        )?,
                        Some(parent),
                    )
                }
                None => (
                    crate::operation_masks::generate(
                        seed,
                        settings.size,
                        settings.generation,
                        settings.mask.as_ref(),
                    )?,
                    None,
                ),
            };
            if let Some(mask) = &settings.mask {
                mask.validate_case(&case)?;
            }
            let binding = settings
                .mask
                .as_ref()
                .map(|mask| crate::operation_masks::bind(&case, mask))
                .transpose()?;
            decisions.push(Decision {
                trial: index,
                action,
                parent,
                reason,
                observation_blake3,
                mask_digest: binding.as_ref().map(|binding| binding.mask_sha256().to_owned()),
                trial_blake3: binding.as_ref().map(|binding| binding.trial_blake3().to_owned()),
                adapter_outcome: adapter_run.as_ref().map(|run| run.outcome.clone()),
                adapter_ms: adapter_run.as_ref().and_then(|run| run.elapsed_ms),
                adapter_detail: adapter_run.as_ref().and_then(|run| run.detail.clone()),
                request: adapter_run.as_ref().and_then(|run| run.request.clone()),
                response: adapter_run.as_ref().and_then(|run| run.response.clone()),
            });
            let name = format!("case-{index:06}");
            let trial = out.join("trials").join(&name);
            fs::create_dir(&trial)?;
            let input = trial.join("input");
            fs::create_dir(&input)?;
            lab::save_bundle(&input, &case, &config, None)?;
            let generation_ns = elapsed_ns(generation_started);
            let result_path = trial.join("result");
            let mut command = Command::new(compiler_program);
            command
                .arg("replay")
                .arg(&input)
                .arg("--out")
                .arg(&result_path)
                .arg("--collect-counters")
                .env("LLVM_PROFILE_FILE", "/dev/null");
            let replay_started = Instant::now();
            let mut execution = run_command_with_budget(&mut command, timeout, &budget)?;
            let replay_ns = elapsed_ns(replay_started);
            let observed = compiler.measure(&mut execution, &trial.join("feedback.bin"), &budget);
            let feedback = observed
                .as_ref()
                .ok()
                .map(|observed| observed.timing.clone());
            let report_started = Instant::now();
            lab::write_json(&trial.join("execution.json"), &execution)?;
            let result = (|| -> Result<lab::CaseReport> {
                let bytes = fs::read(result_path.join("report.json")).with_context(|| {
                    format!(
                        "The guided replay needs report.json at {}",
                        result_path.join("report.json").display()
                    )
                })?;
                serde_json::from_slice(&bytes).context("Decode the case replay report")
            })();
            let (result, report_error) = match result {
                Ok(result) => (Some(result), None),
                Err(error) => (None, Some(format!("{error:#}"))),
            };
            let report_ns = elapsed_ns(report_started);
            let passed = execution.status == ProcessStatus::Success
                && result.as_ref().is_some_and(lab::CaseReport::passed);
            let mut record = Trial {
                index,
                seed,
                parent,
                passed,
                outcome: String::new(),
                retained: false,
                new_region_entries: 0,
                total_region_entries: coverage.count(),
                new_semantic_targets: 0,
                total_semantic_targets: semantic_coverage.len(),
                bundle: None,
                failure: None,
                coverage_error: None,
                report_error,
                reduction: None,
                artifacts_removed: false,
                timing: TrialTiming {
                    generation_ns,
                    semantic_ns: 0,
                    replay_ns,
                    feedback,
                    report_ns,
                    total_ns: 0,
                },
            };
            if execution.status == ProcessStatus::StorageLimit {
                report.storage_limited = true;
                report.stop_reason = Some(execution.stderr.clone());
            }
            if passed {
                report.passed_cases += 1;
            } else if !report.storage_limited {
                report.failed_cases += 1;
            }
            if !passed {
                let failure = preserve_failure(
                    &out,
                    &name,
                    &input,
                    &result_path,
                    result.is_some(),
                    &execution,
                )?;
                record.bundle = Some(failure.clone());
                if !report.storage_limited
                    && result
                        .as_ref()
                        .is_some_and(|result| reduce::supported(&case, &config, result))
                {
                    let mut command = Command::new(compiler_program);
                    command
                        .arg("reduce")
                        .arg(&failure)
                        .arg("--out")
                        .arg(failure.join("reduced"))
                        .arg("--max-evaluations")
                        .arg(settings.max_reduction_evaluations.to_string())
                        .env("LLVM_PROFILE_FILE", "/dev/null");
                    let reduction = run_command_with_budget(
                        &mut command,
                        timeout
                            .saturating_mul(settings.max_reduction_evaluations)
                            .saturating_add(Duration::from_secs(10)),
                        &budget,
                    )?;
                    lab::write_json(&failure.join("reduction-command.json"), &reduction)?;
                    if reduction.status == ProcessStatus::StorageLimit {
                        report.storage_limited = true;
                        report.stop_reason = Some(reduction.stderr.clone());
                    }
                    record.reduction = Some(reduction);
                }
                record.failure = Some(failure);
            }
            if !report.storage_limited {
                match observed {
                    Ok(observed) if passed => {
                        let new = observed.hits.difference(&coverage)?;
                        record.new_region_entries = new.count();
                        if settings.semantic_budget > 0 && settings.retention.includes_semantic() {
                            let semantic_started = Instant::now();
                            let search = compiler_lab::semantic_trace::search(
                                &case,
                                settings.semantic_budget,
                                case.seed,
                            )?;
                            record.new_semantic_targets = search
                                .exercised
                                .iter()
                                .filter(|target| !semantic_coverage.contains(*target))
                                .count();
                            record.timing.semantic_ns = elapsed_ns(semantic_started);
                            if !search.unresolved.is_empty() {
                                crate::output::error_line(format_args!(
                                    "case {} semantic: {} targets stay unresolved",
                                    index + 1,
                                    search.unresolved.len()
                                ));
                            }
                            let retained = out.join("corpus").join(&name);
                            let keep = settings
                                .retention
                                .retains(record.new_region_entries, record.new_semantic_targets);
                            if keep {
                                copy_bundle(&result_path, &retained)?;
                                if record.new_region_entries > 0 {
                                    lab::write_json(
                                        &retained.join("new-region-entries.json"),
                                        &serde_json::json!({
                                            "entries": compiler.mapping.entries(&new)?
                                        }),
                                    )?;
                                }
                                if record.new_semantic_targets > 0 {
                                    lab::write_json(&retained.join("semantic.json"), &search)?;
                                }
                                fs::copy(
                                    trial.join("execution.json"),
                                    retained.join("execution.json"),
                                )?;
                                fs::copy(
                                    trial.join("feedback.bin"),
                                    retained.join("feedback.bin"),
                                )?;
                                record.bundle = Some(retained);
                                coverage.extend(new)?;
                                semantic_coverage.extend(search.exercised.iter().cloned());
                                record.retained = true;
                            }
                        } else if record.new_region_entries > 0 {
                            let retained = out.join("corpus").join(&name);
                            copy_bundle(&result_path, &retained)?;
                            lab::write_json(
                                &retained.join("new-region-entries.json"),
                                &serde_json::json!({"entries": compiler.mapping.entries(&new)?}),
                            )?;
                            fs::copy(
                                trial.join("execution.json"),
                                retained.join("execution.json"),
                            )?;
                            fs::copy(trial.join("feedback.bin"), retained.join("feedback.bin"))?;
                            record.bundle = Some(retained);
                            coverage.extend(new)?;
                            record.retained = true;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        if is_storage_stop(&error) {
                            report.storage_limited = true;
                            report.stop_reason = Some(format!("{error:#}"));
                        }
                        record.coverage_error = Some(format!("{error:#}"));
                        report.coverage_failures += 1;
                    }
                }
            }
            if passed && record.coverage_error.is_none() && !report.storage_limited {
                remove_owned_tree(&out, &trial)?;
                record.artifacts_removed = true;
            } else if record.failure.is_none() {
                let failure = preserve_failure(
                    &out,
                    &name,
                    &input,
                    &result_path,
                    result.is_some(),
                    &execution,
                )?;
                if let Some(error) = &record.coverage_error {
                    fs::write(failure.join("coverage-error.txt"), error)?;
                }
                record.bundle = Some(failure.clone());
                record.failure = Some(failure);
            }
            record.total_region_entries = coverage.count();
            record.total_semantic_targets = semantic_coverage.len();
            record.timing.total_ns = elapsed_ns(trial_started);
            if record.retained {
                if corpus.is_empty() {
                    report.baseline_region_entries = record.new_region_entries;
                    report.baseline_semantic_targets = record.new_semantic_targets;
                }
                corpus.push(CorpusCase {
                    index,
                    case,
                    new_regions: record.new_region_entries,
                    new_targets: record.new_semantic_targets,
                    total_ns: record.timing.total_ns,
                });
            }
            let status = if report.storage_limited {
                "storage limit"
            } else if record.coverage_error.is_some() {
                "coverage failure"
            } else if passed {
                "pass"
            } else {
                first_non_pass(result.iter().flat_map(|report| {
                    report
                        .observations
                        .iter()
                        .map(|observation| observation.outcome)
                }))
                .unwrap_or("failure")
            };
            record.outcome = status.to_owned();
            if let Some(error) = &record.coverage_error {
                crate::output::error_line(format_args!("case {} coverage: {error}", index + 1));
            }
            crate::output::line(format_args!(
                "{}",
                case_line(
                    (index + 1) as usize,
                    status,
                    record.new_region_entries,
                    record.new_semantic_targets,
                    corpus.len()
                )
            ));
            report.completed_cases += 1;
            report.covered_region_entries = coverage.count();
            report.covered_semantic_targets = semantic_coverage.len();
            report.corpus_size = corpus.len();
            report.timing.record(&record.timing);
            report.results.push(record);
            report.storage_usage = Some(budget.usage()?);
            report.timing.total_ns = elapsed_ns(started);
            let report_started = Instant::now();
            lab::write_json(&out.join("guided.json"), &report)?;
            report.timing.report_ns += elapsed_ns(report_started);
            if report.storage_limited {
                break;
            }
        }
        budget.check()?;
        Ok(())
    })();
    if let Err(error) = campaign {
        report.storage_limited |= is_storage_stop(&error);
        report.stop_reason = Some(format!("{error:#}"));
        crate::output::error_line(format_args!("{error:#}"));
    }
    match budget.usage() {
        Ok(usage) => report.storage_usage = Some(usage),
        Err(error) => {
            report.stop_reason = Some(format!("Storage accounting failed: {error:#}"));
            crate::output::error_line(format_args!("{error:#}"));
        }
    }
    lab::write_json(
        &out.join("decisions.json"),
        &DecisionLog {
            schema: 1,
            policy: settings.policy,
            feature_version: FEATURE_VERSION.to_owned(),
            policy_blake3,
            mask: settings.mask.clone(),
            policy_actions_blake3: actions_blake3.clone(),
            policy_adapter_blake3: adapter_blake3.clone(),
            decisions,
        },
    )?;
    report.policy_calls = adapter_calls;
    report.decisions = Some(out.join("decisions.json"));
    report.complete =
        report.completed_cases == report.requested_cases && report.stop_reason.is_none();
    report.passed = report.complete
        && report.failed_cases == 0
        && report.coverage_failures == 0
        && !corpus.is_empty();
    report.outcome = if report.passed {
        lab::Outcome::Pass
    } else {
        lab::Outcome::Unverified
    };
    report.detail = report_detail(&report);
    let entries = match compiler {
        Some(compiler) if coverage.count() > 0 => compiler.mapping.entries(&coverage)?,
        _ => Default::default(),
    };
    lab::write_json(
        &out.join("region-entries.json"),
        &serde_json::json!({"entries": entries}),
    )?;
    report.timing.total_ns = elapsed_ns(started);
    let report_started = Instant::now();
    lab::write_json(&out.join("guided.json"), &report)?;
    report.timing.report_ns += elapsed_ns(report_started);
    report.timing.total_ns = elapsed_ns(started);
    lab::write_json(&out.join("timing.json"), &report.timing)?;
    crate::output::line(format_args!(
        "Report: {}",
        out.join("guided.json").display()
    ));
    Ok(report.passed)
}

/// The first observation outcome that is not a pass.
fn first_non_pass(outcomes: impl IntoIterator<Item = lab::Outcome>) -> Option<&'static str> {
    outcomes
        .into_iter()
        .find(|outcome| *outcome != lab::Outcome::Pass)
        .map(|outcome| outcome.label())
}

#[test]
fn the_round_robin_policy_keeps_the_previous_choice() {
    let corpus = policy_corpus();
    assert_eq!(
        choose_parent(Policy::RoundRobin, 1, 1, &corpus)
            .expect("The policy chooses a parent")
            .parent,
        Some(10)
    );
    assert_eq!(
        choose_parent(Policy::RoundRobin, 2, 1, &corpus)
            .expect("The policy chooses a parent")
            .parent,
        Some(20)
    );
}

#[test]
fn the_seeded_random_policy_is_stable_and_eligible() {
    let corpus = policy_corpus();
    for trial in [1, 2, 3, 5, 6, 7] {
        let first = choose_parent(Policy::SeededRandom, trial, 7, &corpus)
            .expect("The seeded policy chooses a parent");
        let repeat = choose_parent(Policy::SeededRandom, trial, 7, &corpus)
            .expect("The seeded policy repeats its parent");
        assert_eq!(first.parent, repeat.parent);
        assert!(matches!(first.parent, Some(10) | Some(20)));
    }
    let fresh =
        choose_parent(Policy::SeededRandom, 4, 7, &corpus).expect("The seeded policy explores");
    assert_eq!(fresh.action, "fresh");
    assert_eq!(fresh.parent, None);
}

#[test]
fn the_external_policy_ranks_eligible_actions() {
    let corpus = policy_corpus();
    let actions = PolicyActions {
        schema: 1,
        kind: "guided-policy-actions".to_owned(),
        actions: vec![ActionTrial {
            trial: 1,
            timeout: false,
            candidates: vec![
                ActionCandidate {
                    action: "mutate".to_owned(),
                    parent: Some(10),
                    score: Some(serde_json::json!(0.5)),
                },
                ActionCandidate {
                    action: "mutate".to_owned(),
                    parent: Some(20),
                    score: Some(serde_json::json!(0.9)),
                },
                ActionCandidate {
                    action: "mutate".to_owned(),
                    parent: Some(99),
                    score: Some(serde_json::json!(1.0)),
                },
            ],
        }],
    };
    let choice = choose_parent_with(Policy::External, 1, 1, &corpus, Some(&actions))
        .expect("The external policy chooses a parent");
    assert_eq!(choice.action, "mutate");
    assert_eq!(choice.parent, Some(20));
    assert_eq!(choice.reason, "external");
}

#[test]
fn the_external_policy_falls_back_on_invalid_actions() {
    let corpus = policy_corpus();
    let actions = PolicyActions {
        schema: 1,
        kind: "guided-policy-actions".to_owned(),
        actions: vec![ActionTrial {
            trial: 1,
            timeout: false,
            candidates: vec![
                ActionCandidate {
                    action: "mutate".to_owned(),
                    parent: Some(99),
                    score: Some(serde_json::json!(0.9)),
                },
                ActionCandidate {
                    action: "mutate".to_owned(),
                    parent: Some(10),
                    score: Some(serde_json::json!("NaN")),
                },
            ],
        }],
    };
    let choice = choose_parent_with(Policy::External, 1, 1, &corpus, Some(&actions))
        .expect("The external policy falls back");
    assert_eq!(choice.parent, Some(10));
    assert!(choice.reason.starts_with("fallback:"), "{}", choice.reason);
}

#[test]
fn the_external_policy_falls_back_on_a_timeout() {
    let corpus = policy_corpus();
    let actions = PolicyActions {
        schema: 1,
        kind: "guided-policy-actions".to_owned(),
        actions: vec![ActionTrial {
            trial: 1,
            timeout: true,
            candidates: vec![],
        }],
    };
    let choice = choose_parent_with(Policy::External, 1, 1, &corpus, Some(&actions))
        .expect("The external policy falls back");
    assert_eq!(choice.parent, Some(10));
    assert_eq!(choice.reason, "fallback:adapter-timeout");
}

#[test]
fn the_external_policy_falls_back_without_actions() {
    let corpus = policy_corpus();
    let choice = choose_parent_with(Policy::External, 1, 1, &corpus, None)
        .expect("The external policy falls back");
    assert_eq!(choice.parent, Some(10));
    assert_eq!(choice.reason, "fallback:missing-actions");
}

#[test]
fn the_external_policy_keeps_the_live_fallback_reason() {
    let corpus = policy_corpus();
    let choice = choose_parent_with_fallback(
        Policy::External,
        1,
        1,
        &corpus,
        None,
        Some("adapter-timeout"),
    )
    .expect("The external policy falls back");
    assert_eq!(choice.parent, Some(10));
    assert_eq!(choice.reason, "fallback:adapter-timeout");
}

#[cfg(all(test, unix))]
fn adapter_script(directory: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = directory.join("adapter.sh");
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).unwrap();
    path
}

#[cfg(all(test, unix))]
fn adapter_budget(directory: &Path) -> StorageBudget {
    StorageBudget::new(
        directory,
        StorageLimits {
            max_bytes: 2 * 1024 * 1024,
            min_free_bytes: 0,
        },
    )
    .unwrap()
}

#[cfg(unix)]
#[test]
fn a_live_adapter_supplies_a_trial() {
    let directory = tempfile::tempdir().unwrap();
    let out = directory.path().join("out");
    fs::create_dir(&out).unwrap();
    let script = adapter_script(
        directory.path(),
        r#"printf '%s' '{"trial":1,"candidates":[{"action":"mutate","parent":10,"score":0.5}]}' > "$2""#,
    );
    let budget = adapter_budget(&out);
    let run = run_adapter(
        &script,
        &serde_json::json!({"trial": 1}),
        1,
        &out,
        &budget,
        Duration::from_secs(5),
    );
    assert_eq!(run.outcome, "adapter-response");
    let actions = run.actions.expect("The adapter supplies an action");
    assert_eq!(actions.actions.len(), 1);
    assert!(run.request.unwrap().is_file());
    assert!(run.response.unwrap().is_file());
}

#[cfg(unix)]
#[test]
fn a_live_adapter_timeout_falls_back() {
    let directory = tempfile::tempdir().unwrap();
    let out = directory.path().join("out");
    fs::create_dir(&out).unwrap();
    let script = adapter_script(directory.path(), "sleep 5");
    let budget = adapter_budget(&out);
    let run = run_adapter(
        &script,
        &serde_json::json!({"trial": 1}),
        1,
        &out,
        &budget,
        Duration::from_millis(50),
    );
    assert_eq!(run.outcome, "adapter-timeout");
    assert_eq!(run.fallback.as_deref(), Some("adapter-timeout"));
}

#[cfg(unix)]
#[test]
fn a_missing_live_adapter_is_unavailable() {
    let directory = tempfile::tempdir().unwrap();
    let out = directory.path().join("out");
    fs::create_dir(&out).unwrap();
    let budget = adapter_budget(&out);
    let run = run_adapter(
        &directory.path().join("absent"),
        &serde_json::json!({"trial": 1}),
        1,
        &out,
        &budget,
        Duration::from_secs(1),
    );
    assert_eq!(run.outcome, "adapter-unavailable");
    assert_eq!(run.fallback.as_deref(), Some("adapter-unavailable"));
}

#[cfg(unix)]
#[test]
fn a_malformed_live_response_falls_back() {
    let directory = tempfile::tempdir().unwrap();
    let out = directory.path().join("out");
    fs::create_dir(&out).unwrap();
    let script = adapter_script(directory.path(), r#"printf '%s' 'not-json' > "$2""#);
    let budget = adapter_budget(&out);
    let run = run_adapter(
        &script,
        &serde_json::json!({"trial": 1}),
        1,
        &out,
        &budget,
        Duration::from_secs(5),
    );
    assert_eq!(run.outcome, "adapter-invalid-response");
    assert_eq!(run.fallback.as_deref(), Some("adapter-invalid-response"));
}

#[cfg(unix)]
#[test]
fn a_live_response_for_another_trial_falls_back() {
    let directory = tempfile::tempdir().unwrap();
    let out = directory.path().join("out");
    fs::create_dir(&out).unwrap();
    let script = adapter_script(
        directory.path(),
        r#"printf '%s' '{"trial":2,"candidates":[]}' > "$2""#,
    );
    let budget = adapter_budget(&out);
    let run = run_adapter(
        &script,
        &serde_json::json!({"trial": 1}),
        1,
        &out,
        &budget,
        Duration::from_secs(5),
    );
    assert_eq!(run.outcome, "adapter-trial-mismatch");
    assert_eq!(run.fallback.as_deref(), Some("adapter-trial-mismatch"));
}

#[test]
fn a_valid_action_file_loads_with_its_digest() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("actions.json");
    fs::write(
        &path,
        r#"{"schema":1,"kind":"guided-policy-actions","actions":[]}"#,
    )
    .unwrap();
    let (actions, digest) = load_actions(&path).expect("The action file loads");
    assert!(actions.actions.is_empty());
    assert_eq!(digest.len(), 64);
}

#[test]
fn an_action_file_with_a_changed_kind_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("actions.json");
    fs::write(&path, r#"{"schema":1,"kind":"other","actions":[]}"#).unwrap();
    assert!(load_actions(&path).is_err());
}

#[test]
fn the_external_policy_falls_back_on_an_invalid_action() {
    let corpus = policy_corpus();
    let actions = PolicyActions {
        schema: 1,
        kind: "guided-policy-actions".to_owned(),
        actions: vec![ActionTrial {
            trial: 1,
            timeout: false,
            candidates: vec![ActionCandidate {
                action: "replace".to_owned(),
                parent: Some(10),
                score: Some(serde_json::json!(1.0)),
            }],
        }],
    };
    let choice = choose_parent_with(Policy::External, 1, 1, &corpus, Some(&actions))
        .expect("The external policy falls back");
    assert_eq!(choice.parent, Some(10));
    assert_eq!(choice.reason, "fallback:invalid-action");
}

#[test]
fn the_novelty_policy_chooses_the_higher_score() {
    let corpus = policy_corpus();
    let choice =
        choose_parent(Policy::NoveltyPerCost, 1, 1, &corpus).expect("The policy chooses a parent");
    assert_eq!(choice.parent, Some(20));
}

#[test]
fn exploration_trials_choose_a_fresh_case() {
    let corpus = policy_corpus();
    let choice = choose_parent(Policy::NoveltyPerCost, 4, 1, &corpus)
        .expect("The policy chooses a fresh case");
    assert_eq!(choice.action, "fresh");
    assert_eq!(choice.parent, None);
}

#[test]
fn the_frozen_scorer_uses_its_declared_weights() {
    let corpus = frozen_policy_corpus();
    assert_eq!(
        choose_parent(Policy::FrozenLinear, 1, 1, &corpus)
            .expect("The frozen scorer chooses a parent")
            .parent,
        Some(20)
    );
    assert_eq!(
        choose_parent(Policy::NoveltyPerCost, 1, 1, &corpus)
            .expect("The novelty scorer chooses a parent")
            .parent,
        Some(10)
    );
}

#[cfg(test)]
fn frozen_policy_corpus() -> Vec<CorpusCase> {
    let source = case::generate(1, 8);
    vec![
        CorpusCase {
            index: 10,
            case: source.clone(),
            new_regions: 1,
            new_targets: 0,
            total_ns: 1_000_000,
        },
        CorpusCase {
            index: 20,
            case: source,
            new_regions: 2,
            new_targets: 0,
            total_ns: 1_000_000_000,
        },
    ]
}

#[test]
fn retained_external_digests_match_the_current_rule() {
    for path in [
        "validation/guided/external/decisions.json",
        "validation/guided/external-adapter/decisions.json",
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
        let log: DecisionLog = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            log.policy_blake3,
            policy_blake3(
                log.policy,
                log.policy_actions_blake3.as_deref(),
                log.policy_adapter_blake3.as_deref(),
            )
            .unwrap(),
            "{}",
            path.display()
        );
    }
}

#[test]
fn a_decision_replay_rejects_a_changed_corpus() {
    let corpus = policy_corpus();
    let choice =
        choose_parent(Policy::NoveltyPerCost, 1, 1, &corpus).expect("The policy chooses a parent");
    let decision = Decision {
        trial: 1,
        action: choice.action.clone(),
        parent: choice.parent,
        reason: choice.reason.clone(),
        observation_blake3: choice.observation_blake3.clone(),
        ..Default::default()
    };
    let replay = replay_decision(
        std::slice::from_ref(&decision),
        1,
        Policy::NoveltyPerCost,
        1,
        &corpus,
        None,
    )
    .expect("The decision replays");
    assert_eq!(replay.parent, Some(20));
    let mut changed = corpus.clone();
    changed[1].new_regions = 0;
    assert!(
        replay_decision(&[decision], 1, Policy::NoveltyPerCost, 1, &changed, None).is_err()
    );
}

#[cfg(test)]
fn policy_corpus() -> Vec<CorpusCase> {
    let source = case::generate(1, 8);
    vec![
        CorpusCase {
            index: 10,
            case: source.clone(),
            new_regions: 1,
            new_targets: 0,
            total_ns: 1_000_000,
        },
        CorpusCase {
            index: 20,
            case: source,
            new_regions: 3,
            new_targets: 0,
            total_ns: 1_000_000,
        },
    ]
}

#[test]
fn a_failed_trial_names_its_first_outcome() {
    assert_eq!(
        first_non_pass([lab::Outcome::Pass, lab::Outcome::Timeout]),
        Some("timeout")
    );
    assert_eq!(
        first_non_pass([lab::Outcome::Mismatch, lab::Outcome::Timeout]),
        Some("mismatch")
    );
    assert_eq!(first_non_pass([lab::Outcome::Pass]), None);
    assert_eq!(first_non_pass([]), None);
}

fn preserve_failure(
    out: &Path,
    name: &str,
    input: &Path,
    result: &Path,
    has_report: bool,
    execution: &ProcessOutput,
) -> Result<PathBuf> {
    let failure = out.join("failures").join(name);
    copy_bundle(if has_report { result } else { input }, &failure)?;
    lab::write_json(&failure.join("execution.json"), execution)?;
    Ok(failure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_compiler_fault_names_the_path() {
        let directory = tempfile::tempdir().unwrap();
        let out = directory.path().join("guided");
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let fault = directory.path().join("absent-fault.sh");
        let result = run(
            &manifest,
            &out,
            Settings {
                cases: 1,
                seed: 1,
                size: 8,
                generation: GenerationProfile::Scalar,
                mask: None,
                timeout_ms: 10_000,
                max_reduction_evaluations: 1,
                storage_limits: StorageLimits {
                    max_bytes: 2 * 1024 * 1024 * 1024,
                    min_free_bytes: 0,
                },
                cache: CacheSettings {
                    min_free_bytes: 0,
                    ..Default::default()
                },
                semantic_budget: 0,
                retention: Retention::CompilerRegion,
                policy: Policy::RoundRobin,
                policy_actions: None,
                policy_adapter: None,
                policy_timeout_ms: 5000,
                policy_budget: None,
                replay_decisions: None,
                compiler_fault: Some(fault.clone()),
            },
        );
        assert!(result.is_err());
        assert!(format!("{:#}", result.unwrap_err()).contains(&fault.display().to_string()));
        assert!(!out.exists());
    }

    #[test]
    fn semantic_retention_without_search_refuses_before_output_creation() {
        let directory = tempfile::tempdir().unwrap();
        let out = directory.path().join("guided");
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let result = run(
            &manifest,
            &out,
            Settings {
                cases: 1,
                seed: 1,
                size: 8,
                generation: GenerationProfile::Scalar,
                mask: None,
                timeout_ms: 10_000,
                max_reduction_evaluations: 1,
                storage_limits: StorageLimits {
                    max_bytes: 2 * 1024 * 1024 * 1024,
                    min_free_bytes: 0,
                },
                cache: CacheSettings {
                    min_free_bytes: 0,
                    ..Default::default()
                },
                semantic_budget: 0,
                retention: Retention::Semantic,
                policy: Policy::RoundRobin,
                policy_actions: None,
                policy_adapter: None,
                policy_timeout_ms: 5000,
                policy_budget: None,
                replay_decisions: None,
                compiler_fault: None,
            },
        );
        assert!(result.is_err());
        assert!(!out.exists());
    }

    #[test]
    #[ignore = "Needs cargo-llvm-cov, LLVM coverage tools, and a real instrumented build"]
    fn retention_policies_preserve_first_retained_baselines() {
        let directory = tempfile::tempdir().unwrap();
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        for (name, retention, semantic_budget) in [
            ("regions", Retention::CompilerRegion, 0),
            ("both-zero", Retention::Both, 0),
            ("semantic", Retention::Semantic, 1),
            ("both", Retention::Both, 1),
        ] {
            let out = directory.path().join(name);
            assert!(
                run(
                    &manifest,
                    &out,
                    Settings {
                        cases: 2,
                        seed: 1,
                        size: 8,
                        generation: GenerationProfile::Scalar,
                        mask: None,
                        timeout_ms: 10_000,
                        max_reduction_evaluations: 1,
                        storage_limits: StorageLimits {
                            max_bytes: 2 * 1024 * 1024 * 1024,
                            min_free_bytes: 0,
                        },
                        cache: CacheSettings {
                            directory: Some(directory.path().join("cache")),
                            min_free_bytes: 0,
                            ..Default::default()
                        },
                        semantic_budget,
                        retention,
                        policy: Policy::RoundRobin,
                        policy_actions: None,
                        policy_adapter: None,
                        policy_timeout_ms: 5000,
                        policy_budget: None,
                        replay_decisions: None,
                        compiler_fault: None,
                    },
                )
                .unwrap(),
                "{name}"
            );
            let report: serde_json::Value =
                serde_json::from_slice(&fs::read(out.join("guided.json")).unwrap()).unwrap();
            let first = &report["results"][0];
            assert_eq!(first["retained"], true, "{name}");
            assert!(first["new_region_entries"].as_u64().unwrap() > 0, "{name}");
            assert_eq!(
                report["baseline_region_entries"], first["new_region_entries"],
                "{name}"
            );
            assert_eq!(
                report["baseline_semantic_targets"], first["new_semantic_targets"],
                "{name}"
            );
            assert!(
                report["covered_region_entries"].as_u64().unwrap()
                    > report["baseline_region_entries"].as_u64().unwrap(),
                "{name}"
            );
            if semantic_budget > 0 {
                assert!(
                    report["covered_semantic_targets"].as_u64().unwrap()
                        > report["baseline_semantic_targets"].as_u64().unwrap(),
                    "{name}"
                );
            }
        }
    }

    use super::Retention;

    #[test]
    fn each_retention_policy_keeps_its_own_criterion() {
        assert!(Retention::CompilerRegion.retains(1, 0));
        assert!(!Retention::CompilerRegion.retains(0, 3));
        assert!(Retention::Semantic.retains(0, 3));
        assert!(!Retention::Semantic.retains(4, 0));
        assert!(Retention::Both.retains(1, 0));
        assert!(Retention::Both.retains(0, 1));
        assert!(!Retention::Both.retains(0, 0));
        assert!(!Retention::CompilerRegion.includes_semantic());
        assert!(Retention::Semantic.includes_semantic());
        assert!(Retention::Both.includes_semantic());
    }

    #[test]
    fn a_guided_pass_names_its_cases_and_entries() {
        let report = Report {
            passed: true,
            passed_cases: 2,
            corpus_size: 2,
            covered_region_entries: 11,
            ..Default::default()
        };
        let detail = report_detail(&report).expect("A pass names its counts");
        assert!(detail.contains("2 guided cases passed"), "{detail}");
        assert!(detail.contains("2 cases"), "{detail}");
        assert!(detail.contains("11 region entries"), "{detail}");
        assert!(detail.ends_with('.'), "{detail}");
        assert_eq!(detail.matches('.').count(), 1, "{detail}");
        let single = Report {
            passed: true,
            passed_cases: 1,
            corpus_size: 1,
            covered_region_entries: 1,
            ..Default::default()
        };
        let detail = report_detail(&single).expect("One case names itself");
        assert!(detail.contains("1 guided case passed"), "{detail}");
        assert!(detail.contains("1 case"), "{detail}");
        assert!(detail.contains("1 region entry"), "{detail}");
    }

    #[test]
    fn a_guided_stop_names_its_cause() {
        let stopped = Report {
            stop_reason: Some("The budget ended".to_owned()),
            ..Default::default()
        };
        assert_eq!(
            report_detail(&stopped),
            Some("The budget ended.".to_owned())
        );
        let already = Report {
            stop_reason: Some("The budget ended.".to_owned()),
            ..Default::default()
        };
        assert_eq!(
            report_detail(&already),
            Some("The budget ended.".to_owned())
        );
        let failed = Report {
            results: vec![Trial {
                index: 0,
                seed: 0,
                parent: None,
                passed: false,
                outcome: "timeout".to_owned(),
                retained: false,
                new_region_entries: 0,
                total_region_entries: 0,
                new_semantic_targets: 0,
                total_semantic_targets: 0,
                bundle: None,
                failure: None,
                coverage_error: None,
                report_error: None,
                reduction: None,
                artifacts_removed: false,
                timing: TrialTiming::default(),
            }],
            ..Default::default()
        };
        assert_eq!(
            report_detail(&failed),
            Some("The guided campaign ended with timeout.".to_owned())
        );
        let mut counted = failed;
        counted.requested_cases = 2;
        counted.passed_cases = 1;
        assert_eq!(
            report_detail(&counted),
            Some(
                "The guided campaign ended with timeout, and 1 of 2 cases did not pass.".to_owned()
            )
        );
        assert_eq!(report_detail(&Report::default()), None);
    }

    #[test]
    fn a_retained_decision_rejects_another_mask_or_parent() {
        let mask = OperationMask::from_names(["xor"]).unwrap();
        let observation = observation_hash(Policy::RoundRobin, 0, 1, &[]).unwrap();
        let mut decision = Decision {
            trial: 0,
            action: "fresh".to_owned(),
            reason: "fresh".to_owned(),
            observation_blake3: observation,
            mask_digest: Some("0".repeat(64)),
            ..Default::default()
        };
        assert!(replay_decision(
            &[decision.clone()],
            0,
            Policy::RoundRobin,
            1,
            &[],
            Some(&mask)
        )
        .is_err());
        decision.mask_digest = Some(mask.digest().to_owned());
        decision.action = "mutate".to_owned();
        decision.parent = Some(9);
        assert!(replay_decision(
            &[decision],
            0,
            Policy::RoundRobin,
            1,
            &[],
            Some(&mask)
        )
        .is_err());
    }

    #[test]
    fn the_retention_value_serializes_as_a_kebab_case_name() {
        assert_eq!(
            serde_json::to_string(&Retention::CompilerRegion).unwrap(),
            "\"compiler-region\""
        );
        assert_eq!(
            serde_json::from_str::<Retention>("\"both\"").unwrap(),
            Retention::Both
        );
    }
}
