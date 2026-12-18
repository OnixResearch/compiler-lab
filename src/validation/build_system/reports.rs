use super::super::{Session, hash_file, process_passed};
use super::model::Product;
use crate::process::ProcessOutput;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Debug)]
pub struct ProcessFailure {
    pub outcome: super::super::Outcome,
    pub(super) detail: String,
}

impl std::fmt::Display for ProcessFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.detail)
    }
}

impl std::error::Error for ProcessFailure {}

/// A refused command names its status, its exit state, and any captured message.
fn command_failure_detail(label: &str, output: &crate::process::ProcessOutput) -> String {
    let exit = match output.exit_code {
        Some(code) => format!("exit code {code}"),
        None => "no exit code".to_owned(),
    };
    let message = output.stderr.trim();
    if message.is_empty() {
        format!(
            "{label}: {}, {exit}, and it captured no message",
            output.status.label()
        )
    } else {
        format!("{label}: {}, {exit}: {message}", output.status.label())
    }
}

fn check_process(output: &ProcessOutput, label: &str) -> Result<()> {
    if process_passed(output) {
        return Ok(());
    }
    Err(ProcessFailure {
        outcome: super::super::Outcome::from_process(output),
        detail: command_failure_detail(label, output),
    }
    .into())
}

/// Use only for commands that must succeed. Negative controls inspect their own status.
pub(super) fn run_checked(
    session: &mut Session,
    label: &str,
    command: &mut Command,
) -> Result<ProcessOutput> {
    let output = session.run(label, command)?;
    check_process(&output, label).map_err(|error| {
        if let Some(archive) = session.archive(label)
            && let Ok(relative) = archive.strip_prefix(&session.root)
        {
            return error.context(format!(
                "Command record {}/process.json",
                relative.display()
            ));
        }
        error
    })?;
    Ok(output)
}

pub fn error_outcome(error: &anyhow::Error) -> super::super::Outcome {
    error
        .downcast_ref::<ProcessFailure>()
        .map(|failure| failure.outcome)
        .unwrap_or_else(|| super::super::Outcome::from_error(error))
}

