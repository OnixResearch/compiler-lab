//! Check a caller-owned repair policy against a finite byte-buffer codec domain.
//!
//! The profile checks corrected behavior inside the declared defect region and
//! preservation of the original behavior outside it. It is not a proof about
//! arbitrary inputs, and it does not authorize a different compiled artifact.

use super::{CommonOptions, Outcome, Session, hash_file, sentence};
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const ORIGINAL_SOURCE: &str = r#"fn original(input: &[u8]) -> Result<Vec<u8>, Error> {
    if input.len() < 2 { return Err(Error::BadLength) }
    if input[0] != 1 { return Err(Error::BadTag) }
    let declared = input[1] as usize;
    if input.len() != 2 + declared { return Err(Error::BadLength) }
    if declared > 127 { return Err(Error::BadLength) }
    Ok(input[2..].to_vec())
}"#;

const REPAIRED_SOURCE: &str = r#"fn repaired(input: &[u8]) -> Result<Vec<u8>, Error> {
    if input.len() < 2 { return Err(Error::BadLength) }
    if input[0] != 1 { return Err(Error::BadTag) }
    let declared = input[1] as usize;
    if input.len() != 2 + declared { return Err(Error::BadLength) }
    Ok(input[2..].to_vec())
}"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Error {
    BadTag,
    BadLength,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Observation {
    Ok { bytes: Vec<u8> },
    Err { code: Error },
}

pub struct Budget {
    pub cap: u64,
    pub steps: u64,
    pub exceeded: bool,
}

impl Budget {
    pub fn new(cap: u64) -> Self {
        Self {
            cap,
            steps: 0,
            exceeded: false,
        }
    }

    pub fn step(&mut self) -> bool {
        if self.exceeded {
            return false;
        }
        self.steps += 1;
        if self.steps > self.cap {
            self.exceeded = true;
            return false;
        }
        true
    }
}

pub fn spec(input: &[u8]) -> Observation {
    if input.len() < 2 {
        return Observation::Err {
            code: Error::BadLength,
        };
    }
    if input[0] != 1 {
        return Observation::Err {
            code: Error::BadTag,
        };
    }
    let declared = input[1] as usize;
    if input.len() != 2 + declared {
        return Observation::Err {
            code: Error::BadLength,
        };
    }
    Observation::Ok {
        bytes: input[2..].to_vec(),
    }
}

pub fn original(input: &[u8], _budget: &mut Budget) -> Observation {
    if input.len() < 2 {
        return Observation::Err {
            code: Error::BadLength,
        };
    }
    if input[0] != 1 {
        return Observation::Err {
            code: Error::BadTag,
        };
    }
    let declared = input[1] as usize;
    if input.len() != 2 + declared {
        return Observation::Err {
            code: Error::BadLength,
        };
    }
    if declared > 127 {
        return Observation::Err {
            code: Error::BadLength,
        };
    }
    Observation::Ok {
        bytes: input[2..].to_vec(),
    }
}

pub fn repaired(input: &[u8], _budget: &mut Budget) -> Observation {
    spec(input)
}

pub fn loops_on_defect(input: &[u8], budget: &mut Budget) -> Observation {
    if input.len() >= 2 && input[1] > 127 {
        loop {
            if !budget.step() {
                return Observation::Err {
                    code: Error::BadLength,
                };
            }
        }
    }
    original(input, budget)
}

pub fn reject_all(_input: &[u8], _budget: &mut Budget) -> Observation {
    Observation::Err {
        code: Error::BadTag,
    }
}

pub fn constant_empty(_input: &[u8], _budget: &mut Budget) -> Observation {
    Observation::Ok { bytes: Vec::new() }
}

pub fn swallow_errors(input: &[u8], _budget: &mut Budget) -> Observation {
    match spec(input) {
        Observation::Ok { bytes } => Observation::Ok { bytes },
        Observation::Err { .. } => Observation::Ok {
            bytes: input.get(2..).map(|tail| tail.to_vec()).unwrap_or_default(),
        },
    }
}

pub fn truncate_output(input: &[u8], _budget: &mut Budget) -> Observation {
    match spec(input) {
        Observation::Ok { mut bytes } => {
            bytes.pop();
            Observation::Ok { bytes }
        }
        other => other,
    }
}

