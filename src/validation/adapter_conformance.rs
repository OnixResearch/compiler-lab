//! Conformance checks for native-tool result adapters.
//!
//! A tool call that returns zero does not prove the requested operation ran.
//! This check reads versioned adapter records and classifies each one from its
//! transport, process, operation, evidence, and binding state.
//! The classification is a finite mapping. It never infers acceptance from a
//! producer PASS string, a transport success, or a text-only reconstruction.

use super::sentence;
use super::{CommonOptions, Outcome, Session, hash_file};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

const SCHEMA: u64 = 1;

#[derive(Debug, clap::Args)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Adapter record manifest
    #[arg(long, default_value = "validation/adapter_conformance/manifest.json")]
    pub manifest: PathBuf,
    /// Verify a retained bundle without reclassifying changed records
    #[arg(long)]
    pub verify: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct CaseReport {
    id: String,
    kind: String,
    interpretation: String,
    expected: String,
    matched: bool,
    reasons: Vec<String>,
    stages: Value,
    raw: Value,
}

/// Classify one adapter record against the frozen request.
///
/// The order matters. The classification names a transport failure before
/// any domain claim, and names a missing operation completion before reading
/// a claim.
fn classify(record: &Value, request: &Value) -> (String, Vec<String>) {
    let mut reasons = Vec::new();
    let transport = record["transport"]["status"].as_str().unwrap_or("missing");
    if transport == "timeout" {
        return ("timeout".to_owned(), reasons);
    }
    if transport == "cancelled" {
        return ("cancelled".to_owned(), reasons);
    }
    if transport == "unsupported" {
        return ("unsupported-platform".to_owned(), reasons);
    }
    if record["process"]["status"].as_str() == Some("timeout") {
        return ("timeout".to_owned(), reasons);
    }
    if transport != "ok" {
        return ("tool-missing".to_owned(), reasons);
    }
    if record["cleanup"]["status"].as_str() == Some("failed") {
        return ("cleanup-failed".to_owned(), reasons);
    }
    if record["process"]["status"].as_str() == Some("signal") {
        reasons.push("The process ended on a signal".to_owned());
    }
    if record["mode"].as_str() == Some("text") {
        reasons.push("The record is a text reconstruction without bindings".to_owned());
        return ("advisory".to_owned(), reasons);
    }
    for field in ["subject", "artifact", "tool", "claim"] {
        if record[field].is_null() {
            reasons.push(format!("The record omits the {field} binding"));
        }
    }
    if !reasons.is_empty() {
        return ("incomplete".to_owned(), reasons);
    }
    for (field, expected) in [
        (
            "artifact",
            request["artifact_blake3"].as_str().unwrap_or_default(),
        ),
        ("subject", request["subject"].as_str().unwrap_or_default()),
    ] {
        if !expected.is_empty() && record[field].as_str() != Some(expected) {
            reasons.push(format!("The {field} binding differs from the request"));
        }
    }
    if let Some(trace) = request["trace_blake3"].as_str()
        && record["trace"].as_str() != Some(trace)
    {
        reasons.push("The trace binding differs from the request".to_owned());
    }
    if let Some(tool) = request["tool_version"].as_str()
        && record["tool"].as_str() != Some(tool)
    {
        reasons.push("The tool identity differs from the request".to_owned());
    }
    for (field, request_field) in [
        ("query", "query_id"),
        ("event", "event_id"),
        ("profile", "profile"),
    ] {
        if let Some(expected) = request[request_field].as_str()
            && record[field].as_str() != Some(expected)
        {
            reasons.push(format!("The {field} binding differs from the request"));
        }
    }
    if !reasons.is_empty() {
        return ("binding-mismatch".to_owned(), reasons);
    }
    if request["isolation"].as_str() == Some("required")
        && record["isolation"]["covered"].as_bool() != Some(true)
    {
        reasons.push("The requested isolation boundary is absent".to_owned());
        return ("isolation-missing".to_owned(), reasons);
    }
    if request["instrumentation"].as_str() == Some("required") {
        // A successful build and link-time flags do not instrument sources.
        let status = record["instrumentation"]["status"]
            .as_str()
            .unwrap_or("missing");
        if status != "complete" {
            reasons.push(format!("The required instrumentation is {status}"));
            return (
                match status {
                    "partial" | "weakened" => "instrumentation-partial",
                    "unavailable" => "instrumentation-unavailable",
                    _ => "instrumentation-missing",
                }
                .to_owned(),
                reasons,
            );
        }
    }
    if record["operation"]["completed"].as_bool() != Some(true) {
        reasons.push("The requested operation did not complete".to_owned());
        return ("operation-incomplete".to_owned(), reasons);
    }
    if record["stage"].as_str() == Some("replay")
        && record["process"]["exit_code"].as_i64() != Some(0)
    {
        reasons.push("The replay exited nonzero after a successful recording".to_owned());
        return ("recording-retained".to_owned(), reasons);
    }
    if record["claim"]["advisory"].as_bool() == Some(true) {
        reasons.push("The claim is advisory".to_owned());
        return ("advisory".to_owned(), reasons);
    }
    if record["domain"]["defect"].as_bool() == Some(true) {
        reasons.push("The domain check reported a defect".to_owned());
        return ("domain-failed".to_owned(), reasons);
    }
    ("accepted".to_owned(), reasons)
}

