use super::witness::{self, Artifact, Payload, Property, Run, Runtime, Witness};
use super::{Options, first_line, original_contract};
use crate::validation::{Outcome, Session, process_passed, tools};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

pub(super) fn command(cargo: &Path, project: &Path, filter: &str, locked: bool) -> Command {
    let mut command = Command::new(cargo);
    command
        .current_dir(project)
        .args(["test", "--lib", "--message-format=json"]);
    if locked {
        command.arg("--locked");
    }
    command.args([filter, "--", "--nocapture", "--test-threads=1"]);
    for name in [
        "PROPTEST_CASES",
        "PROPTEST_MAX_LOCAL_REJECTS",
        "PROPTEST_MAX_GLOBAL_REJECTS",
        "PROPTEST_MAX_FLAT_MAP_REGENS",
        "PROPTEST_MAX_SHRINK_TIME",
        "PROPTEST_MAX_SHRINK_ITERS",
        "PROPTEST_MAX_DEFAULT_SIZE_RANGE",
        "PROPTEST_FORK",
        "PROPTEST_TIMEOUT",
        "PROPTEST_VERBOSE",
        "PROPTEST_RNG_ALGORITHM",
        "PROPTEST_RNG_SEED",
        "PROPTEST_DISABLE_FAILURE_PERSISTENCE",
    ] {
        command.env_remove(name);
    }
    command
}

fn version(
    session: &mut Session,
    binary: &Path,
    name: &str,
    arguments: &[&str],
    project: &Path,
) -> Result<String> {
    let mut command = Command::new(binary);
    command.current_dir(project).args(arguments);
    let output = session.run(name, &mut command)?;
    ensure!(
        process_passed(&output),
        "The tool version command failed: {}",
        first_line(&output.stderr)
    );
    Ok(output.stdout)
}

pub(super) fn capture(
    session: &mut Session,
    project: &Path,
    source_path: &Path,
    source: &str,
    expansion: &str,
    properties: BTreeMap<(String, u32), Vec<String>>,
    cargo: &Path,
) -> Result<BTreeMap<(String, u32), Runtime>> {
    let copy = session.root.join("runtime-project");
    let source_files = witness::project_files(project, source_path)?;
    let mut command = command(cargo, &copy, "__matrix_probe", false);
    let trace = session.root.join("runtime-trace.log");
    let output = session.run_to_file("matrix-runtime", &mut command, &trace)?;
    ensure!(
        process_passed(&output),
        "The runtime mutant probes failed: {}",
        first_line(&output.stderr)
    );
    let transcript = fs::read_to_string(&trace).context("Read the complete runtime trace")?;
    let outcomes = parse(&transcript, &properties, source)?;
    let mut runner_files = witness::project_files(&copy, Path::new("src/lib.rs"))?;
    runner_files.retain(|path, identity| source_files.get(path) != Some(&*identity));
    witness::add_file(&copy.join("Cargo.lock"), &mut runner_files)?;
    witness::add_file(&trace, &mut runner_files)?;
    let cargo = std::path::absolute(cargo)?;
    let runner_executables = executables(&transcript)?;
    ensure!(
        !runner_executables.is_empty(),
        "Cargo reported no executable runner artifact"
    );
    for executable in &runner_executables {
        witness::add_file(executable, &mut runner_files)?;
    }
    let rustc = tools::locate(None, "rustc").context("Locate rustc")?;
    let cargo_version = version(
        session,
        &cargo,
        "matrix-cargo-version",
        &["--version", "--verbose"],
        &copy,
    )?;
    let rustc_version = version(session, &rustc, "matrix-rustc-version", &["-vV"], &copy)?;
    let sysroot = version(
        session,
        &rustc,
        "matrix-rustc-sysroot",
        &["--print", "sysroot"],
        &copy,
    )?;
    witness::add_file(
        &Path::new(sysroot.trim()).join("bin/rustc"),
        &mut runner_files,
    )?;
    let toolchain_cargo = Path::new(sysroot.trim()).join("bin/cargo");
    if toolchain_cargo.is_file() {
        witness::add_file(&toolchain_cargo, &mut runner_files)?;
    }
    let payload = Payload {
        spec_project: project.canonicalize()?,
        source: source_path.to_owned(),
        runtime_project: copy,
        source_files,
        runner_files,
        runner_executables,
        cargo_blake3: witness::file_digest(&cargo)?,
        cargo,
        cargo_version,
        rustc_version,
        expansion_blake3: blake3::hash(expansion.as_bytes()).to_hex().to_string(),
        reproduction: "Upstream emitted runner with proptest TestRng::from_seed and ChaCha. Replay repeats the deterministic runner prefix and requires the exact input, attempt, property event, and runtime outcome. Property reach means clause evaluation. Implication engagement is not measured. Survived means sampled inputs passed, not proof.".into(),
        runs: outcomes.iter().map(|((function, mutant), evidence)| Run {
            function: function.clone(), mutant: *mutant, evidence: evidence.clone(),
        }).collect(),
    };
    session.write("runtime-evidence.json", &Artifact::new(payload)?)?;
    Ok(outcomes)
}