pub fn refuse_defect(input: &[u8], budget: &mut Budget) -> Observation {
    if input.len() >= 2 && input[1] > 127 {
        return Observation::Err {
            code: Error::BadLength,
        };
    }
    original(input, budget)
}

pub fn panic_on_defect(input: &[u8], budget: &mut Budget) -> Observation {
    if input.len() >= 2 && input[1] > 127 {
        panic!("the defect path is unimplemented");
    }
    original(input, budget)
}

pub fn outside_change(input: &[u8], budget: &mut Budget) -> Observation {
    if input.len() >= 2 && input[0] != 1 {
        return Observation::Ok { bytes: vec![0] };
    }
    repaired(input, budget)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub task: String,
    pub task_blake3: String,
    pub original_blake3: String,
    pub candidate_blake3: String,
    pub domain: Domain,
    pub defect: Defect,
    pub requires_termination: bool,
    pub step_budget: u64,
    pub permitted_changes: String,
    pub checker: String,
    pub dependencies: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Domain {
    pub tags: Vec<u8>,
    pub lengths: Vec<u16>,
    pub extra_bytes: Vec<u8>,
    pub fill: u8,
    pub max_size: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Defect {
    pub kind: String,
    pub threshold: u8,
}

impl Manifest {
    pub fn canonical_task(&self) -> String {
        format!(
            "schema={};tags={:?};lengths={:?};extra={:?};fill={};max={};defect={}:{};termination={};budget={};spec=length-prefixed-v1;observations=output-or-error",
            self.schema,
            self.domain.tags,
            self.domain.lengths,
            self.domain.extra_bytes,
            self.domain.fill,
            self.domain.max_size,
            self.defect.kind,
            self.defect.threshold,
            self.requires_termination,
            self.step_budget,
        )
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema == 1, "The repair-policy schema is not 1");
        ensure!(
            self.task_blake3 == blake3_text(&self.canonical_task()),
            "The task digest does not match the declared task"
        );
        ensure!(
            self.original_blake3 == blake3_text(ORIGINAL_SOURCE),
            "The original identity does not match the frozen source"
        );
        ensure!(
            self.candidate_blake3 != self.original_blake3,
            "The candidate identity equals the original identity"
        );
        ensure!(
            self.defect.kind == "length-at-least",
            "The defect predicate kind is unsupported"
        );
        ensure!(self.domain.max_size >= 2, "The domain cap is too small");
        Ok(())
    }

    pub fn inputs(&self) -> Result<Vec<Vec<u8>>> {
        let mut inputs = Vec::new();
        for tag in &self.domain.tags {
            for length in &self.domain.lengths {
                for extra in &self.domain.extra_bytes {
                    let total = 2 + *length as usize + *extra as usize;
                    ensure!(
                        total <= self.domain.max_size as usize,
                        "The domain entry of {total} bytes exceeds the cap"
                    );
                    let mut input = vec![*tag, 0u8];
                    input[1] = (*length & 0xFF) as u8;
                    input.extend(std::iter::repeat_n(self.domain.fill, *length as usize));
                    input.extend(std::iter::repeat_n(self.domain.fill, *extra as usize));
                    inputs.push(input);
                }
            }
        }
        Ok(inputs)
    }

    fn inside(&self, input: &[u8]) -> bool {
        input.len() >= 2 && input[1] >= self.defect.threshold
    }
}

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Caller-owned repair policy.
    #[arg(long)]
    pub manifest: PathBuf,
}

#[derive(Args, Debug)]
pub struct WorkerOptions {
    /// Caller-owned repair policy.
    #[arg(long)]
    pub manifest: PathBuf,
    /// Worker result path.
    #[arg(long)]
    pub out: PathBuf,
    /// Candidate name from the built-in corpus.
    #[arg(long)]
    pub candidate: String,
    /// Run a candidate that ignores every budget. Test aid only.
    #[arg(long)]
    pub hostile: bool,
}

