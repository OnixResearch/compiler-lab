use super::{Artifact, artifact};
use crate::process::{ProcessStatus, ProcessTrace, run_command_traced};
use crate::storage::{StorageBudget, StorageLimits};
use crate::validation::Session;
use anyhow::{Result, ensure};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::process::Command;
use std::time::Duration;

pub(super) struct Observation {
    pub name: &'static str,
    pub trace: ProcessTrace,
    pub execution: Artifact,
    pub passed: bool,
    pub expected_error: bool,
}

#[derive(Serialize)]
struct Evidence {
    command: Artifact,
    timeout_ms: u64,
    storage_limits: Option<StorageLimits>,
    output: Option<crate::process::ProcessOutput>,
    error: Option<String>,
    checks: BTreeMap<&'static str, bool>,
    redirected_stdout: Option<Artifact>,
}

struct Scenario {
    name: &'static str,
    script: Option<&'static str>,
    timeout_ms: u64,
    max_bytes: Option<u64>,
    redirect: bool,
    status: ProcessStatus,
}

pub(super) fn run(session: &mut Session) -> Result<Vec<Observation>> {
    let scenarios = [
        Scenario {
            name: "normal-exit",
            script: Some("printf retained; printf diagnostic >&2; exit 0"),
            timeout_ms: 5000,
            max_bytes: Some(1024),
            redirect: false,
            status: ProcessStatus::Success,
        },
        Scenario {
            name: "nonzero-exit",
            script: Some("printf failed >&2; exit 7"),
            timeout_ms: 5000,
            max_bytes: None,
            redirect: false,
            status: ProcessStatus::Failure,
        },
        Scenario {
            name: "redirected-stdout",
            script: Some("printf streamed; printf diagnostic >&2; exit 0"),
            timeout_ms: 5000,
            max_bytes: None,
            redirect: true,
            status: ProcessStatus::Success,
        },
        Scenario {
            name: "exited-parent-open-pipes",
            script: Some("sleep 30 & exit 0"),
            timeout_ms: 80,
            max_bytes: None,
            redirect: false,
            status: ProcessStatus::Timeout,
        },
        Scenario {
            name: "timeout-descendants",
            script: Some("(sleep 1; printf escaped > \"$2\") & wait"),
            timeout_ms: 80,
            max_bytes: None,
            redirect: false,
            status: ProcessStatus::Timeout,
        },
        Scenario {
            name: "storage-precheck",
            script: Some("printf spawned > \"$2\""),
            timeout_ms: 5000,
            max_bytes: Some(1),
            redirect: true,
            status: ProcessStatus::StorageLimit,
        },
        Scenario {
            name: "storage-stop",
            script: Some(
                "(sleep 1; printf escaped > \"$2\") & printf retained; dd if=/dev/zero of=\"$1\" bs=2048 count=1 2>/dev/null; printf diagnostic >&2; wait",
            ),
            timeout_ms: 5000,
            max_bytes: Some(1024),
            redirect: false,
            status: ProcessStatus::StorageLimit,
        },
        Scenario {
            name: "late-storage",
            script: Some("printf abcd > \"$1\"; printf retained; exit 0"),
            timeout_ms: 5000,
            max_bytes: Some(3),
            redirect: false,
            status: ProcessStatus::StorageLimit,
        },
        Scenario {
            name: "streamed-storage",
            script: Some(
                "dd if=/dev/zero bs=2048 count=1 2>/dev/null; printf diagnostic >&2; sleep 30",
            ),
            timeout_ms: 5000,
            max_bytes: Some(1024),
            redirect: true,
            status: ProcessStatus::StorageLimit,
        },
        Scenario {
            name: "storage-over-timeout",
            script: Some("printf abcd > \"$1\"; sleep 30"),
            timeout_ms: 80,
            max_bytes: Some(3),
            redirect: false,
            status: ProcessStatus::StorageLimit,
        },
        Scenario {
            name: "spawn-error-incomplete",
            script: None,
            timeout_ms: 5000,
            max_bytes: None,
            redirect: false,
            status: ProcessStatus::Failure,
        },
    ];
    scenarios
        .into_iter()
        .map(|scenario| observe(session, scenario))
        .collect()
}

