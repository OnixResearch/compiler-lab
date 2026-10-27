use super::super::{Session, hash_file, process_passed};
use super::model::Product;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Debug)]
pub struct ProcessFailure {
    pub outcome: super::super::Outcome,
    detail: String,
}

impl std::fmt::Display for ProcessFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.detail)
    }
}

impl std::error::Error for ProcessFailure {}

pub fn check_process(output: &crate::process::ProcessOutput, label: &str) -> Result<()> {
    if process_passed(output) {
        return Ok(());
    }
    Err(ProcessFailure {
        outcome: super::super::Outcome::from_process(output),
        detail: format!(
            "{label}: {:?}, exit {:?}: {}",
            output.status, output.exit_code, output.stderr
        ),
    }
    .into())
}

pub fn error_outcome(error: &anyhow::Error) -> super::super::Outcome {
    error
        .downcast_ref::<ProcessFailure>()
        .map(|failure| failure.outcome)
        .unwrap_or_else(|| super::super::Outcome::from_error(error))
}

fn product_matches(output: &crate::process::ProcessOutput, expected: &str) -> bool {
    process_passed(output) && output.stdout == expected && output.stderr.is_empty()
}

pub fn execute_product(
    session: &mut Session,
    executable: &Path,
    expected: &str,
    label: &str,
) -> Result<Product> {
    let before = hash_file(executable)?;
    let output = session.run(label, &mut Command::new(executable))?;
    check_process(&output, label)?;
    ensure!(
        before == hash_file(executable)?,
        "The executable changed during execution"
    );
    Ok(Product {
        path: executable.to_owned(),
        blake3: before,
        checked: product_matches(&output, expected),
        stdout: output.stdout,
        stderr: output.stderr,
        exit_code: output.exit_code,
    })
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ProbeCase {
    seed: u64,
    expected: Vec<u64>,
    interpreter: Vec<u64>,
    none: Vec<u64>,
    speed: Vec<u64>,
    speed_and_size: Vec<u64>,
    rustc: Vec<u64>,
    wasm_cranelift: Vec<u64>,
    wasm_winch: Vec<u64>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Probe {
    schema: u32,
    cases: Vec<ProbeCase>,
    panics: Vec<Panic>,
    unsupported_panics: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Expectation {
    events: Vec<String>,
    exit_code: i32,
    panic_payload: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Panic {
    scenario: String,
    expected: Expectation,
    execution: crate::process::ProcessOutput,
}

pub fn probe_semantics(bytes: &[u8]) -> Result<Value> {
    let probe: Probe = serde_json::from_slice(bytes).context("Read self-probe schema 3")?;
    ensure!(probe.schema == 3, "Unsupported self-probe schema");
    ensure!(
        probe.cases.len() == 1 && probe.unsupported_panics.is_empty(),
        "The self-probe is incomplete"
    );
    for case in &probe.cases {
        ensure!(
            !case.expected.is_empty() && case.expected.len() <= crate::case::MAX_INPUTS,
            "Invalid probe input count"
        );
        ensure!(
            case.interpreter == case.expected
                && case.none == case.expected
                && case.speed == case.expected
                && case.speed_and_size == case.expected
                && case.rustc == case.expected
                && case.wasm_cranelift == case.expected
                && case.wasm_winch == case.expected,
            "The self-probe numeric results differ"
        );
    }
    ensure!(
        probe.panics.len() == 3,
        "The self-probe panic checks are incomplete"
    );
    let mut panics = Vec::new();
    for (panic, scenario) in probe
        .panics
        .iter()
        .zip(["nested-unwind", "thread-join", "uncaught"])
    {
        ensure!(
            panic.scenario == scenario,
            "The self-probe panic order differs"
        );
        let end = match scenario {
            "nested-unwind" => vec!["caught:compiler-lab:nested-panic", "drops:3"],
            "thread-join" => vec!["joined:compiler-lab:thread-panic", "drops:3"],
            _ => vec![],
        };
        let mut events = vec![
            "enter:outer",
            "enter:middle",
            "enter:inner",
            "drop:inner",
            "drop:middle",
            "drop:outer",
        ];
        events.extend(end);
        let payload = match scenario {
            "nested-unwind" => "compiler-lab:nested-panic",
            "thread-join" => "compiler-lab:thread-panic",
            _ => "compiler-lab:uncaught-panic",
        };
        let exit = if scenario == "uncaught" { 101 } else { 0 };
        ensure!(
            panic
                .expected
                .events
                .iter()
                .map(String::as_str)
                .eq(events.iter().copied())
                && panic.expected.exit_code == exit
                && panic.expected.panic_payload == payload,
            "The self-probe panic expectation differs"
        );
        ensure!(
            panic.execution.exit_code == Some(exit)
                && panic.execution.stdout.lines().eq(events.iter().copied())
                && panic.execution.stderr.contains("panicked at")
                && panic.execution.stderr.contains(payload),
            "The self-probe panic result differs"
        );
        let expected_status = if exit == 0 {
            crate::process::ProcessStatus::Success
        } else {
            crate::process::ProcessStatus::Failure
        };
        ensure!(
            panic.execution.status == expected_status,
            "The panic process status differs"
        );
        panics.push(serde_json::json!({"scenario": scenario, "events": events, "exit_code": exit, "payload": payload}));
    }
    Ok(serde_json::json!({"schema": probe.schema, "cases": probe.cases, "panics": panics}))
}

pub fn cargo_product(stdout: &str, package: &str) -> Result<std::path::PathBuf> {
    let mut products = Vec::new();
    for line in stdout.lines().filter(|line| !line.is_empty()) {
        let value: Value = serde_json::from_str(line).context("Read native Cargo JSON evidence")?;
        let reason = value
            .get("reason")
            .and_then(Value::as_str)
            .context("Cargo event lacks a reason")?;
        if reason == "compiler-artifact"
            && value["target"]["name"] == package
            && value["target"]["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
            && value["profile"]["test"] == false
        {
            if let Some(path) = value["executable"].as_str() {
                products.push(path.into());
            }
        }
    }
    ensure!(
        products.len() == 1,
        "Cargo must report exactly one selected executable"
    );
    Ok(products.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_timeout_and_storage_outcomes_survive_admission() {
        for (status, expected) in [
            (
                crate::process::ProcessStatus::Timeout,
                super::super::super::Outcome::Timeout,
            ),
            (
                crate::process::ProcessStatus::StorageLimit,
                super::super::super::Outcome::StorageLimit,
            ),
        ] {
            let process = crate::process::ProcessOutput {
                status,
                exit_code: None,
                stdout: String::new(),
                stderr: "retained native diagnostic".into(),
                elapsed_ms: 1,
            };
            let error = check_process(&process, "product check").unwrap_err();
            assert_eq!(error_outcome(&error), expected);
        }
    }

    #[test]
    fn malformed_and_unsupported_reports_fail() {
        assert!(probe_semantics(b"not JSON").is_err());
        assert!(
            probe_semantics(br#"{"schema":2,"cases":[],"panics":[],"unsupported_panics":[]}"#)
                .is_err()
        );
        assert!(
            probe_semantics(
                br#"{"schema":3,"cases":[],"panics":[],"unsupported_panics":[],"passed":true}"#
            )
            .is_err()
        );
        assert!(cargo_product("{\"passed\":true}", "corpus-consumer").is_err());
    }

    #[test]
    fn stale_products_fail_the_expected_output_check() {
        let mut output = crate::process::ProcessOutput {
            status: crate::process::ProcessStatus::Success,
            exit_code: Some(0),
            stdout: "42\n".into(),
            stderr: String::new(),
            elapsed_ms: 1,
        };
        assert!(product_matches(&output, "42\n"));
        assert!(!product_matches(&output, "43\n"));
        output.exit_code = Some(1);
        assert!(!product_matches(&output, "42\n"));
        output.exit_code = Some(0);
        output.status = crate::process::ProcessStatus::Timeout;
        assert!(!product_matches(&output, "42\n"));
    }
}