pub(super) fn run(session: &mut Session, options: &Options, path: &Path) -> Result<bool> {
    let bytes = fs::read(path)
        .with_context(|| format!("Read the runtime replay artifact {}", path.display()))?;
    let artifact: Artifact = serde_json::from_slice(&bytes)
        .with_context(|| format!("Decode the runtime replay artifact {}", path.display()))?;
    artifact.validate()?;
    let expected_id = options
        .witness
        .as_deref()
        .context("Replay requires a witness identity")?;
    let mut selected = None;
    for run in &artifact.payload.runs {
        if let Some(witness) = run
            .evidence
            .witnesses()
            .find(|witness| witness.identity == expected_id)
        {
            selected = Some((run, witness));
            break;
        }
    }
    let (expected_run, expected) =
        selected.context("The replay artifact has no witness with this identity")?;
    if let Some(project) = &options.spec_project {
        ensure!(
            project.canonicalize()? == artifact.payload.spec_project,
            "The replay project identity differs"
        );
    }
    let copy = &artifact.payload.runtime_project;
    let cargo_version = version(
        session,
        &artifact.payload.cargo,
        "replay-cargo-version",
        &["--version", "--verbose"],
        copy,
    )?;
    ensure!(
        cargo_version == artifact.payload.cargo_version,
        "The Cargo version identity differs"
    );
    let rustc = tools::locate(None, "rustc").context("Locate rustc")?;
    let rustc_version = version(session, &rustc, "replay-rustc-version", &["-vV"], copy)?;
    ensure!(
        rustc_version == artifact.payload.rustc_version,
        "The Rust compiler identity differs"
    );
    let filter = format!(
        "__matrix_probe_{}_{}__case",
        expected.function, expected.mutant
    );
    let mut command = command(&artifact.payload.cargo, copy, &filter, true);
    let trace = session.root.join("replay-trace.log");
    let output = session.run_to_file("matrix-replay", &mut command, &trace)?;
    ensure!(
        process_passed(&output),
        "The runtime replay failed: {}",
        first_line(&output.stderr)
    );
    let transcript = fs::read_to_string(&trace).context("Read the complete replay trace")?;
    ensure!(
        executables(&transcript)? == artifact.payload.runner_executables,
        "The replay executable identity differs"
    );
    let events = events(&transcript)?;
    ensure!(
        events.iter().any(|event| event == expected),
        "The exact witness did not recur during replay"
    );
    if expected_run
        .evidence
        .distinguishing_input
        .as_ref()
        .is_some_and(|witness| witness.identity == expected.identity)
    {
        ensure!(
            events
                .iter()
                .any(|event| event.function == expected.function
                    && event.mutant == expected.mutant
                    && event.event == "counterexample"
                    && event.input_debug == expected.input_debug),
            "The exact input did not recur as a counterexample"
        );
    }
    let outcome = outcomes(&transcript)?;
    let key = (expected.function.clone(), expected.mutant);
    ensure!(
        outcome.len() == 1,
        "Replay must execute exactly one mutant runner"
    );
    ensure!(
        outcome.get(&key) == Some(&expected_run.evidence.outcome),
        "The replay runtime outcome differs"
    );
    artifact.validate()?;
    let properties_reached = events
        .iter()
        .filter(|event| {
            event.function == expected.function
                && event.mutant == expected.mutant
                && event.attempt == expected.attempt
                && event.event == "reached"
        })
        .filter_map(|event| event.property)
        .collect::<Vec<_>>();
    session.finish(
        &serde_json::json!({
            "schema": 1,
            "outcome": Outcome::Pass,
            "artifact_identity": artifact.identity,
            "witness": expected,
            "runtime": expected_run.evidence.outcome,
            "property_reached": !properties_reached.is_empty(),
            "properties_reached": properties_reached,
            "reach_semantics": "Clause evaluation. Implication engagement is not measured.",
        }),
        true,
    )
}

