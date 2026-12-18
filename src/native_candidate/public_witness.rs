//! Local disclosure from checked public executions only.
use super::*;
use std::time::Duration;

pub(super) const DEADLINE: Duration = Duration::from_secs(120);
const TRIALS: usize = 16;
const BYTES: usize = 4096;
pub(super) const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Mismatch {
    invocation: usize,
    word: usize,
    expected: u64,
    actual: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Pass,
    Mismatch,
    MalformedAssembly,
    AbiFailure,
    Timeout,
    IsolationUnavailable,
    WitnessUnavailable,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Observation {
    artifact: Option<String>,
    outcome: Outcome,
    mismatch: Option<Mismatch>,
}

fn checked(case: &Case, indices: &[usize], report: &Value, source: &str) -> Result<Observation> {
    let artifact = report["bytes_sha256"].as_str().map(str::to_owned);
    let outcome = match report["outcome"].as_str() {
        Some("pass") => Outcome::Pass,
        Some("mismatch") => Outcome::Mismatch,
        Some("malformed_assembly") => Outcome::MalformedAssembly,
        Some("abi_failure") => Outcome::AbiFailure,
        Some("timeout") => Outcome::Timeout,
        Some("isolation_unavailable") => Outcome::IsolationUnavailable,
        _ => Outcome::WitnessUnavailable,
    };
    let mut observation = Observation { artifact, outcome, mismatch: None };
    if !matches!(outcome, Outcome::Mismatch | Outcome::Pass) {
        return Ok(observation);
    }
    ensure!(report["assembly_sha256"] == source && observation.artifact.is_some(), "Public artifact identity differs");
    let stdout = report["execution"]["stdout"].as_str().context("Public observations are absent")?;
    let mut lines = stdout.lines();
    let stride = case.output_stride();
    let oracle = case.expected();
    ensure!(lines.next() == Some(format!("ADDRESS {}", runner::ADDRESS).as_str()), "Public observation address differs");
    ensure!(indices.len() == case.inputs.len(), "Public invocation mapping differs");
    for (row, (&invocation, expected)) in indices.iter().zip(oracle.chunks_exact(stride)).enumerate() {
        let words = lines.next().context("Public observation row is absent")?
            .split_whitespace().map(str::parse::<u64>).collect::<std::result::Result<Vec<_>, _>>()?;
        ensure!(words.len() == stride + 2 && words[0] == row as u64 && words[2] == 0, "Public observation shape or ABI differs");
        for (word, (&expected, actual)) in expected.iter().zip(std::iter::once(words[1]).chain(words[3..].iter().copied())).enumerate() {
            if expected != actual && observation.mismatch.is_none() {
                observation.mismatch = Some(Mismatch { invocation, word, expected, actual });
            }
        }
    }
    ensure!(lines.all(|line| line.starts_with("BENCH-META ") || line.starts_with("BENCH ")), "Extra public observations");
    ensure!(observation.mismatch.is_some() == (outcome == Outcome::Mismatch), "Public mismatch classification differs");
    Ok(observation)
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Trial {
    indices: Vec<usize>,
    case_sha256: String,
    observation: Observation,
}

fn subset(case: &Case, indices: &[usize]) -> Result<Case> {
    ensure!(indices.windows(2).all(|pair| pair[0] < pair[1]), "Public subset order differs");
    let mut reduced = case.clone();
    reduced.inputs = indices.iter().map(|&index| case.inputs.get(index).copied().context("Input is not public")).collect::<Result<_>>()?;
    reduced.validate()?;
    Ok(reduced)
}

// Confirm the complete prefix first. Try the singleton, then delete the largest
// contiguous prefix chunks first. Restart the search after each accepted deletion.
fn reduce(
    last: usize,
    mut trial: impl FnMut(&[usize]) -> Result<Option<bool>>,
) -> Result<Option<Vec<usize>>> {
    let mut best: Vec<_> = (0..=last).collect();
    if trial(&best)? != Some(true) {
        return Ok(None);
    }
    if last == 0 {
        return Ok(Some(best));
    }
    match trial(&[last])? {
        Some(true) => return Ok(Some(vec![last])),
        Some(false) => (),
        None => return Ok(None),
    }
    'restart: while best.len() > 2 {
        for size in (1..best.len() - 1).rev() {
            for start in 0..best.len() - size {
                let candidate: Vec<_> = best[..start].iter().chain(&best[start + size..]).copied().collect();
                match trial(&candidate)? {
                    Some(true) => {
                        best = candidate;
                        continue 'restart;
                    }
                    Some(false) => (),
                    None => return Ok(Some(best)),
                }
            }
        }
        break;
    }
    Ok(Some(best))
}

#[derive(Serialize)]
struct Reply<'a> {
    schema: u32,
    public_prompt: &'a str,
    attempt: usize,
    candidate_sha256: &'a str,
    outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    witness: Option<Witness>,
}

