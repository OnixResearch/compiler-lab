use anyhow::{Context, Result};
use clap::ValueEnum;
use compiler_lab::process::{self, ProcessOutput, ProcessStatus};
use serde::{Deserialize, Serialize};
use std::{
    any::Any,
    path::Path,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Scenario {
    NestedUnwind,
    ThreadJoin,
    Uncaught,
}

impl Scenario {
    pub const ALL: [Self; 3] = [Self::NestedUnwind, Self::ThreadJoin, Self::Uncaught];

    pub fn name(self) -> &'static str {
        match self {
            Self::NestedUnwind => "nested-unwind",
            Self::ThreadJoin => "thread-join",
            Self::Uncaught => "uncaught",
        }
    }

    fn payload(self) -> &'static str {
        match self {
            Self::NestedUnwind => "compiler-lab:nested-panic",
            Self::ThreadJoin => "compiler-lab:thread-panic",
            Self::Uncaught => "compiler-lab:uncaught-panic",
        }
    }

    fn expected(self) -> Expectation {
        let events: &[&str] = match self {
            Self::NestedUnwind => &[
                "enter:outer",
                "enter:middle",
                "enter:inner",
                "drop:inner",
                "drop:middle",
                "drop:outer",
                "caught:compiler-lab:nested-panic",
                "drops:3",
            ],
            Self::ThreadJoin => &[
                "enter:outer",
                "enter:middle",
                "enter:inner",
                "drop:inner",
                "drop:middle",
                "drop:outer",
                "joined:compiler-lab:thread-panic",
                "drops:3",
            ],
            Self::Uncaught => &[
                "enter:outer",
                "enter:middle",
                "enter:inner",
                "drop:inner",
                "drop:middle",
                "drop:outer",
            ],
        };
        Expectation {
            events: events.iter().map(|event| (*event).to_owned()).collect(),
            exit_code: if self == Self::Uncaught { 101 } else { 0 },
            panic_payload: self.payload().to_owned(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Expectation {
    pub events: Vec<String>,
    pub exit_code: i32,
    pub panic_payload: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanicCheck {
    pub scenario: Scenario,
    pub expected: Expectation,
    pub execution: ProcessOutput,
}

impl PanicCheck {
    pub fn passed(&self) -> bool {
        let expected = self.scenario.expected();
        let status = if expected.exit_code == 0 {
            ProcessStatus::Success
        } else {
            ProcessStatus::Failure
        };
        self.expected == expected
            && self.execution.status == status
            && self.execution.exit_code == Some(expected.exit_code)
            && self
                .execution
                .stdout
                .lines()
                .eq(expected.events.iter().map(String::as_str))
            && self.execution.stderr.contains("panicked at")
            && self.execution.stderr.contains(&expected.panic_payload)
    }

    pub fn semantic_eq(&self, other: &Self) -> bool {
        self.scenario == other.scenario
            && self.expected == other.expected
            && self.execution.status == other.execution.status
            && self.execution.exit_code == other.execution.exit_code
            && self
                .execution
                .stdout
                .lines()
                .eq(other.execution.stdout.lines())
            && self.passed() == other.passed()
    }
}

struct DropEffect<'a> {
    name: &'static str,
    drops: &'a AtomicUsize,
}

impl Drop for DropEffect<'_> {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
        println!("drop:{}", self.name);
    }
}

#[inline(never)]
fn inner(drops: &AtomicUsize, payload: &'static str) {
    let _effect = DropEffect {
        name: "inner",
        drops,
    };
    println!("enter:inner");
    panic!("{payload}");
}

#[inline(never)]
fn middle(drops: &AtomicUsize, payload: &'static str) {
    let _effect = DropEffect {
        name: "middle",
        drops,
    };
    println!("enter:middle");
    inner(drops, payload);
}

#[inline(never)]
fn outer(drops: &AtomicUsize, payload: &'static str) {
    let _effect = DropEffect {
        name: "outer",
        drops,
    };
    println!("enter:outer");
    middle(drops, payload);
}

fn payload_matches(payload: &(dyn Any + Send), expected: &str) -> bool {
    payload
        .downcast_ref::<String>()
        .is_some_and(|value| value == expected)
        || payload
            .downcast_ref::<&str>()
            .is_some_and(|value| *value == expected)
}

fn nested_unwind() -> bool {
    let drops = AtomicUsize::new(0);
    let payload = Scenario::NestedUnwind.payload();
    let result = std::panic::catch_unwind(|| outer(&drops, payload));
    let caught = result
        .err()
        .is_some_and(|error| payload_matches(error.as_ref(), payload));
    if caught {
        println!("caught:{payload}");
    }
    let count = drops.load(Ordering::SeqCst);
    println!("drops:{count}");
    caught && count == 3
}

fn thread_join() -> bool {
    let drops = AtomicUsize::new(0);
    let payload = Scenario::ThreadJoin.payload();
    let joined = std::thread::scope(|scope| scope.spawn(|| outer(&drops, payload)).join());
    let caught = joined
        .err()
        .is_some_and(|error| payload_matches(error.as_ref(), payload));
    if caught {
        println!("joined:{payload}");
    }
    let count = drops.load(Ordering::SeqCst);
    println!("drops:{count}");
    caught && count == 3
}

pub fn execute(scenario: Scenario) -> Result<bool> {
    match scenario {
        Scenario::NestedUnwind => Ok(nested_unwind()),
        Scenario::ThreadJoin => Ok(thread_join()),
        Scenario::Uncaught => {
            outer(&AtomicUsize::new(0), scenario.payload());
            Ok(false)
        }
    }
}

pub fn run(binary: &Path, scenario: Scenario, timeout: Duration) -> Result<PanicCheck> {
    let mut command = Command::new(binary);
    command.args(["panic-probe", "--scenario", scenario.name()]);
    let execution = process::run_command(&mut command, timeout)
        .with_context(|| format!("Execute panic scenario {}", scenario.name()))?;
    Ok(PanicCheck {
        scenario,
        expected: scenario.expected(),
        execution,
    })
}

#[cfg(test)]
pub(crate) fn passing_checks() -> Vec<PanicCheck> {
    Scenario::ALL
        .into_iter()
        .map(|scenario| {
            let expected = scenario.expected();
            let execution = ProcessOutput {
                peak_group_rss_bytes: None,
                termination: compiler_lab::process::ProcessTermination::unknown(
                    compiler_lab::process::UnknownTermination::Unavailable,
                ),
                status: if expected.exit_code == 0 {
                    ProcessStatus::Success
                } else {
                    ProcessStatus::Failure
                },
                exit_code: Some(expected.exit_code),
                stdout_utf8: Some(true),
                stderr_utf8: Some(true),
                stdout_raw: None,
                stderr_raw: None,
                stdout: format!("{}\n", expected.events.join("\n")),
                stderr: format!(
                    "thread 'probe' panicked at probe.rs:1:1:\n{}\n",
                    expected.panic_payload
                ),
                elapsed_ms: 0,
            };
            PanicCheck {
                scenario,
                expected,
                execution,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catch_and_join_observe_real_destructor_effects() {
        assert!(nested_unwind());
        assert!(thread_join());
    }

    #[test]
    fn abort_timeout_and_false_success_fail() {
        for mut check in passing_checks() {
            assert!(check.passed());
            let expected_code = check.execution.exit_code;
            let expected_status = check.execution.status.clone();
            check.execution.exit_code = None;
            check.execution.status = ProcessStatus::Failure;
            assert!(!check.passed());
            check.execution.exit_code = expected_code;
            check.execution.status = ProcessStatus::Timeout;
            assert!(!check.passed());
            check.execution.status = expected_status;
            check.execution.stderr.clear();
            assert!(!check.passed());
        }
        let mut uncaught = passing_checks().pop().unwrap();
        uncaught.execution.status = ProcessStatus::Success;
        uncaught.execution.exit_code = Some(0);
        assert!(!uncaught.passed());
    }

    #[test]
    fn absent_or_reordered_destructors_fail() {
        for mut check in passing_checks() {
            check.execution.stdout = check.execution.stdout.replace("drop:middle\n", "");
            assert!(!check.passed());
        }
        let mut check = passing_checks().remove(0);
        check.execution.stdout = check
            .execution
            .stdout
            .replace("drop:inner\ndrop:middle", "drop:middle\ndrop:inner");
        assert!(!check.passed());
    }

    #[test]
    fn altered_expectations_cannot_accept_a_defect() {
        let mut check = passing_checks().remove(0);
        check.expected.events.retain(|event| event != "drop:middle");
        check.execution.stdout = check.execution.stdout.replace("drop:middle\n", "");
        assert!(!check.passed());
    }
}