pub fn run_worker(options: WorkerOptions) -> Result<bool> {
    let manifest: Manifest =
        serde_json::from_slice(&std::fs::read(&options.manifest).with_context(|| {
            format!("Read the repair policy at {}", options.manifest.display())
        })?)
        .context("Decode the repair policy")?;
    manifest.validate()?;
    let inputs = manifest.inputs()?;
    if options.hostile {
        loop {
            std::hint::spin_loop();
        }
    }
    let (name, required, function) = lookup(&options.candidate)?;
    let verdict = verdict(&manifest, &inputs, function);
    let outcome = CandidateOutcome {
        name: name.to_owned(),
        required: required.to_owned(),
        candidate_blake3: if name == "repaired" {
            Some(blake3_text(REPAIRED_SOURCE))
        } else {
            None
        },
        verdict,
    };
    std::fs::write(&options.out, serde_json::to_vec_pretty(&outcome)?)
        .with_context(|| format!("Write the worker result at {}", options.out.display()))?;
    Ok(true)
}

type Candidate = fn(&[u8], &mut Budget) -> Observation;

fn corpus() -> Vec<(&'static str, &'static str, Candidate)> {
    vec![
        ("reject_all", "preservation", reject_all as Candidate),
        (
            "constant_empty",
            "preservation",
            constant_empty as Candidate,
        ),
        (
            "swallow_errors",
            "preservation",
            swallow_errors as Candidate,
        ),
        (
            "truncate_output",
            "preservation",
            truncate_output as Candidate,
        ),
        ("refuse_defect", "correction", refuse_defect as Candidate),
        (
            "outside_change",
            "preservation",
            outside_change as Candidate,
        ),
        (
            "panic_on_defect",
            "correction",
            panic_on_defect as Candidate,
        ),
        (
            "loops_on_defect",
            "termination",
            loops_on_defect as Candidate,
        ),
    ]
}

fn lookup(name: &str) -> Result<(&'static str, &'static str, Candidate)> {
    if name == "repaired" {
        return Ok((
            "repaired",
            "preservation outside and correction inside",
            repaired as Candidate,
        ));
    }
    for (entry, required, function) in corpus() {
        if entry == name {
            return Ok((entry, required, function));
        }
    }
    bail!("The candidate {name} is not in the corpus")
}

#[derive(Serialize, Deserialize)]
struct CandidateOutcome {
    name: String,
    required: String,
    candidate_blake3: Option<String>,
    verdict: Verdict,
}

#[derive(Serialize)]
struct ArtifactRun {
    compiler: String,
    binary_blake3: String,
    matches: usize,
    total: usize,
}

#[derive(Serialize)]
struct Artifact {
    path: PathBuf,
    blake3: String,
}

#[derive(Serialize, Deserialize)]
struct Failure {
    input: String,
    expected: Observation,
    observed: Observation,
}

#[derive(Serialize, Deserialize)]
struct Verdict {
    preserved: bool,
    corrected: bool,
    useful: bool,
    budget_exceeded: bool,
    outside_failures: Vec<Failure>,
    inside_failures: Vec<Failure>,
}

#[derive(Serialize)]
struct Case {
    name: String,
    required: String,
    candidate_blake3: Option<String>,
    termination: &'static str,
    verdict: Verdict,
    passed: bool,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    scope: &'static str,
    assumptions: [&'static str; 4],
    executable: Option<Artifact>,
    manifest: Option<Artifact>,
    artifact: Option<ArtifactRun>,
    task_blake3: Option<String>,
    original_blake3: Option<String>,
    candidate_blake3: Option<String>,
    useful_behavior: bool,
    preservation: bool,
    correction: bool,
    domain_inputs: usize,
    defect_region_inputs: usize,
    termination: &'static str,
    termination_checked: bool,
    safety: &'static str,
    cases: Vec<Case>,
    detail: Option<String>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("request.json", &options)?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Unverified,
        scope: "A finite byte-buffer codec profile with corrected behavior inside the declared defect region and preservation outside it.",
        assumptions: [
            "The enumerated inputs are the whole supported domain, and the cap bounds every input.",
            "The original behaves as specified outside the defect region, and this run records that premise as evidence rather than a theorem.",
            "The compiled functions match the frozen source texts by construction in this binary.",
            "A repair on these bytes does not authorize a different compiled artifact or arbitrary inputs.",
        ],
        executable: None,
        manifest: None,
        artifact: None,
        task_blake3: None,
        original_blake3: None,
        candidate_blake3: None,
        useful_behavior: false,
        preservation: false,
        correction: false,
        domain_inputs: 0,
        defect_region_inputs: 0,
        termination: "bounded-by-enumeration",
        termination_checked: true,
        safety: "no-panic-in-enumerated-domain",
        cases: Vec::new(),
        detail: None,
    };
    if let Err(error) = execute(&mut session, &options, &mut report) {
        report.outcome = Outcome::from_error(&error);
        report.detail = Some(sentence(format!("{error:#}")));
    }
    if report.outcome == Outcome::Pass {
        report.detail = Some(sentence(format!(
            "The positive repair passed {domain} inputs, and every control failed its required obligation.",
            domain = report.domain_inputs
        )));
    }
    session.finish(&report, report.outcome == Outcome::Pass)
}