fn executables(text: &str) -> Result<Vec<std::path::PathBuf>> {
    let mut result = Vec::new();
    for line in text.lines().filter(|line| line.starts_with('{')) {
        let Ok(record) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if record.get("reason").and_then(serde_json::Value::as_str) != Some("compiler-artifact") {
            continue;
        }
        if let Some(executable) = record.get("executable").and_then(serde_json::Value::as_str) {
            result.push(
                Path::new(executable)
                    .canonicalize()
                    .context("Locate the executable runner artifact")?,
            );
        }
    }
    result.sort();
    result.dedup();
    Ok(result)
}

fn parse(
    text: &str,
    properties: &BTreeMap<(String, u32), Vec<String>>,
    source: &str,
) -> Result<BTreeMap<(String, u32), Runtime>> {
    let events = events(text)?;
    let outcomes = outcomes(text)?;
    let mut result = BTreeMap::new();
    for (key, expressions) in properties {
        let outcome = outcomes
            .get(key)
            .context("A runtime probe reported no outcome")?
            .clone();
        let observations = events
            .iter()
            .filter(|event| event.function == key.0 && event.mutant == key.1)
            .collect::<Vec<_>>();
        let properties = expressions
            .iter()
            .enumerate()
            .map(|(index, expression)| Property {
                index,
                expression: expression.clone(),
                evaluation_witness: observations
                    .iter()
                    .find(|event| event.event == "reached" && event.property == Some(index))
                    .map(|event| (*event).clone()),
                failure_witness: observations
                    .iter()
                    .find(|event| event.event == "failed" && event.property == Some(index))
                    .map(|event| (*event).clone()),
                engagement: "not-measured".into(),
            })
            .collect::<Vec<_>>();
        let distinguishing_input = observations
            .iter()
            .find(|event| event.event == "counterexample")
            .and_then(|counterexample| {
                observations
                    .iter()
                    .rev()
                    .find(|event| {
                        event.event == "input" && event.input_debug == counterexample.input_debug
                    })
                    .map(|event| (*event).clone())
            });
        let mut missing_evidence = Vec::new();
        if distinguishing_input.is_none() {
            missing_evidence.push("No concrete distinguishing input was returned by proptest. A survived mutant is not proof.".into());
        }
        if observations.iter().any(|event| event.event == "aborted") {
            missing_evidence.push("The upstream runner returned a proptest abort. Its killed label does not establish a counterexample.".into());
        }
        for property in &properties {
            if property.evaluation_witness.is_none() {
                missing_evidence.push(format!(
                    "Property {} has no clause-evaluation witness.",
                    property.index
                ));
            }
        }
        if properties.is_empty() {
            missing_evidence.push("The emitted runner has no postcondition checks.".into());
        }
        let contract = original_contract(source, &key.0)?;
        result.insert(
            key.clone(),
            Runtime {
                outcome,
                contract_blake3: blake3::hash(contract.as_bytes()).to_hex().to_string(),
                contract_extraction: super::CONTRACT_EXTRACTION.to_owned(),
                properties,
                distinguishing_input,
                missing_evidence,
            },
        );
    }
    ensure!(!result.is_empty(), "The runtime probes reported no mutants");
    Ok(result)
}

fn outcomes(text: &str) -> Result<BTreeMap<(String, u32), String>> {
    let mut outcomes = BTreeMap::new();
    for line in text.lines() {
        let Some(start) = line.find("MATRIX\t") else {
            continue;
        };
        let fields = line[start..].split('\t').collect::<Vec<_>>();
        ensure!(fields.len() == 4, "A runtime outcome record is malformed");
        ensure!(
            matches!(fields[3], "killed" | "survived" | "inconclusive"),
            "A runtime outcome is unsupported"
        );
        let index = fields[2].parse::<u32>().context("Parse a mutant index")?;
        ensure!(
            outcomes
                .insert((fields[1].to_owned(), index), fields[3].to_owned())
                .is_none(),
            "A runtime outcome record is duplicated"
        );
    }
    Ok(outcomes)
}