/// Stream native stderr under the session budget without the pipe capture limit.
pub fn run_with_stderr_file(
    session: &mut Session,
    label: &str,
    shell: &Path,
    command: &Command,
    stderr: &Path,
) -> Result<crate::process::ProcessOutput> {
    let mut swapped = Command::new(shell);
    swapped
        .args(["-c", "exec \"$@\" 3>&1 1>&2 2>&3 3>&-", "native-stderr"])
        .arg(command.get_program())
        .args(command.get_args());
    if let Some(directory) = command.get_current_dir() {
        swapped.current_dir(directory);
    }
    for (name, value) in command.get_envs() {
        if let Some(value) = value {
            swapped.env(name, value);
        } else {
            swapped.env_remove(name);
        }
    }
    let mut output = session.run_to_file(label, &mut swapped, stderr)?;
    std::mem::swap(&mut output.stdout, &mut output.stderr);
    std::mem::swap(&mut output.stdout_utf8, &mut output.stderr_utf8);
    std::mem::swap(&mut output.stdout_raw, &mut output.stderr_raw);
    Ok(output)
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
    let output = run_checked(session, label, &mut Command::new(executable))?;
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
            && let Some(path) = value["executable"].as_str()
        {
            products.push(path.into());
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

    #[cfg(unix)]
    #[test]
    fn native_stream_evidence_preserves_exact_bytes() -> Result<()> {
        let shell = super::super::super::find_tool("sh")?;
        let temporary = tempfile::tempdir()?;
        let mut session = super::super::super::CommonOptions {
            out: temporary.path().join("evidence"),
            toolchain: "1.99.0".into(),
            timeout_ms: 30000,
            max_storage_mib: 32,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()?;
        for (name, script, exact) in [
            (
                "valid",
                "printf '\\357\\277\\275'; printf 'native trace\\n' >&2",
                true,
            ),
            (
                "invalid",
                "printf '\\377'; printf 'native trace\\n' >&2",
                false,
            ),
        ] {
            let path = session.root.join(format!("{name}.stderr"));
            let output = run_with_stderr_file(
                &mut session,
                name,
                &shell,
                Command::new(&shell).args(["-c", script]),
                &path,
            )?;
            assert!(process_passed(&output));
            let decoded: crate::process::ProcessOutput =
                serde_json::from_slice(&serde_json::to_vec(&output)?)?;
            assert_eq!(decoded.stdout_matches("\u{fffd}"), exact);
            assert!(!decoded.stderr_matches(""));
            assert_eq!(std::fs::read(&path)?, b"native trace\n");
            if !exact {
                assert_eq!(decoded.stdout_raw.as_deref(), Some(&b"\xff"[..]));
            }
        }
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    #[ignore = "Needs the completed optional build-system setup with its declared Nix shell"]
    fn native_stderr_stream_exceeds_capture_limit_without_data_loss() -> Result<()> {
        let path = std::env::var_os("COMPILER_LAB_NATIVE_SETUP")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(".tools/build-system/setup.json"));
        let setup: super::super::model::Setup = serde_json::from_slice(
            &std::fs::read(path).context("Read the completed optional build-system setup")?,
        )?;
        ensure!(setup.schema == 1, "Unsupported build-system setup schema");
        let shell = setup
            .tools
            .get("nix-shell")
            .context("The completed setup lacks the declared Nix shell")?;
        let temporary = tempfile::tempdir()?;
        let mut session = super::super::super::CommonOptions {
            out: temporary.path().join("evidence"),
            toolchain: "1.99.0".into(),
            timeout_ms: 30000,
            max_storage_mib: 32,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()?;
        let path = session.root.join("native-events.jsonl");
        let mut command = Command::new(shell);
        command
            .args([
                "-c",
                r#"test "$NATIVE_STREAM_TEST" = preserved || exit 8
test "$PWD" = "$1" || exit 9
i=0
while [ "$i" -lt 20000 ]; do
  printf '@nix {"action":"result","fields":["native build output"],"id":1,"type":101}\n' >&2
  i=$((i+1))
done
printf '@nix {"action":"stop","id":1}\n' >&2
printf '[{"drvPath":"/nix/store/native.drv","outputs":{"out":"/nix/store/native"}}]\n'
exit 7"#,
                "native-stream-test",
            ])
            .arg(&session.root)
            .current_dir(&session.root)
            .env("NATIVE_STREAM_TEST", "preserved");
        let output = run_with_stderr_file(&mut session, "native-stream", shell, &command, &path)?;
        assert_eq!(output.status, crate::process::ProcessStatus::Failure);
        assert_eq!(output.exit_code, Some(7));
        assert_eq!(
            serde_json::from_str::<Value>(&output.stdout)?[0]["drvPath"],
            "/nix/store/native.drv"
        );
        assert!(output.stderr.is_empty());
        let native = std::fs::read_to_string(path)?;
        assert!(native.len() > 1024 * 1024);
        assert_eq!(native.lines().count(), 20001);
        for line in native.lines() {
            let event: Value = serde_json::from_str(line.strip_prefix("@nix ").unwrap())?;
            assert!(event["action"].is_string());
        }
        assert!(native.ends_with("@nix {\"action\":\"stop\",\"id\":1}\n"));
        Ok(())
    }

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
                peak_group_rss_bytes: None,
                termination: crate::process::ProcessTermination::unknown(
                    crate::process::UnknownTermination::Unavailable,
                ),
                status,
                exit_code: None,
                stdout_utf8: Some(true),
                stderr_utf8: Some(true),
                stdout_raw: None,
                stderr_raw: None,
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
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: crate::process::ProcessStatus::Success,
            exit_code: Some(0),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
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
