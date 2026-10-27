use super::model::{BuildRequest, BuildResult, control_outcome};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    path: PathBuf,
    excerpt: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Control {
    schema: u32,
    control: String,
    phase: String,
    cause: String,
    matched: bool,
    evidence: Vec<Evidence>,
}

fn expected(control: &str, phase: &str, cause: &str) -> bool {
    match control {
        "compile-failure" => {
            cause == "compile-error" && matches!(phase, "realization" | "build" | "compilation")
        }
        "invalid-dependency" => {
            cause == "dependency-checksum"
                && matches!(
                    phase,
                    "evaluation" | "realization" | "generation" | "dependency-validation"
                )
        }
        "stale-generation" => {
            cause == "stale-input-identity"
                && matches!(
                    phase,
                    "evaluation"
                        | "realization"
                        | "generation"
                        | "build"
                        | "generated-input-validation"
                )
        }
        "timeout" => {
            cause == "build-script-timeout"
                && matches!(phase, "realization" | "build" | "build-script-execution")
        }
        _ => false,
    }
}

fn diagnostic_matches(control: &str, diagnostic: &str) -> bool {
    let lower = diagnostic.to_ascii_lowercase();
    match control {
        "compile-failure" => diagnostic.contains("compiler-lab controlled compilation failure"),
        "invalid-dependency" => lower.contains("checksum") && lower.contains("itoa"),
        "stale-generation" => {
            lower.contains("stale")
                || lower.contains("out of date")
                || lower.contains("cargo.lock is not the same in ")
                || (lower.contains("itoa")
                    && lower.contains("failed to select a version for the requirement")
                    && lower.contains("candidate versions found which didn't match"))
                || (lower.contains("lock")
                    && [
                        "mismatch",
                        "changed",
                        "needs to be updated",
                        "does not match",
                    ]
                    .iter()
                    .any(|word| lower.contains(word)))
        }
        "timeout" => diagnostic.contains("compiler-lab:timeout-control-entered"),
        _ => false,
    }
}

pub fn direct_matches(control: &str, process: &crate::process::ProcessOutput) -> bool {
    control_outcome(Some(control), super::super::Outcome::from_process(process))
        && diagnostic_matches(control, &format!("{}\n{}", process.stdout, process.stderr))
}