#[derive(Serialize)]
struct Witness {
    variant: usize,
    invocations: Vec<usize>,
    inputs: Vec<[String; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    buffers: Option<BufferSetup>,
    output_index: Option<usize>,
    expected: String,
    actual: String,
}

#[derive(Serialize)]
struct BufferSetup {
    input: Vec<String>,
    output_len: usize,
    reset_word: &'static str,
}

fn witness(variant: usize, case: &Case, indices: Vec<usize>, mismatch: Mismatch) -> Witness {
    Witness {
        variant,
        inputs: indices.iter().map(|&index| case.inputs[index].map(|word| word.to_string())).collect(),
        invocations: indices,
        buffers: case.buffers.as_ref().map(|buffers| BufferSetup {
            input: buffers.input.iter().map(u64::to_string).collect(),
            output_len: buffers.output_len,
            reset_word: "0",
        }),
        output_index: mismatch.word.checked_sub(1),
        expected: mismatch.expected.to_string(),
        actual: mismatch.actual.to_string(),
    }
}

fn encode(mut reply: Reply<'_>) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(&reply)?;
    if bytes.len() <= BYTES {
        return Ok(bytes);
    }
    reply.outcome = Outcome::WitnessUnavailable;
    reply.witness = None;
    let bytes = serde_json::to_vec(&reply)?;
    ensure!(bytes.len() <= BYTES, "Public reply exceeds its byte limit");
    Ok(bytes)
}

pub(super) fn finish(options: &Options, session: &Session, snapshot: &Snapshot, deadline: Instant) -> Result<()> {
    ensure!(snapshot.feedback_only && snapshot.scored.is_none() && !snapshot.ledger.finalized, "Public feedback is closed");
    ensure!(snapshot.ledger.public_witness_version == Some(VERSION), "The retained public witness policy differs");
    let previous = if let Some(path) = &options.replay {
        let audit = path.join("public-witness-audit.json");
        ensure!(audit.is_file(), "The retained public witness audit is absent");
        Some(load::<Value>(&audit)?)
    } else {
        None
    };
    let attempt = snapshot.ledger.submissions.len();
    let source = &snapshot.ledger.submissions[attempt - 1].assembly_sha256;
    let mut reply = Reply { schema: VERSION, public_prompt: &snapshot.policy.feedback_identity, attempt, candidate_sha256: source, outcome: Outcome::Pass, witness: None };
    let mut observations = Vec::new();
    let mut trials = Vec::new();
    let mut selected = None;
    for (variant, case) in snapshot.feedback.iter().enumerate() {
        if Instant::now() >= deadline {
            reply.outcome = Outcome::WitnessUnavailable;
            break;
        }
        let original = session.root.join(format!("feedback-{variant}"));
        ensure!(read_case(&original.join("case.json"))? == *case, "The original public case differs");
        ensure!(file_digest(&original.join("candidate.s"))? == *source, "The original public source differs");
        let indices: Vec<_> = (0..case.inputs.len()).collect();
        let report: Value = load(&original.join("report.json"))?;
        let observation = checked(case, &indices, &report, source).unwrap_or(Observation {
            artifact: None, outcome: Outcome::WitnessUnavailable, mismatch: None,
        });
        reply.outcome = observation.outcome;
        let mismatch = observation.mismatch;
        observations.push(observation);
        if let Some(target) = mismatch {
            reply.outcome = Outcome::WitnessUnavailable;
            let artifact = observations[variant].artifact.as_deref().context("Public artifact digest is absent")?;
            ensure!(file_digest(&original.join("final.bin"))? == artifact, "The original public artifact differs");
            let mut lost = false;
            let best = reduce(target.invocation, |indices| {
                if trials.len() >= TRIALS || Instant::now() >= deadline {
                    return Ok(None);
                }
                let reduced = subset(case, indices)?;
                let bytes = serde_json::to_vec(&reduced)?;
                let case_sha256 = digest(&bytes);
                let mut child = options.clone();
                child.common.out = session.root.join(format!("public-trial-{}", trials.len()));
                child.case = Some(original.join("case.json"));
                child.assembly = Some(session.root.join(format!("submission-{attempt}.s")));
                child.replay = None;
                child.comparison = None;
                child.feedback = false;
                child.metadata = None;
                child.proofs_root = None;
                child.benchmark_samples = 0;
                run_single_bound(child.clone(), Some(bytes), Some((source, artifact)), Some(deadline))?;
                let report = load(&child.common.out.join("report.json"))?;
                let observation = checked(&reduced, indices, &report, source).unwrap_or(Observation {
                    artifact: None, outcome: Outcome::WitnessUnavailable, mismatch: None,
                });
                lost = observation.artifact.as_deref() != Some(artifact) || !matches!(observation.outcome, Outcome::Pass | Outcome::Mismatch);
                let exact = observation.mismatch == Some(target);
                trials.push(Trial { indices: indices.to_vec(), case_sha256, observation });
                Ok((!lost).then_some(exact))
            })?;
            if let Some(best) = best
                && !lost && Instant::now() < deadline
            {
                selected = Some(best.clone());
                reply.witness = Some(witness(variant, case, best, target));
                reply.outcome = Outcome::Mismatch;
            }
            break;
        }
        if reply.outcome != Outcome::Pass {
            break;
        }
    }
    if Instant::now() >= deadline {
        selected = None;
        reply.witness = None;
        reply.outcome = Outcome::WitnessUnavailable;
    }
    let bytes = encode(reply)?;
    let audit = json!({"schema": VERSION, "comparison_identity": snapshot.ledger.comparison_identity,
        "attempt": attempt, "candidate_sha256": source, "public_prompt": snapshot.policy.feedback_identity,
        "max_trials": TRIALS, "max_bytes": BYTES, "deadline_ms": DEADLINE.as_millis() as u64,
        "isolation": options.isolation, "image": options.image,
        "observations": observations, "trials": trials, "selected": selected, "reply_sha256": digest(&bytes)});

    if let Some(previous) = previous {
        ensure!(previous == audit, "The public witness replay identity differs");
        session.write("public-witness-audit.json", &audit)?;
    } else {
        session.write("public-witness-audit.json", &audit)?;
        session.check_storage()?;
        let handoff = session.root.join("public-handoff");
        fs::create_dir(&handoff)?;
        fs::write(handoff.join("reply.json"), bytes)?;
    }
    Ok(())
}


#[cfg(test)]
#[path = "public_witness_controls.rs"]
mod controls;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_witness_keeps_only_the_last_confirmed_subset_at_trial_cap() -> Result<()> {
        let mut replays = 0;
        let best = reduce(12, |_| {
            if replays == TRIALS {
                return Ok(None);
            }
            replays += 1;
            Ok(Some(replays == 1))
        })?;
        assert_eq!(replays, TRIALS);
        assert_eq!(best.unwrap(), (0..=12).collect::<Vec<_>>());
        Ok(())
    }

