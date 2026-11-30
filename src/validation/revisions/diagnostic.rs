use crate::process::{ProcessOutput, ProcessStatus, TerminationState};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedDiagnostic {
    #[serde(rename = "crate")]
    pub(super) crate_name: String,
    pub(super) code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
}

#[derive(Deserialize)]
struct Diagnostic<'a> {
    #[serde(rename = "$message_type")]
    kind: &'a str,
    level: &'a str,
    #[serde(borrow)]
    message: Cow<'a, str>,
    code: Option<Code<'a>>,
    #[serde(borrow)]
    spans: Vec<Span<'a>>,
}

#[derive(Deserialize)]
struct Code<'a> {
    code: &'a str,
}

#[derive(Deserialize)]
struct Span<'a> {
    #[serde(borrow)]
    file_name: Cow<'a, str>,
    is_primary: bool,
}

impl ExpectedDiagnostic {
    pub(super) fn validate(
        &self,
        names: &BTreeSet<String>,
        sources: &BTreeMap<String, String>,
    ) -> Result<()> {
        ensure!(
            names.contains(&self.crate_name),
            "Unknown diagnostic crate: {}",
            self.crate_name
        );
        ensure!(
            self.code.len() == 5
                && self.code.starts_with('E')
                && self.code[1..].bytes().all(|b| b.is_ascii_digit()),
            "Expected a stable rustc error code of the form E0123"
        );
        if let Some(file) = &self.file {
            ensure!(
                sources.contains_key(file)
                    && file.split('/').next() == Some(self.crate_name.as_str()),
                "The expected diagnostic file must belong to the declared crate snapshot"
            );
        }
        Ok(())
    }

    /// Inspect only stderr from the direct invocation for the specified crate.
    pub(super) fn matches(&self, build: &ProcessOutput) -> bool {
        if build.status != ProcessStatus::Failure
            || build.exit_code != Some(1)
            || !matches!(
                build.termination.state(),
                TerminationState::Exit { code: 1 }
            )
            || build.stderr_utf8 != Some(true)
            || build.stderr_raw.is_some()
            || build.stderr.len() > crate::process::OUTPUT_LIMIT
        {
            return false;
        }
        let mut matched = false;
        for line in build.stderr.lines() {
            let Ok(diagnostic) = serde_json::from_str::<Diagnostic>(line) else {
                return false;
            };
            if diagnostic.kind != "diagnostic" {
                return false;
            }
            match diagnostic.level {
                "error" => {
                    if let Some(code) = diagnostic.code {
                        if code.code != self.code
                            || self.file.as_ref().is_some_and(|file| {
                                !diagnostic
                                    .spans
                                    .iter()
                                    .any(|span| span.is_primary && span.file_name == file.as_str())
                            })
                        {
                            return false;
                        }
                        matched = true;
                    } else if !(matched
                        && diagnostic.spans.is_empty()
                        && diagnostic.message.starts_with("aborting due to "))
                    {
                        // Accept rustc's final summary, not another uncoded error.
                        return false;
                    }
                }
                "warning" | "note" | "help" | "failure-note" => {}
                _ => return false,
            }
        }
        matched
    }
}

#[derive(Debug)]
pub(super) struct UnsupportedDaemon;

impl std::fmt::Display for UnsupportedDaemon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Daemon revision builds do not support compiler diagnostic expectations")
    }
}

impl std::error::Error for UnsupportedDaemon {}

#[cfg(test)]
mod tests {
    use super::super::{Expectation, Sequence, apply_snapshot, validate_sequence};
    use super::*;
    use std::process::Command;
    use std::time::Duration;

    const FIXTURE: &str = include_str!("../revision_fixtures/module-rename.json");

    #[test]
    fn rename_diagnostic_requires_an_ordinary_error_at_the_requested_file() -> Result<()> {
        let sequence: Sequence = serde_json::from_str(FIXTURE)?;
        validate_sequence(&sequence)?;
        let broken = &sequence.revisions[1];
        let Expectation::Diagnostic(expected) = &broken.expected else {
            panic!("The interrupted rename must declare a compiler error");
        };
        let workspace = tempfile::tempdir()?;
        apply_snapshot(workspace.path(), &BTreeMap::new(), &broken.sources)?;
        let mut rustc = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
        rustc.current_dir(workspace.path()).args([
            "--crate-name",
            "probe",
            "--error-format=json",
            "-o",
            "test-binary",
            "probe/src/main.rs",
        ]);
        let mut build = crate::process::run_command(&mut rustc, Duration::from_secs(30))?;
        assert!(expected.matches(&build), "{}", build.stderr);
        let mut other = expected.clone();
        other.file = None;
        assert!(other.matches(&build));
        other.file = Some("probe/src/renamed.rs".into());
        assert!(!other.matches(&build));
        other.file = None;
        other.code = "E0308".into();
        assert!(!other.matches(&build));

        for status in [
            ProcessStatus::Success,
            ProcessStatus::Timeout,
            ProcessStatus::StorageLimit,
        ] {
            build.status = status;
            assert!(!expected.matches(&build));
        }
        build.status = ProcessStatus::Failure;
        build.exit_code = None;
        assert!(!expected.matches(&build));
        build.exit_code = Some(1);
        build.stderr.push_str("not a diagnostic\n");
        assert!(!expected.matches(&build));
        build.stderr = "error[E0583]: file not found for module `old`".into();
        assert!(!expected.matches(&build));
        Ok(())
    }

    #[test]
    fn manifest_rejects_mixed_or_misplaced_expectations() -> Result<()> {
        let mut value: serde_json::Value = serde_json::from_str(FIXTURE)?;
        value["revisions"][1]["expected"]["stdout"] = "7\n".into();
        assert!(serde_json::from_value::<Sequence>(value).is_err());
        for (field, invalid) in [
            ("crate", "other"),
            ("code", "E58"),
            ("file", "probe/src/old.rs"),
        ] {
            let mut value: serde_json::Value = serde_json::from_str(FIXTURE)?;
            value["revisions"][1]["expected"][field] = invalid.into();
            assert!(validate_sequence(&serde_json::from_value(value)?).is_err());
        }
        Ok(())
    }
}