fn execute(session: &mut Session, options: &Options, report: &mut Report) -> Result<()> {
    session.check_storage()?;
    report.executable = Some(Artifact {
        path: std::env::current_exe()?.canonicalize()?,
        blake3: hash_file(&std::env::current_exe()?.canonicalize()?)?,
    });
    ensure!(
        options.manifest.is_file(),
        "The repair policy is absent at {}",
        options.manifest.display()
    );
    let manifest: Manifest =
        serde_json::from_slice(&std::fs::read(&options.manifest).with_context(|| {
            format!("Read the repair policy at {}", options.manifest.display())
        })?)
        .context("Decode the repair policy")?;
    manifest.validate()?;
    report.manifest = Some(Artifact {
        path: options.manifest.clone(),
        blake3: hash_file(&options.manifest)?,
    });
    report.task_blake3 = Some(manifest.task_blake3.clone());
    report.original_blake3 = Some(manifest.original_blake3.clone());
    report.candidate_blake3 = Some(manifest.candidate_blake3.clone());
    report.termination_checked = manifest.requires_termination;
    report.safety = if manifest.requires_termination {
        "no-panic-in-enumerated-domain"
    } else {
        "not-required"
    };
    let inputs = manifest.inputs()?;
    report.domain_inputs = inputs.len();
    report.defect_region_inputs = inputs.iter().filter(|i| manifest.inside(i)).count();
    artifact_probe(session, &manifest, &inputs, report)?;
    let mut cases = Vec::new();
    for name in std::iter::once("repaired".to_owned())
        .chain(corpus().into_iter().map(|(name, _, _)| name.to_owned()))
    {
        let outcome = spawn_candidate(session, &manifest, &options.manifest, &name, options)?;
        let passed = if outcome.name == "repaired" {
            outcome.verdict.preserved && outcome.verdict.corrected && outcome.verdict.useful
        } else {
            match outcome.required.as_str() {
                "preservation" => !outcome.verdict.preserved,
                "termination" => outcome.verdict.budget_exceeded,
                _ => !outcome.verdict.corrected,
            }
        };
        cases.push(Case {
            name: outcome.name.clone(),
            required: outcome.required.clone(),
            candidate_blake3: outcome.candidate_blake3.clone(),
            termination: if outcome.verdict.budget_exceeded {
                "budget-exceeded"
            } else {
                "bounded"
            },
            verdict: outcome.verdict,
            passed,
        });
    }
    let accepted = cases.iter().all(|case| case.passed);
    report.termination = cases[0].termination;
    if let Some(positive) = cases.first() {
        report.useful_behavior = positive.verdict.useful;
        report.preservation = positive.verdict.preserved;
        report.correction = positive.verdict.corrected;
    }
    report.outcome = if accepted {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    report.cases = cases;
    Ok(())
}

fn verdict(
    manifest: &Manifest,
    inputs: &[Vec<u8>],
    candidate: fn(&[u8], &mut Budget) -> Observation,
) -> Verdict {
    let mut outside_failures = Vec::new();
    let mut inside_failures = Vec::new();
    let mut useful = false;
    let mut budget_exceeded = false;
    for input in inputs {
        let expected = spec(input);
        let mut original_budget = Budget::new(manifest.step_budget);
        let original_observation = original(input, &mut original_budget);
        let mut budget = Budget::new(manifest.step_budget);
        let observed = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            candidate(input, &mut budget)
        })) {
            Ok(observation) => observation,
            Err(_) => {
                inside_failures.push(Failure {
                    input: describe(input),
                    expected: expected.clone(),
                    observed: Observation::Err {
                        code: Error::BadTag,
                    },
                });
                continue;
            }
        };
        if budget.exceeded {
            budget_exceeded = true;
            break;
        }
        if manifest.inside(input) {
            if observed != expected {
                inside_failures.push(Failure {
                    input: describe(input),
                    expected: expected.clone(),
                    observed,
                });
            } else if original_observation != expected {
                useful = true;
            }
        } else if observed != original_observation || original_observation != expected {
            outside_failures.push(Failure {
                input: describe(input),
                expected: original_observation.clone(),
                observed,
            });
        }
    }
    Verdict {
        preserved: outside_failures.is_empty() && !budget_exceeded,
        corrected: inside_failures.is_empty() && !budget_exceeded,
        useful,
        budget_exceeded,
        outside_failures,
        inside_failures,
    }
}