/// Read the per-case verdict from one adapter record file.
fn case_report(manifest: &Value, case: &Value, root: &std::path::Path) -> Result<CaseReport> {
    let id = case["id"].as_str().unwrap_or_default().to_owned();
    let raw_path = root.join(case["raw"].as_str().unwrap_or_default());
    let raw: Value =
        serde_json::from_slice(&fs::read(&raw_path).with_context(|| {
            format!("Cannot read the adapter record at {}", raw_path.display())
        })?)
        .with_context(|| format!("Cannot parse the adapter record at {}", raw_path.display()))?;
    let request = case.get("request").cloned().unwrap_or(Value::Null);
    let (interpretation, reasons) = classify(&raw, &request);
    let expected = case["expectation"].as_str().unwrap_or_default().to_owned();
    let matched = interpretation == expected;
    Ok(CaseReport {
        id,
        kind: case["kind"].as_str().unwrap_or_default().to_owned(),
        interpretation,
        expected,
        matched,
        reasons,
        stages: json!({
            "transport": raw["transport"]["status"],
            "process": raw["process"]["status"],
            "cleanup": raw["cleanup"]["status"],
            "operation": raw["operation"]["completed"],
            "mode": raw["mode"],
        }),
        raw: json!({"path": case["raw"], "sha256": hash_file(&raw_path)?}),
    })
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let manifest_path = options.manifest.clone();
    let manifest: Value = serde_json::from_slice(&fs::read(&manifest_path).with_context(|| {
        format!(
            "Cannot read the adapter manifest at {}",
            manifest_path.display()
        )
    })?)
    .with_context(|| {
        format!(
            "Cannot parse the adapter manifest at {}",
            manifest_path.display()
        )
    })?;
    ensure!(
        manifest["schema"].as_u64() == Some(SCHEMA),
        "The adapter manifest names schema {}, and this check needs {SCHEMA}",
        manifest["schema"]
    );
    let root = manifest_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    let request = json!({
        "schema": SCHEMA, "manifest": manifest_path, "manifest_sha256": hash_file(&manifest_path)?,
        "verify": options.verify,
    });
    session.write("request.json", &request)?;

    let mut reports = Vec::new();
    for case in manifest["cases"]
        .as_array()
        .map(|cases| cases.as_slice())
        .unwrap_or(&[])
    {
        reports.push(case_report(&manifest, case, &root)?);
    }
    let matched = !reports.is_empty() && reports.iter().all(|report| report.matched);

    // A verify run re-derives the classifications from the retained records
    // and refuses a bundle whose raw bytes changed.
    let mut verification = Value::Null;
    if let Some(retained) = &options.verify {
        let saved: Value =
            serde_json::from_slice(&fs::read(retained.join("report.json")).with_context(|| {
                format!("Cannot read the retained report at {}", retained.display())
            })?)
            .with_context(|| {
                format!("Cannot parse the retained report at {}", retained.display())
            })?;
        let saved_request: Value =
            serde_json::from_slice(&fs::read(retained.join("request.json")).with_context(
                || format!("Cannot read the retained request at {}", retained.display()),
            )?)
            .with_context(|| {
                format!(
                    "Cannot parse the retained request at {}",
                    retained.display()
                )
            })?;
        let mut reasons = Vec::new();
        if saved_request["manifest"] != request["manifest"] {
            reasons.push("The retained manifest path differs".to_owned());
        }
        let saved_cases = saved["cases"]
            .as_array()
            .map(|cases| cases.as_slice())
            .unwrap_or(&[]);
        let mut derived = Vec::new();
        for saved_case in saved_cases {
            let id = saved_case["id"].as_str().unwrap_or_default();
            let Some(case) = manifest["cases"]
                .as_array()
                .and_then(|cases| cases.iter().find(|case| case["id"].as_str() == Some(id)))
            else {
                reasons.push(format!("The manifest omits the retained case {id}"));
                continue;
            };
            let current = case_report(&manifest, case, &root)?;
            let raw_unchanged = saved_case["raw"]["sha256"] == current.raw["sha256"];
            if !raw_unchanged {
                reasons.push(format!("The raw record for {id} changed"));
            }
            derived.push(json!({
                "id": id, "interpretation": current.interpretation,
                "matched": current.matched, "raw_unchanged": raw_unchanged,
            }));
        }
        verification = json!({
            "retained": retained, "reproduced": reasons.is_empty() && matched,
            "cases": derived, "reasons": reasons,
        });
    }

    let failed = !matched || verification["reproduced"].as_bool() == Some(false);
    let detail = if !matched {
        let first = reports
            .iter()
            .find(|report| !report.matched)
            .map(|report| {
                format!(
                    "The {} case classified {} and the manifest expects {}{}",
                    report.id,
                    report.interpretation,
                    report.expected,
                    report
                        .reasons
                        .first()
                        .map(|reason| format!(": {reason}"))
                        .unwrap_or_default()
                )
            })
            .unwrap_or_else(|| "An adapter case mismatched".to_owned());
        sentence(first)
    } else if verification["reproduced"].as_bool() == Some(false) {
        sentence("The verification found a changed retained record".to_owned())
    } else if verification.is_null() {
        sentence("Every adapter case classified as the manifest expects".to_owned())
    } else {
        sentence("The retained adapter bundle reproduced".to_owned())
    };
    session.finish(
        &json!({
            "schema": SCHEMA, "request": request, "cases": reports,
            "verification": verification, "outcome": if failed { Outcome::Fail } else { Outcome::Pass },
            "detail": detail, "passed": !failed,
        }),
        !failed,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_complete_record_is_accepted() {
        let request = json!({"artifact_blake3": "a", "subject": "s", "tool_version": "t"});
        let record = json!({
            "mode": "structured", "transport": {"status": "ok"},
            "process": {"status": "exit", "exit_code": 0}, "cleanup": {"status": "ok"},
            "subject": "s", "artifact": "a", "tool": "t", "trace": null,
            "operation": {"completed": true}, "claim": {"advisory": false},
            "domain": {"defect": false},
        });
        assert_eq!(classify(&record, &request).0, "accepted");
    }

    #[test]
    fn a_transport_success_with_a_defect_is_a_domain_failure() {
        let record = json!({
            "mode": "structured", "transport": {"status": "ok"},
            "process": {"status": "exit", "exit_code": 0}, "cleanup": {"status": "ok"},
            "subject": "s", "artifact": "a", "tool": "t", "trace": null,
            "operation": {"completed": true}, "claim": {"advisory": false},
            "domain": {"defect": true},
        });
        assert_eq!(classify(&record, &Value::Null).0, "domain-failed");
    }

    #[test]
    fn a_dead_session_is_not_an_operation_success() {
        let record = json!({
            "mode": "structured", "transport": {"status": "ok"},
            "process": {"status": "exit", "exit_code": 0}, "cleanup": {"status": "ok"},
            "subject": "s", "artifact": "a", "tool": "t", "trace": null,
            "operation": {"completed": false}, "claim": {"advisory": false},
            "domain": {"defect": false},
        });
        assert_eq!(classify(&record, &Value::Null).0, "operation-incomplete");
    }

    #[test]
    fn a_failed_replay_keeps_the_recording() {
        let record = json!({
            "mode": "structured", "stage": "replay", "transport": {"status": "ok"},
            "process": {"status": "exit", "exit_code": 5}, "cleanup": {"status": "ok"},
            "subject": "s", "artifact": "a", "tool": "t", "trace": null,
            "operation": {"completed": true}, "claim": {"advisory": false},
            "domain": {"defect": false},
        });
        assert_eq!(classify(&record, &Value::Null).0, "recording-retained");
    }

    #[test]
    fn a_text_record_is_advisory() {
        let record = json!({"mode": "text", "transport": {"status": "ok"}});
        assert_eq!(classify(&record, &Value::Null).0, "advisory");
    }

    #[test]
    fn a_changed_artifact_is_a_binding_mismatch() {
        let request = json!({"artifact_blake3": "a", "subject": "s", "tool_version": "t"});
        let record = json!({
            "mode": "structured", "transport": {"status": "ok"},
            "process": {"status": "exit", "exit_code": 0}, "cleanup": {"status": "ok"},
            "subject": "s", "artifact": "b", "tool": "t", "trace": null,
            "operation": {"completed": true}, "claim": {"advisory": false},
            "domain": {"defect": false},
        });
        assert_eq!(classify(&record, &request).0, "binding-mismatch");
    }

    #[test]
    fn a_missing_isolation_boundary_is_nonaccepting() {
        let request = json!({"isolation": "required"});
        let record = json!({
            "mode": "structured", "transport": {"status": "ok"},
            "process": {"status": "exit", "exit_code": 0}, "cleanup": {"status": "ok"},
            "subject": "s", "artifact": "a", "tool": "t", "trace": null,
            "operation": {"completed": true}, "claim": {"advisory": false},
            "domain": {"defect": false}, "isolation": {"covered": false},
        });
        assert_eq!(classify(&record, &request).0, "isolation-missing");
    }

    #[test]
    fn a_changed_query_is_a_binding_mismatch() {
        let request = json!({
            "artifact_blake3": "a", "subject": "s", "tool_version": "t",
            "query_id": "q1", "event_id": "e1",
        });
        let record = json!({
            "mode": "structured", "transport": {"status": "ok"},
            "process": {"status": "exit", "exit_code": 0}, "cleanup": {"status": "ok"},
            "subject": "s", "artifact": "a", "tool": "t", "trace": null,
            "query": "q2", "event": "e1",
            "operation": {"completed": true}, "claim": {"advisory": false},
            "domain": {"defect": false},
        });
        assert_eq!(classify(&record, &request).0, "binding-mismatch");
    }

    #[test]
    fn a_build_without_instrumentation_is_nonaccepting() {
        let request = json!({"instrumentation": "required"});
        let record = json!({
            "mode": "structured", "transport": {"status": "ok"},
            "process": {"status": "exit", "exit_code": 0}, "cleanup": {"status": "ok"},
            "subject": "s", "artifact": "a", "tool": "t", "trace": null,
            "operation": {"completed": true}, "claim": {"advisory": false},
            "domain": {"defect": false}, "build": {"status": "ok"},
        });
        assert_eq!(classify(&record, &request).0, "instrumentation-missing");
    }

    #[test]
    fn partial_and_weakened_instrumentation_stay_distinct() {
        let request = json!({"instrumentation": "required"});
        let base = json!({
            "mode": "structured", "transport": {"status": "ok"},
            "process": {"status": "exit", "exit_code": 0}, "cleanup": {"status": "ok"},
            "subject": "s", "artifact": "a", "tool": "t", "trace": null,
            "operation": {"completed": true}, "claim": {"advisory": false},
            "domain": {"defect": false},
        });
        for (status, expected) in [
            ("partial", "instrumentation-partial"),
            ("weakened", "instrumentation-partial"),
            ("unavailable", "instrumentation-unavailable"),
            ("complete", "accepted"),
        ] {
            let mut record = base.clone();
            record["instrumentation"] = json!({"status": status});
            assert_eq!(classify(&record, &request).0, expected, "{status}");
        }
    }

    #[test]
    fn a_transport_failure_is_named_first() {
        let record = json!({"transport": {"status": "timeout"}});
        assert_eq!(classify(&record, &Value::Null).0, "timeout");
        let record = json!({"transport": {"status": "cancelled"}});
        assert_eq!(classify(&record, &Value::Null).0, "cancelled");
        let record = json!({"transport": {"status": "unsupported"}});
        assert_eq!(classify(&record, &Value::Null).0, "unsupported-platform");
        let record = json!({"transport": {"status": "error"}, "process": {"status": "exit"}});
        assert_eq!(classify(&record, &Value::Null).0, "tool-missing");
        let record = json!({
            "mode": "structured", "transport": {"status": "ok"},
            "process": {"status": "exit", "exit_code": 0},
            "cleanup": {"status": "failed"},
        });
        assert_eq!(classify(&record, &Value::Null).0, "cleanup-failed");
    }

    #[test]
    fn missing_bindings_are_incomplete() {
        let record = json!({
            "mode": "structured", "transport": {"status": "ok"},
            "process": {"status": "exit", "exit_code": 0}, "cleanup": {"status": "ok"},
            "subject": "s", "artifact": null, "tool": "t", "trace": null,
            "operation": {"completed": true}, "claim": {"advisory": false},
            "domain": {"defect": false},
        });
        assert_eq!(classify(&record, &Value::Null).0, "incomplete");
    }
}