fn events(text: &str) -> Result<Vec<Witness>> {
    let mut result = Vec::new();
    for line in text.lines() {
        let Some(start) = line.find("MATRIX_EVIDENCE\t") else {
            continue;
        };
        let fields = line[start..].split('\t').collect::<Vec<_>>();
        ensure!(fields.len() == 7, "A runtime evidence record is malformed");
        ensure!(
            matches!(
                fields[4],
                "input" | "reached" | "failed" | "counterexample" | "aborted"
            ),
            "A runtime evidence event is unsupported"
        );
        let property = fields[5].parse::<u64>().context("Parse a property index")?;
        let property = if matches!(fields[4], "reached" | "failed") {
            Some(usize::try_from(property).context("The property index is too large")?)
        } else {
            None
        };
        result.push(Witness::new(
            fields[1].into(),
            fields[2].parse().context("Parse a mutant index")?,
            fields[3].parse().context("Parse a sample index")?,
            fields[4].into(),
            property,
            decode(fields[6])?,
        )?);
    }
    Ok(result)
}

fn decode(encoded: &str) -> Result<String> {
    ensure!(
        encoded.len().is_multiple_of(2),
        "A witness input has an invalid hex length"
    );
    let bytes = encoded
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let high = (pair[0] as char)
                .to_digit(16)
                .context("A witness input is not hex")?;
            let low = (pair[1] as char)
                .to_digit(16)
                .context("A witness input is not hex")?;
            Ok((high * 16 + low) as u8)
        })
        .collect::<Result<Vec<_>>>()?;
    String::from_utf8(bytes).context("A witness input is not UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_inputs_do_not_supply_property_coverage() {
        let text = "MATRIX_EVIDENCE\tprobe\t0\t0\tinput\t18446744073709551615\t28372c29\nMATRIX\tprobe\t0\tkilled\n";
        let properties = BTreeMap::from([(("probe".into(), 0), vec!["x == 1".into()])]);
        let result = parse(
            text,
            &properties,
            "fn probe(x: u8) -> (r: u8) ensures r == x { x }",
        )
        .unwrap();
        let evidence = &result[&("probe".into(), 0)];
        assert!(evidence.properties[0].evaluation_witness.is_none());
        assert!(evidence.distinguishing_input.is_none());
    }

    #[test]
    fn killed_input_and_property_evidence_remain_distinct() {
        let text = "MATRIX_EVIDENCE\tprobe\t0\t1\tinput\t18446744073709551615\t28372c29\nMATRIX_EVIDENCE\tprobe\t0\t1\treached\t0\t28372c29\nMATRIX_EVIDENCE\tprobe\t0\t1\tfailed\t0\t28372c29\nMATRIX_EVIDENCE\tprobe\t0\t18446744073709551615\tcounterexample\t18446744073709551615\t28372c29\nMATRIX\tprobe\t0\tkilled\n";
        let properties =
            BTreeMap::from([(("probe".into(), 0), vec!["x == 1".into(), "x < 10".into()])]);
        let result = parse(
            text,
            &properties,
            "fn probe(x: u8) -> (r: u8) ensures r == x { x }",
        )
        .unwrap();
        let evidence = &result[&("probe".into(), 0)];
        assert_eq!(
            evidence.distinguishing_input.as_ref().unwrap().input_debug,
            "(7,)"
        );
        assert!(evidence.properties[0].evaluation_witness.is_some());
        assert!(evidence.properties[1].evaluation_witness.is_none());
    }

    #[test]
    fn malformed_or_duplicate_evidence_fails_closed() {
        assert!(events("MATRIX_EVIDENCE\tprobe\t0\t1\tinput\t0\txx").is_err());
        assert!(outcomes("MATRIX\tprobe\t0\tkilled\nMATRIX\tprobe\t0\tsurvived").is_err());
    }
}