const ARTIFACT_SOURCE: &str = r#"#include <stdint.h>
#include <stdio.h>

static int fail(int code) {
    putchar(code);
    return 0;
}

int main(void) {
    uint8_t buffer[512];
    size_t size = fread(buffer, 1, sizeof buffer, stdin);
    if (size < 2) { return fail(2); }
    uint8_t tag = buffer[0];
    size_t declared = buffer[1];
    if (tag != 1) { return fail(1); }
    if (size != 2 + declared) { return fail(2); }
    putchar(0);
    fwrite(buffer + 2, 1, declared, stdout);
    return 0;
}
"#;

fn artifact_probe(
    session: &mut Session,
    manifest: &Manifest,
    inputs: &[Vec<u8>],
    report: &mut Report,
) -> Result<()> {
    let directory = session.root.join("artifact");
    std::fs::create_dir_all(&directory)?;
    let source = directory.join("codec.c");
    std::fs::write(&source, ARTIFACT_SOURCE)?;
    let binary = directory.join("codec");
    let compiler = std::env::var("CC").unwrap_or_else(|_| "cc".to_owned());
    let mut command = std::process::Command::new(&compiler);
    command.arg("-O2").arg("-o").arg(&binary).arg(&source);
    let archive = session.command_archive("artifact-build", &command)?;
    let output = session.capture(&mut command, &archive, None)?;
    ensure!(
        output.status == super::ProcessStatus::Success,
        "The artifact build failed: {}",
        output.stderr
    );
    let mut matches = 0;
    for input in inputs {
        let mut run = std::process::Command::new(&binary);
        run.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = run.spawn()?;
        use std::io::Write;
        child
            .stdin
            .as_mut()
            .context("Open the artifact input")?
            .write_all(input)?;
        let result = child.wait_with_output()?;
        let observed = match result.stdout.first() {
            Some(0) => Observation::Ok {
                bytes: result.stdout[1..].to_vec(),
            },
            Some(1) => Observation::Err {
                code: Error::BadTag,
            },
            _ => Observation::Err {
                code: Error::BadLength,
            },
        };
        if observed == spec(input) {
            matches += 1;
        }
    }
    report.artifact = Some(ArtifactRun {
        compiler: compiler.clone(),
        binary_blake3: hash_file(&binary)?,
        matches,
        total: inputs.len(),
    });
    ensure!(
        matches == inputs.len(),
        "The artifact matched {matches} of {} domain inputs",
        inputs.len()
    );
    let _ = manifest;
    Ok(())
}

fn spawn_candidate(
    session: &mut Session,
    manifest: &Manifest,
    path: &std::path::Path,
    name: &str,
    options: &Options,
) -> Result<CandidateOutcome> {
    let directory = session.root.join("candidates").join(name);
    std::fs::create_dir_all(&directory)?;
    let result_path = directory.join("result.json");
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command
        .arg("__repair-semantics-check")
        .arg("--manifest")
        .arg(path)
        .arg("--out")
        .arg(&result_path)
        .arg("--candidate")
        .arg(name);
    let archive = session.command_archive(name, &command)?;
    let output = session.capture(&mut command, &archive, None)?;
    match output.status {
        super::ProcessStatus::Timeout => bail!("The {name} candidate exceeded the process budget"),
        super::ProcessStatus::StorageLimit => {
            bail!("The {name} candidate exceeded the storage budget")
        }
        super::ProcessStatus::Success | super::ProcessStatus::Failure => {}
    }
    let outcome: CandidateOutcome = serde_json::from_slice(
        &std::fs::read(&result_path)
            .with_context(|| format!("Read the {name} candidate result"))?,
    )
    .with_context(|| format!("Decode the {name} candidate result"))?;
    ensure!(
        outcome.name == name,
        "The {name} candidate reported a different name"
    );
    let _ = manifest;
    let _ = options;
    Ok(outcome)
}