pub fn admit(request: &BuildRequest, result: &BuildResult) -> Result<()> {
    let name = request
        .control
        .as_deref()
        .context("No negative control was requested")?;
    ensure!(
        control_outcome(Some(name), result.outcome),
        "The native outcome does not match the requested negative control"
    );
    let value = result
        .native_report
        .get("control_evidence")
        .context("Native control phase and cause evidence is absent")?;
    let control: Control =
        serde_json::from_value(value.clone()).context("Unsupported native control evidence")?;
    ensure!(
        control.schema == 1 && control.control == name && control.matched,
        "The native report does not match the requested negative control"
    );
    ensure!(
        expected(name, &control.phase, &control.cause),
        "The native failure came from another phase or cause"
    );
    ensure!(
        !control.evidence.is_empty(),
        "The negative control has no native evidence"
    );
    let evidence_root = request.evidence.canonicalize()?;
    let mut diagnostic = String::new();
    for evidence in control.evidence {
        ensure!(
            !evidence.excerpt.is_empty(),
            "A native diagnostic excerpt is empty"
        );
        let path = if evidence.path.is_absolute() {
            evidence.path
        } else {
            request.evidence.join(evidence.path)
        };
        let path = path
            .canonicalize()
            .context("Resolve retained negative-control evidence")?;
        ensure!(
            path.starts_with(&evidence_root),
            "Native control evidence must remain in the stage evidence directory"
        );
        ensure!(
            std::fs::metadata(&path)?.is_file()
                && std::fs::metadata(&path)?.len() <= 8 * 1024 * 1024,
            "The native control evidence file is invalid or too large"
        );
        let native = std::fs::read_to_string(path)?;
        ensure!(
            native.contains(&evidence.excerpt),
            "The claimed diagnostic is absent from retained native evidence"
        );
        diagnostic.push_str(&evidence.excerpt);
        diagnostic.push('\n');
    }
    let stale_dependency = name == "stale-generation"
        && diagnostic.contains("itoa-1.0.14")
        && std::fs::read_to_string(request.source.join("Cargo.lock"))?
            .contains("version = \"1.0.15\"");
    ensure!(
        diagnostic_matches(name, &diagnostic) || stale_dependency,
        "The native diagnostic does not establish the intended failure cause"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::model::Adapter;
    use super::*;
    use crate::validation::Outcome;
    use serde_json::json;

    fn fixture(root: &std::path::Path) -> (BuildRequest, BuildResult) {
        let request = BuildRequest {
            adapter: Adapter::Crane,
            source: root.join("source"),
            state: root.join("state"),
            evidence: root.to_owned(),
            project: "corpus".into(),
            revision: "compile-failure".into(),
            profile: "release".into(),
            features: vec![],
            target: "x86_64-unknown-linux-gnu".into(),
            offline: true,
            fresh: false,
            control: Some("compile-failure".into()),
        };
        let result = BuildResult {
            outcome: Outcome::Fail,
            products: vec![],
            tests_passed: false,
            native_report: json!({"control_evidence": {"schema":1,"control":"compile-failure","phase":"build","cause":"compile-error","matched":true,
                "evidence":[{"path":"native.log","excerpt":"compiler-lab controlled compilation failure"}]}}),
            reuse: json!({}),
            detail: String::new(),
        };
        (request, result)
    }

    #[test]
    fn broad_failure_or_wrong_phase_does_not_pass() {
        let temp = tempfile::tempdir().unwrap();
        let (request, mut result) = fixture(temp.path());
        std::fs::write(
            temp.path().join("native.log"),
            "compiler-lab controlled compilation failure",
        )
        .unwrap();
        assert!(admit(&request, &result).is_ok());
        result.native_report["control_evidence"]["phase"] = json!("dependency-acquisition");
        assert!(admit(&request, &result).is_err());
        result.native_report = json!({"process":{"status":"failure"}});
        assert!(admit(&request, &result).is_err());
    }

    #[test]
    fn stale_vendor_diagnostics_need_a_native_identity_conflict() {
        let temp = tempfile::tempdir().unwrap();
        let (mut request, mut result) = fixture(temp.path());
        request.control = Some("stale-generation".into());
        request.revision = "stale-generation".into();
        for diagnostic in [
            "Cargo.lock is not the same in /nix/store/vendor",
            r#"@nix {"action":"msg","msg":"failed to select a version for the requirement `itoa = \"=1.0.15\"` (locked to 1.0.15)\ncandidate versions found which didn't match: 1.0.14"}"#,
        ] {
            std::fs::write(temp.path().join("native.log"), diagnostic).unwrap();
            result.native_report = json!({"control_evidence":{
                "schema":1,"control":"stale-generation","phase":"realization",
                "cause":"stale-input-identity","matched":true,
                "evidence":[{"path":"native.log","excerpt":diagnostic}]
            }});
            assert!(admit(&request, &result).is_ok());
        }
        for diagnostic in [
            "failed to select a version for the requirement itoa",
            "no matching package named itoa found",
            "failed to select a version for the requirement another-crate. candidate versions found which didn't match",
        ] {
            assert!(!diagnostic_matches("stale-generation", diagnostic));
        }
    }

    #[test]
    fn claimed_diagnostic_must_exist_in_native_evidence() {
        let temp = tempfile::tempdir().unwrap();
        let (request, result) = fixture(temp.path());
        std::fs::write(
            temp.path().join("native.log"),
            "missing compiler executable",
        )
        .unwrap();
        assert!(admit(&request, &result).is_err());
    }
}
