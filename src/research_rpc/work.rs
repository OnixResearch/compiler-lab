use super::protocol::{self, DEFAULT_TIMEOUT_MS, TARGETS};
use crate::lab::{self, Lane, Outcome, RunConfig};
use anyhow::{Context, Result, ensure};
use compiler_lab::{
    case::{Case, GenerationProfile, generate_with_profile},
    process::with_request_control,
    storage::{StorageBudget, StorageLimits},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{BufReader, Read},
    path::{Path, PathBuf},
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

pub(super) const REQUEST_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const SESSION_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Serialize)]
pub(super) struct Target {
    lane: String,
    compiler: String,
}

impl Target {
    pub(super) fn new(lane: String, compiler: String) -> Result<Self> {
        ensure!(TARGETS.contains(&(lane.as_str(), compiler.as_str())), "unsupported lane and compiler pair");
        Ok(Self { lane, compiler })
    }

    fn config(&self, timeout_ms: u64) -> RunConfig {
        let mut config = RunConfig { timeout_ms, ..RunConfig::default() };
        match self.lane.as_str() {
            "clif" => config.lane = Lane::Clif,
            "c" => {
                config.lane = Lane::C;
                config.c_compiler.clone_from(&self.compiler);
            }
            "cpp" => {
                config.lane = Lane::Cpp;
                config.cpp_compiler.clone_from(&self.compiler);
            }
            _ => unreachable!("validated target"),
        }
        config
    }
}

pub(super) enum Job {
    Generate { seed: u64, size: usize, generation: GenerationProfile },
    Compare { case: Case, target: Target, timeout_ms: u64 },
    Replay { bundle: PathBuf, target: Target, timeout_ms: u64 },
}

impl Job {
    pub(super) fn timeout_ms(&self) -> u64 {
        match self {
            Self::Generate { .. } => DEFAULT_TIMEOUT_MS,
            Self::Compare { timeout_ms, .. } | Self::Replay { timeout_ms, .. } => *timeout_ms,
        }
    }
}

pub(super) struct Control {
    cancelled: AtomicBool,
    deadline: Instant,
}

impl Control {
    pub(super) fn new(timeout_ms: u64) -> Arc<Self> {
        Arc::new(Self {
            cancelled: AtomicBool::new(false),
            deadline: Instant::now() + Duration::from_millis(timeout_ms),
        })
    }

    pub(super) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub(super) fn stop_reason(&self) -> Option<&'static str> {
        if self.cancelled.load(Ordering::Relaxed) {
            Some("cancelled")
        } else if Instant::now() >= self.deadline {
            Some("timeout")
        } else {
            None
        }
    }

    fn check(&self) -> Result<()> {
        if let Some(reason) = self.stop_reason() {
            anyhow::bail!("request stopped: {reason}");
        }
        Ok(())
    }
}

pub(super) struct Finished {
    pub result: Complete,
    pub bytes: u64,
}

#[derive(Serialize)]
pub(super) struct Complete {
    outcome: &'static str,
    pub target: Target,
    pub timeout_ms: u64,
    case: Value,
    expected: Vec<String>,
    observations: Vec<WireObservation>,
    compiler_identity: Option<CompilerIdentity>,
}

#[derive(Deserialize)]
struct Summary {
    outcome: Outcome,
    expected: Vec<u64>,
    observations: Vec<Observation>,
}

#[derive(Deserialize)]
struct Observation {
    backend: String,
    phase: String,
    outcome: Outcome,
    values: Option<Vec<u64>>,
}

#[derive(Serialize)]
struct WireObservation {
    backend: String,
    phase: String,
    outcome: &'static str,
    values: Option<Vec<String>>,
}

#[derive(Serialize)]
struct CompilerIdentity {
    blake3: Option<String>,
    version: Option<&'static str>,
}

pub(super) fn run(job: Job, root: &Path, control: Arc<Control>, max_bytes: u64) -> Result<Finished> {
    let budget = StorageBudget::new(root, StorageLimits { max_bytes, min_free_bytes: 0 })?;
    budget.check()?;
    let check = Arc::clone(&control);
    let result = with_request_control(move || check.check(), budget.clone(), || {
        control.check()?;
        execute(job, root, &control)
    })?;
    control.check()?;
    Ok(Finished { result, bytes: budget.check()?.used_bytes })
}

fn execute(job: Job, root: &Path, control: &Control) -> Result<Complete> {
    let bundle = root.join("bundle");
    let timeout_ms = job.timeout_ms();
    let (case, target) = match job {
        Job::Generate { seed, size, generation } => {
            let case = generate_with_profile(seed, size, generation);
            let target = Target::new("clif".into(), "cranelift".into())?;
            let config = RunConfig { generation, ..target.config(timeout_ms) };
            lab::reserve_directory(&bundle)?;
            lab::save_bundle(&bundle, &case, &config, None)?;
            return Ok(Complete {
                outcome: "generated",
                target,
                timeout_ms,
                case: protocol::encode_case(&case)?,
                expected: protocol::words(&case.expected()),
                observations: Vec::new(),
                compiler_identity: None,
            });
        }
        Job::Compare { case, target, .. } => {
            let input = root.join("input");
            fs::create_dir(&input)?;
            lab::write_json(&input.join("case.json"), &case)?;
            lab::write_json(&input.join("config.json"), &target.config(timeout_ms))?;
            control.check()?;
            lab::replay(&input, &bundle)?;
            fs::remove_dir_all(input)?;
            (case, target)
        }
        Job::Replay { bundle: source, target, .. } => {
            let case = read_json(&source.join("case.json"))?;
            control.check()?;
            let result = lab::replay(&source, &bundle);
            // Core replay writes its unverified identity report before it returns an error.
            // Preserve that verdict and leave other harness errors as protocol errors.
            if let Err(error) = result {
                let summary = read_json::<Summary>(&bundle.join("report.json"));
                if !summary.is_ok_and(|summary| {
                    summary.observations.iter().any(|item| item.backend == "clif-replay-identity")
                }) {
                    return Err(error);
                }
            }
            (case, target)
        }
    };
    control.check()?;
    let summary: Summary = read_json(&bundle.join("report.json"))?;
    let compiler_identity = if target.lane == "clif" {
        Some(CompilerIdentity { blake3: None, version: Some(cranelift_codegen::VERSION) })
    } else {
        let tools = bundle.join("tools.json");
        if tools.is_file() {
            #[derive(Deserialize)]
            struct ToolRecord { blake3: Option<String> }
            let mut records: std::collections::BTreeMap<String, ToolRecord> = read_json(&tools)?;
            let key = if target.lane == "c" { "c-selected" } else { "cpp-selected" };
            records.remove(key).map(|record| CompilerIdentity {
                blake3: record.blake3,
                version: None,
            })
        } else {
            None
        }
    };
    Ok(Complete {
        outcome: summary.outcome.label(),
        target,
        timeout_ms,
        case: protocol::encode_case(&case)?,
        expected: protocol::words(&summary.expected),
        observations: summary.observations.into_iter().map(|item| WireObservation {
            backend: item.backend,
            phase: item.phase,
            outcome: item.outcome.label(),
            values: item.values.as_deref().map(protocol::words),
        }).collect(),
        compiler_identity,
    })
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let file = File::open(path).with_context(|| format!("Open {}", path.display()))?;
    ensure!(file.metadata()?.len() <= REQUEST_BYTES, "evidence exceeds the request limit");
    Ok(serde_json::from_reader(BufReader::new(file.take(REQUEST_BYTES + 1)))?)
}