fn describe(input: &[u8]) -> String {
    let tag = input.first().copied().unwrap_or(0);
    let length = input.get(1).copied().unwrap_or(0);
    format!("tag={tag} length={length} size={}", input.len())
}

fn blake3_text(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracked_spec_quality_receipt_matches_the_policy() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let policy: serde_json::Value = serde_json::from_slice(&std::fs::read(
            root.join("src/validation/repair_semantics/policy.json"),
        )?)?;
        let receipt: serde_json::Value = serde_json::from_slice(&std::fs::read(
            root.join("validation/repair_semantics/receipt.json"),
        )?)?;
        assert_eq!(receipt["outcome"], "pass");
        assert_eq!(receipt["decision"], "adopt");
        for key in ["task_blake3", "original_blake3", "candidate_blake3"] {
            assert_eq!(receipt[key], policy[key], "The receipt {key} differs");
        }
        assert_eq!(receipt["domain_inputs"], 42);
        assert_eq!(receipt["defect_region_inputs"], 18);
        let names = receipt["cases"]
            .as_array()
            .expect("The receipt cases are absent");
        for name in [
            "repaired",
            "reject_all",
            "constant_empty",
            "swallow_errors",
            "truncate_output",
            "refuse_defect",
            "outside_change",
            "panic_on_defect",
            "loops_on_defect",
        ] {
            assert!(
                names.iter().any(|value| value == name),
                "The receipt lacks {name}"
            );
        }
        Ok(())
    }

    fn manifest() -> Manifest {
        let domain = Domain {
            tags: vec![0, 1, 2],
            lengths: vec![0, 1, 2, 127, 128, 200, 255],
            extra_bytes: vec![0, 1],
            fill: 0x5A,
            max_size: 300,
        };
        let defect = Defect {
            kind: "length-at-least".to_owned(),
            threshold: 128,
        };
        let mut manifest = Manifest {
            schema: 1,
            task: "length-prefixed codec".to_owned(),
            task_blake3: String::new(),
            original_blake3: blake3_text(ORIGINAL_SOURCE),
            candidate_blake3: blake3_text(REPAIRED_SOURCE),
            domain,
            defect,
            requires_termination: true,
            step_budget: 100000,
            permitted_changes: "Remove the 7-bit length restriction.".to_owned(),
            checker: "finite-enumeration-v1".to_owned(),
            dependencies: Vec::new(),
        };
        manifest.task_blake3 = blake3_text(&manifest.canonical_task());
        manifest
    }

    #[test]
    fn domain_is_finite_and_bounded() {
        let manifest = manifest();
        let inputs = manifest.inputs().unwrap();
        assert_eq!(inputs.len(), 3 * 7 * 2);
        assert!(inputs.iter().all(|input| input.len() <= 300));
        assert_eq!(
            inputs.iter().filter(|input| manifest.inside(input)).count(),
            3 * 3 * 2
        );
    }

    #[test]
    fn positive_repair_satisfies_both_relations() {
        let manifest = manifest();
        let inputs = manifest.inputs().unwrap();
        let check = verdict(&manifest, &inputs, repaired);
        assert!(check.preserved);
        assert!(check.corrected);
        assert!(check.useful);
    }

    #[test]
    fn controls_fail_their_obligations() {
        let manifest = manifest();
        let inputs = manifest.inputs().unwrap();
        for (name, control) in [
            (
                "reject_all",
                reject_all as fn(&[u8], &mut Budget) -> Observation,
            ),
            ("constant_empty", constant_empty),
            ("swallow_errors", swallow_errors),
            ("truncate_output", truncate_output),
            ("outside_change", outside_change),
        ] {
            assert!(
                !verdict(&manifest, &inputs, control).preserved,
                "{name} preserved"
            );
        }
        assert!(!verdict(&manifest, &inputs, refuse_defect).corrected);
    }

    #[test]
    fn task_change_is_rejected() {
        let mut manifest = manifest();
        manifest.domain.lengths.push(3);
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn renamed_candidate_is_rejected() {
        let mut manifest = manifest();
        manifest.candidate_blake3 = manifest.original_blake3.clone();
        assert!(manifest.validate().is_err());
    }
}
