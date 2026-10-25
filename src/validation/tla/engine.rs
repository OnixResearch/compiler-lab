//! Use native TLC records as model-check evidence.

use super::super::{Outcome, Session, hash_file, process_passed, require_tool_output, tools};
use crate::process::{ProcessOutput, ProcessStatus};
use crate::rust_backend::UnavailableTool;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize)]
pub(super) struct ToolEvidence {
    pub java: PathBuf,
    pub java_blake3: String,
    pub java_version: String,
    pub jar: PathBuf,
    pub jar_blake3: String,
    pub tlc_version: String,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Tool {
    pub java: PathBuf,
    pub jar: PathBuf,
    pub evidence: ToolEvidence,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct NativeEvidence {
    command: super::Artifact,
    process: super::Artifact,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Check {
    pub outcome: Outcome,
    pub exit_code: Option<i32>,
    pub completed: bool,
    pub distinct_states: Option<u64>,
    pub generated_states: Option<u64>,
    pub queue_remaining: Option<u64>,
    pub temporal_checked: bool,
    pub violation: Option<String>,
    pub counterexample_states: usize,
    pub detail: Option<String>,
    pub evidence: Option<NativeEvidence>,
}

pub(super) fn resolve(
    session: &mut Session,
    java: Option<&Path>,
    jar: Option<&Path>,
) -> Result<Tool> {
    let java_environment = env::var_os("COMPILER_LAB_TLA_JAVA").map(PathBuf::from);
    let java = tools::locate(java.or(java_environment.as_deref()), "java").map_err(|error| {
        UnavailableTool {
            tool: "java".to_owned(),
            detail: format!("{error:#}"),
        }
    })?;
    let java = fs::canonicalize(java).context("Resolve the Java file")?;
    let jar_environment = env::var_os("COMPILER_LAB_TLA2TOOLS").map(PathBuf::from);
    let jar = jar
        .or(jar_environment.as_deref())
        .ok_or_else(|| UnavailableTool {
            tool: "tlc".to_owned(),
            detail: "Set COMPILER_LAB_TLA2TOOLS or select a TLC JAR".to_owned(),
        })?;
    if !jar.is_file() {
        return Err(UnavailableTool {
            tool: "tlc".to_owned(),
            detail: format!("The TLC JAR does not exist at {}", jar.display()),
        }
        .into());
    }
    let jar = fs::canonicalize(jar).context("Resolve the TLC JAR")?;
    let java_blake3 = hash_file(&java)?;
    let jar_blake3 = hash_file(&jar)?;

    let mut command = Command::new(&java);
    command.arg("-version");
    let output = session.run("tla-java-version", &mut command)?;
    require_tool_output(&output, "java")?;
    ensure!(process_passed(&output), "The Java version command failed");
    let java_version = format!("{}{}", output.stdout, output.stderr);
    ensure!(!java_version.trim().is_empty(), "The Java version is empty");

    // TLC 2.19 has no version option. Its help command prints the version and exits 1.
    let mut command = java_command(&java, &jar);
    command.arg("-help");
    let output = session.run("tla-tlc-version", &mut command)?;
    if matches!(
        output.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit
    ) {
        require_tool_output(&output, "tlc")?;
    }
    ensure!(
        matches!(
            output.status,
            ProcessStatus::Success | ProcessStatus::Failure
        ) && matches!(output.exit_code, Some(0 | 1)),
        "The TLC version command failed"
    );
    let tlc_version = output
        .stdout
        .lines()
        .chain(output.stderr.lines())
        .map(str::trim)
        .find(|line| line.starts_with("TLC - ") && line.contains(" - Version "))
        .context("The TLC help output has no native version")?
        .to_owned();
    let evidence = ToolEvidence {
        java: java.clone(),
        java_blake3,
        java_version,
        jar: jar.clone(),
        jar_blake3,
        tlc_version,
    };
    Ok(Tool {
        java,
        jar,
        evidence,
    })
}

fn java_command(java: &Path, jar: &Path) -> Command {
    let mut command = Command::new(java);
    command.args(["-Xmx256m", "-XX:+UseParallelGC", "-cp"]);
    command.arg(jar).arg("tlc2.TLC");
    command
}

impl Tool {
    pub(super) fn check(
        &self,
        session: &mut Session,
        label: &str,
        directory: &Path,
        module: &str,
        config: &str,
    ) -> Result<Check> {
        let directory = fs::canonicalize(directory).context("Resolve the TLC model directory")?;
        // The Session counter also identifies the command archive for this check.
        let metadir = directory.join(format!("states-{:06}", session.sequence));
        ensure!(
            !metadir.try_exists()?,
            "The TLC state directory already exists"
        );
        let mut command = java_command(&self.java, &self.jar);
        command
            .current_dir(directory)
            .args([
                "-workers", "1", "-fp", "0", "-seed", "1", "-tool", "-metadir",
            ])
            .arg(metadir)
            .arg("-config")
            .arg(config)
            .arg(module);
        let archive = session.command_archive(label, &command)?;
        let output = session.capture(&mut command, &archive, None)?;
        let mut check = interpret(&output);
        check.evidence = Some(NativeEvidence {
            command: super::artifact(&archive.join("command.json"))?,
            process: super::artifact(&archive.join("process.json"))?,
        });
        Ok(check)
    }
}

#[derive(Default)]
struct Native {
    mode: bool,
    started: bool,
    initial: bool,
    success: bool,
    finished: bool,
    stats: Option<(u64, u64, u64)>,
    depth: bool,
    temporal_expected: bool,
    temporal_complete_space: bool,
    temporal_finished: bool,
    violation: Option<String>,
    counterexample_states: usize,
    error: Option<String>,
}

impl Native {
    fn record(&mut self, code: u32, class: u8, body: &str) -> Result<()> {
        ensure!(class <= 4, "The TLC record class is invalid");
        if matches!(class, 1 | 2) && self.error.is_none() {
            self.error = Some(format!("TLC {code}: {}", body.trim()));
        }
        match code {
            2107 | 2108 | 2110 | 2112 => {
                let prefix = match code {
                    2108 => "Property ",
                    2112 => "Action property ",
                    _ => "Invariant ",
                };
                let name = body
                    .strip_prefix(prefix)
                    .and_then(|body| body.split_once(" is violated"))
                    .map(|(name, _)| name)
                    .filter(|name| !name.is_empty() && !name.chars().any(char::is_whitespace))
                    .context("The TLC violation record has no property name")?;
                ensure!(class == 1, "The TLC violation record class is invalid");
                self.violation.get_or_insert_with(|| name.to_owned());
                if matches!(code, 2107 | 2108) {
                    self.counterexample_states += 1;
                }
            }
            2114 | 2116 => {
                ensure!(class == 1, "The TLC violation record class is invalid");
                self.violation.get_or_insert_with(|| {
                    if code == 2114 {
                        "deadlock"
                    } else {
                        "temporal_properties"
                    }
                    .to_owned()
                });
            }
            2187 => {
                ensure!(class == 0, "The TLC mode record class is invalid");
                ensure!(
                    body.starts_with("Running breadth-first search Model-Checking"),
                    "The TLC search mode is not breadth-first"
                );
                self.mode = true;
            }
            2185 => {
                ensure!(
                    class == 0 && !self.started,
                    "The TLC start record is invalid"
                );
                self.started = true;
            }
            2190 | 2191 | 2207 | 2208 => {
                ensure!(class == 0, "The TLC initial-state record class is invalid");
                self.initial = true;
            }
            2212 => self.temporal_expected = true,
            2192 => {
                ensure!(class == 0, "The TLC temporal record class is invalid");
                self.temporal_expected = true;
                self.temporal_complete_space = body.contains("for the complete state space");
                self.temporal_finished = false;
            }
            2267 => {
                ensure!(
                    class == 0,
                    "The TLC temporal completion record class is invalid"
                );
                self.temporal_finished = self.temporal_complete_space;
            }
            2193 => {
                ensure!(
                    class == 0 && !self.success,
                    "The TLC success record is invalid"
                );
                ensure!(
                    body.starts_with("Model checking completed. No error has been found."),
                    "The TLC success record has invalid text"
                );
                self.success = true;
            }
            2199 => {
                ensure!(
                    class == 0 && self.stats.is_none(),
                    "The TLC final statistics record is invalid"
                );
                self.stats = Some(state_counts(body)?);
            }
            2194 => {
                ensure!(class == 0, "The TLC search-depth record class is invalid");
                self.depth = true;
            }
            2186 => {
                ensure!(
                    class == 0 && !self.finished,
                    "The TLC completion record is invalid"
                );
                self.finished = true;
            }
            2216 | 2217 => {
                ensure!(class == 4, "The TLC state record class is invalid");
                self.counterexample_states += 1;
            }
            // These warnings state that TLC cannot check the requested temporal behavior.
            2279 | 2284 => {
                self.error
                    .get_or_insert_with(|| format!("TLC {code}: {}", body.trim()));
            }
            _ => {}
        }
        Ok(())
    }
}

fn state_counts(body: &str) -> Result<(u64, u64, u64)> {
    let (generated, rest) = body
        .split_once(" states generated, ")
        .context("The TLC statistics have no generated-state count")?;
    let (distinct, rest) = rest
        .split_once(" distinct states found, ")
        .context("The TLC statistics have no distinct-state count")?;
    let queued = rest
        .strip_suffix(" states left on queue.")
        .context("The TLC statistics have no queue count")?;
    Ok((generated.parse()?, distinct.parse()?, queued.parse()?))
}

fn parse_stream(text: &str, native: &mut Native) -> Result<()> {
    let mut open: Option<(u32, u8, usize)> = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let value = line.trim_end_matches(['\r', '\n']);
        if let Some(header) = value.strip_prefix("@!@!@STARTMSG ") {
            ensure!(open.is_none(), "The TLC records overlap");
            let header = header
                .strip_suffix(" @!@!@")
                .context("The TLC record header is incomplete")?;
            let (code, class) = header
                .split_once(':')
                .context("The TLC record header has no class")?;
            open = Some((code.parse()?, class.parse()?, offset + line.len()));
        } else if let Some(end) = value.strip_prefix("@!@!@ENDMSG ") {
            let end: u32 = end
                .strip_suffix(" @!@!@")
                .context("The TLC record footer is incomplete")?
                .parse()?;
            let (code, class, start) = open.take().context("The TLC record has no header")?;
            ensure!(
                code == end,
                "The TLC record footer does not match its header"
            );
            native.record(
                code,
                class,
                text[start..offset].trim_end_matches(['\r', '\n']),
            )?;
        } else if open.is_none() {
            ensure!(
                value.is_empty()
                    || value.starts_with("Parsing file ")
                    || value.starts_with("Semantic processing of module ")
                    || value.starts_with("Linting of module "),
                "Unexpected text outside a TLC record: {value}"
            );
        }
        offset += line.len();
    }
    ensure!(open.is_none(), "The final TLC record is incomplete");
    Ok(())
}

fn interpret(output: &ProcessOutput) -> Check {
    let mut native = Native::default();
    let stdout_error = parse_stream(&output.stdout, &mut native).err();
    let stderr_error = parse_stream(&output.stderr, &mut native).err();
    let protocol_error = stdout_error.or(stderr_error);
    let complete_search = native.mode
        && native.started
        && native.initial
        && native.depth
        && native.stats.is_some_and(|(generated, distinct, queued)| {
            distinct > 0 && generated >= distinct && queued == 0
        });
    let temporal_checked = native.temporal_complete_space && native.temporal_finished;
    let passed = process_passed(output)
        && native.finished
        && native.success
        && complete_search
        && (!native.temporal_expected || temporal_checked)
        && protocol_error.is_none()
        && native.error.is_none()
        && native.violation.is_none()
        && native.counterexample_states == 0;
    let outcome = match output.status {
        ProcessStatus::Timeout => Outcome::Timeout,
        ProcessStatus::StorageLimit => Outcome::StorageLimit,
        _ if protocol_error.is_some() => Outcome::HarnessError,
        _ if native.violation.is_some() => Outcome::Fail,
        _ if passed => Outcome::Pass,
        _ => Outcome::HarnessError,
    };
    let detail = if passed {
        None
    } else if let Some(error) = protocol_error {
        Some(format!("Invalid native TLC output: {error:#}"))
    } else if let Some(error) = native.error {
        Some(error)
    } else {
        Some(format!(
            "TLC evidence is incomplete: process={:?}, exit={:?}, completion={}, success={}, full_search={}, temporal={}",
            output.status,
            output.exit_code,
            native.finished,
            native.success,
            complete_search,
            !native.temporal_expected || temporal_checked
        ))
    };
    Check {
        outcome,
        exit_code: output.exit_code,
        completed: native.finished,
        distinct_states: native.stats.map(|(_, distinct, _)| distinct),
        generated_states: native.stats.map(|(generated, _, _)| generated),
        queue_remaining: native.stats.map(|(_, _, queued)| queued),
        temporal_checked,
        violation: native.violation,
        counterexample_states: native.counterexample_states,
        detail,
        evidence: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(code: u32, class: u8, body: &str) -> String {
        format!("@!@!@STARTMSG {code}:{class} @!@!@\n{body}\n@!@!@ENDMSG {code} @!@!@\n")
    }

    fn success() -> String {
        [
            record(2187, 0, "Running breadth-first search Model-Checking with fp 0 and seed 1 with 1 worker"),
            record(2185, 0, "Starting... (2026-10-25 18:30:19)"),
            record(2190, 0, "Finished computing initial states: 1 distinct state generated at 2026-10-25 18:30:19."),
            record(2212, 0, "Implied-temporal checking--satisfiability problem has 1 branches."),
            record(2192, 0, "Checking temporal properties for the complete state space with 52 total distinct states at (2026-10-25 18:30:19)"),
            record(2267, 0, "Finished checking temporal properties in 00s at 2026-10-25 18:30:19"),
            record(2193, 0, "Model checking completed. No error has been found."),
            record(2199, 0, "111 states generated, 52 distinct states found, 0 states left on queue."),
            record(2194, 0, "The depth of the complete state graph search is 9."),
            record(2186, 0, "Finished in 270ms at (2026-10-25 18:30:19)"),
        ].concat()
    }

    fn output(stdout: String) -> ProcessOutput {
        ProcessOutput {
            status: ProcessStatus::Success,
            exit_code: Some(0),
            stdout,
            stderr: String::new(),
            elapsed_ms: 270,
        }
    }

    #[test]
    fn zero_exit_and_success_text_do_not_replace_complete_native_evidence() {
        let valid = success();
        assert_eq!(interpret(&output(valid.clone())).outcome, Outcome::Pass);
        let cases = [
            "Model checking completed. No error has been found.\n".to_owned(),
            valid.replace(
                &record(2186, 0, "Finished in 270ms at (2026-10-25 18:30:19)"),
                "",
            ),
            valid.replace("0 states left on queue.", "1 states left on queue."),
            valid.replace("111 states generated", "1 states generated"),
            valid
                .replace("STARTMSG 2199:0", "STARTMSG 2200:0")
                .replace("ENDMSG 2199", "ENDMSG 2200"),
            valid.replace(
                &record(
                    2267,
                    0,
                    "Finished checking temporal properties in 00s at 2026-10-25 18:30:19",
                ),
                "",
            ),
            valid.replace(
                "for the complete state space",
                "for the current state space",
            ),
            format!("{valid}@!@!@STARTMSG 1000:1 @!@!@\n"),
            valid.replace("ENDMSG 2186", "ENDMSG 2185"),
            format!(
                "{valid}{}",
                record(
                    2199,
                    0,
                    "111 states generated, 52 distinct states found, 0 states left on queue."
                )
            ),
        ];
        for text in cases {
            assert_eq!(interpret(&output(text)).outcome, Outcome::HarnessError);
        }
    }

    #[test]
    fn native_errors_override_success_evidence_and_zero_exit() {
        for (code, body) in [
            (2171, "Parsing or semantic analysis failed."),
            (5002, "The configuration file is invalid."),
            (2111, "Evaluating invariant TypeOK failed."),
        ] {
            let mut process = output(format!("{}{}", success(), record(code, 1, body)));
            assert_eq!(interpret(&process).outcome, Outcome::HarnessError);
            process.stdout = success();
            process.stderr = "Semantic errors:\n*** Errors: 1\n".to_owned();
            assert_eq!(interpret(&process).outcome, Outcome::HarnessError);
        }
        let mut process = output(success());
        process.status = ProcessStatus::Failure;
        process.exit_code = Some(1);
        assert_ne!(interpret(&process).outcome, Outcome::Pass);
    }

    #[test]
    fn native_counterexample_retains_name_counts_and_completion() {
        let mut text = record(2110, 1, "Invariant AtMostOneSignal is violated.");
        for state in 1..=5 {
            text.push_str(&record(
                2217,
                4,
                &format!("{state}: <State>\n/\\ signals = 2"),
            ));
        }
        text.push_str(&record(
            2199,
            0,
            "50 states generated, 28 distinct states found, 11 states left on queue.",
        ));
        text.push_str(&record(
            2186,
            0,
            "Finished in 269ms at (2026-10-25 18:31:58)",
        ));
        let mut process = output(text);
        process.status = ProcessStatus::Failure;
        process.exit_code = Some(12);
        let check = interpret(&process);
        assert_eq!(check.outcome, Outcome::Fail);
        assert_eq!(check.violation.as_deref(), Some("AtMostOneSignal"));
        assert_eq!(check.counterexample_states, 5);
        assert_eq!(check.generated_states, Some(50));
        assert_eq!(check.distinct_states, Some(28));
        assert_eq!(check.queue_remaining, Some(11));
        assert!(check.completed);
    }

    #[test]
    fn native_deadlock_and_temporal_failures_are_not_parser_errors() {
        for (code, body, violation) in [
            (2114, "Deadlock reached.", "deadlock"),
            (
                2116,
                "Temporal properties were violated.",
                "temporal_properties",
            ),
            (
                2107,
                "Invariant TypeOK is violated by the initial state:\n/\\ phase = 0",
                "TypeOK",
            ),
            (2112, "Action property StepOK is violated.", "StepOK"),
        ] {
            let check = interpret(&output(record(code, 1, body)));
            assert_eq!(check.outcome, Outcome::Fail);
            assert_eq!(check.violation.as_deref(), Some(violation));
            assert!(!check.completed);
        }
    }

    #[test]
    fn process_limits_override_native_success_and_counterexamples() {
        for (status, expected) in [
            (ProcessStatus::Timeout, Outcome::Timeout),
            (ProcessStatus::StorageLimit, Outcome::StorageLimit),
        ] {
            for text in [success(), record(2114, 1, "Deadlock reached.")] {
                let mut process = output(text);
                process.status = status.clone();
                process.exit_code = None;
                assert_eq!(interpret(&process).outcome, expected);
            }
        }
    }
}