    #[test]
    fn public_witness_preserves_necessary_history() -> Result<()> {
        let mut visited = Vec::new();
        let best = reduce(4, |indices| {
            visited.push(indices.to_vec());
            Ok(Some(indices.contains(&1)))
        })?;
        assert_eq!(visited[0], [0, 1, 2, 3, 4]);
        assert_eq!(visited[1], [4]);
        assert_eq!(best.unwrap(), [1, 4]);
        assert!(reduce(4, |_| Ok(Some(false)))?.is_none());
        Ok(())
    }

    #[test]
    fn public_witness_caps_and_canaries() -> Result<()> {
        let mut case = crate::case::generate(472918, 1);
        case.inputs = vec![[u64::MAX; 2]; 256];
        let mismatch = Mismatch { invocation: 255, word: 0, expected: u64::MAX, actual: 0 };
        let reply = |indices| Reply { schema: VERSION, public_prompt: "synthetic-public", attempt: 1,
            candidate_sha256: "synthetic-candidate", outcome: Outcome::Mismatch, witness: Some(witness(0, &case, indices, mismatch)) };
        let short = String::from_utf8(encode(reply(vec![255]))?)?;
        assert!(short.contains("\"18446744073709551615\""));
        for forbidden in ["seed", "472918", "scored", "stdout", "source", "PRIVATE_MARKER"] {
            assert!(!short.contains(forbidden));
        }
        let long = encode(reply((0..256).collect()))?;
        assert!(long.len() <= BYTES);
        let value: Value = serde_json::from_slice(&long)?;
        assert_eq!(value["outcome"], "witness_unavailable");
        assert!(value.get("witness").is_none());
        Ok(())
    }
}