fn observe(session: &mut Session, scenario: Scenario) -> Result<Observation> {
    session.check_storage()?;
    let relative = format!("executions/{}", scenario.name);
    let directory = session.root.join(&relative);
    let owned = directory.join("budget");
    fs::create_dir_all(&owned)?;
    let large = owned.join("large");
    let marker = directory.join("escaped");
    let stdout = owned.join("stdout");
    if scenario.name == "storage-precheck" {
        fs::write(&stdout, "retain")?;
    }
    let limits = scenario.max_bytes.map(|max_bytes| StorageLimits {
        max_bytes,
        min_free_bytes: 0,
    });
    let budget = limits
        .map(|limits| StorageBudget::new(&owned, limits))
        .transpose()?;
    let mut command = if let Some(script) = scenario.script {
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(script)
            .arg("sh")
            .arg(&large)
            .arg(&marker);
        command
    } else {
        Command::new(directory.join("absent-executable"))
    };
    command.current_dir(&directory);
    let archive = session.command_archive(scenario.name, &command)?;
    let command_artifact = artifact(&archive.join("command.json"))?;
    let timeout = Duration::from_millis(scenario.timeout_ms).min(session.timeout);
    let (result, trace) = run_command_traced(
        &mut command,
        timeout,
        scenario.redirect.then_some(stdout.as_path()),
        budget.as_ref(),
    );
    let expected_error = scenario.script.is_none();
    let error_is_not_found = result.as_ref().err().is_some_and(|error| {
        error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    });
    let (output, error) = match result {
        Ok(output) => (Some(output), None),
        Err(error) => (None, Some(format!("{error:#}"))),
    };
    let mut checks = BTreeMap::new();
    if expected_error {
        checks.insert("spawn_rejected", output.is_none() && error_is_not_found);
    } else {
        checks.insert(
            "status",
            output
                .as_ref()
                .is_some_and(|output| output.status == scenario.status),
        );
        checks.insert(
            "bounded_return",
            output
                .as_ref()
                .is_some_and(|output| output.elapsed_ms < 10000),
        );
    }
    if let Some(output) = &output {
        match scenario.name {
            "normal-exit" => {
                checks.insert("captured_stdout", output.stdout == "retained");
                checks.insert("captured_stderr", output.stderr == "diagnostic");
                checks.insert("exit_status", output.exit_code == Some(0));
            }
            "nonzero-exit" => {
                checks.insert("exit_status", output.exit_code == Some(7));
                checks.insert("captured_stderr", output.stderr == "failed");
            }
            "redirected-stdout" => {
                checks.insert("redirected_bytes", fs::read(&stdout)? == b"streamed");
                checks.insert("empty_capture", output.stdout.is_empty());
                checks.insert("captured_stderr", output.stderr == "diagnostic");
            }
            "exited-parent-open-pipes" => {
                checks.insert("parent_exit_collected", output.exit_code == Some(0));
                checks.insert("deadline_return", output.elapsed_ms < 3000);
            }
            "timeout-descendants" | "storage-stop" => {
                std::thread::sleep(Duration::from_millis(1200));
                checks.insert("descendant_stopped", !marker.exists());
                if scenario.name == "storage-stop" {
                    checks.insert(
                        "diagnostics_retained",
                        output.stdout == "retained" && output.stderr.starts_with("diagnostic"),
                    );
                    checks.insert("owned_bytes", fs::metadata(&large)?.len() == 2048);
                }
            }
            "storage-precheck" => {
                checks.insert(
                    "spawn_prevented",
                    !marker.exists() && output.exit_code.is_none(),
                );
                checks.insert("existing_output_preserved", fs::read(&stdout)? == b"retain");
            }
            "late-storage" => {
                checks.insert("successful_child_overridden", output.exit_code == Some(0));
                checks.insert("captured_stdout", output.stdout == "retained");
                checks.insert("owned_bytes", fs::read(&large)? == b"abcd");
            }
            "streamed-storage" => {
                checks.insert("streamed_bytes", fs::metadata(&stdout)?.len() == 2048);
                checks.insert("empty_capture", output.stdout.is_empty());
                checks.insert(
                    "diagnostics_retained",
                    output.stderr.starts_with("diagnostic"),
                );
            }
            "storage-over-timeout" => {
                checks.insert("owned_bytes", fs::read(&large)? == b"abcd");
                checks.insert(
                    "timeout_observed",
                    trace.events.iter().any(|event| {
                        matches!(
                            event,
                            crate::process::ProcessEvent::Stop {
                                cause: crate::process::StopCause::Timeout
                            }
                        )
                    }),
                );
            }
            _ => {}
        }
    }
    let passed = checks.values().all(|passed| *passed);
    ensure!(!checks.is_empty(), "The scenario has no behavior checks");
    let redirected_stdout = if scenario.redirect && stdout.is_file() {
        Some(artifact(&stdout)?)
    } else {
        None
    };
    let evidence = Evidence {
        command: command_artifact,
        timeout_ms: timeout.as_millis() as u64,
        storage_limits: limits,
        output,
        error,
        checks,
        redirected_stdout,
    };
    session.write(&format!("{relative}/execution.json"), &evidence)?;
    let execution = artifact(&directory.join("execution.json"))?;
    session.check_storage()?;
    Ok(Observation {
        name: scenario.name,
        trace,
        execution,
        passed,
        expected_error,
    })
}
