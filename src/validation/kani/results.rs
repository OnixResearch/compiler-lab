//! Parse the Kani 0.68 export schema. Text summaries are not proof evidence.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultKind {
    Proved,
    Counterexample,
    Unverified,
    Unsupported,
    Timeout,
    StorageLimit,
    ToolError,
    Unavailable,
    OutOfMemory,
    MalformedEvidence,
}

#[derive(Debug, Serialize)]
pub struct Parsed {
    pub outcome: ResultKind,
    pub checks: usize,
    pub failed_checks: Vec<Value>,
    pub detail: String,
}

// JSON objects must not contain conflicting values for one field.
struct UniqueValue(Value);

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = UniqueValue;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("JSON without duplicate object fields")
            }
            fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::Null))
            }
            fn visit_bool<E: serde::de::Error>(
                self,
                value: bool,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_i64<E: serde::de::Error>(
                self,
                value: i64,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_u64<E: serde::de::Error>(
                self,
                value: u64,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_f64<E: serde::de::Error>(
                self,
                value: f64,
            ) -> std::result::Result<Self::Value, E> {
                serde_json::Number::from_f64(value)
                    .map(|number| UniqueValue(Value::Number(number)))
                    .ok_or_else(|| E::custom("Invalid JSON number"))
            }
            fn visit_str<E: serde::de::Error>(
                self,
                value: &str,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_string<E: serde::de::Error>(
                self,
                value: String,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(UniqueValue(value)) = sequence.next_element()? {
                    values.push(value);
                }
                Ok(UniqueValue(Value::Array(values)))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut values = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if values.contains_key(&key) {
                        return Err(serde::de::Error::custom("Duplicate JSON field"));
                    }
                    let UniqueValue(value) = map.next_value()?;
                    values.insert(key, value);
                }
                Ok(UniqueValue(Value::Object(values)))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

fn one<'a>(value: &'a Value, key: &str, name: &str) -> Result<&'a Value> {
    let entries = value[key]
        .as_array()
        .with_context(|| format!("Missing array: {key}"))?;
    ensure!(entries.len() == 1, "Expected one entry in {key}");
    ensure!(
        entries[0]["harness_id"] == name,
        "The {key} harness differs"
    );
    Ok(&entries[0])
}

fn count(value: &Value, key: &str) -> Result<u64> {
    value[key]
        .as_u64()
        .with_context(|| format!("Missing count: {key}"))
}

fn status_bucket(status: &str) -> Option<&'static str> {
    Some(match status {
        "Success" => "passed",
        "Failure" => "failed",
        "Unreachable" => "unreachable",
        "Undetermined" | "Unknown" => "undetermined",
        "Error" => "solver_error",
        "Satisfied" => "satisfied",
        "Unsatisfiable" => "unsatisfiable",
        "Covered" => "covered",
        "Uncovered" => "uncovered",
        _ => return None,
    })
}

fn unwind(check: &Value) -> bool {
    matches!(check["category"].as_str(), Some("unwind" | "recursion"))
        || check["description"].as_str().is_some_and(|text| {
            text.contains("unwinding assertion loop")
                || text.contains("recursion unwinding assertion")
        })
}

pub struct BackendVersions<'a> {
    pub version: &'a str,
    pub cbmc: &'a str,
    pub goto_cc: &'a str,
    pub goto_instrument: &'a str,
}

/// All identities refer to the probes that precede the proof command.
pub fn parse(
    bytes: &[u8],
    name: &str,
    kani_version: &str,
    rustc_version: &str,
    versions: &BackendVersions<'_>,
    exit_code: Option<i32>,
    playback: bool,
) -> Result<Parsed> {
    let process_success = match exit_code {
        Some(0) => true,
        Some(1) => false,
        _ => anyhow::bail!("The verifier command did not return its normal exit code"),
    };
    let UniqueValue(root) =
        serde_json::from_slice(bytes).context("Read the Kani structured export")?;
    ensure!(
        root["metadata"]["version"] == "1.0",
        "The export schema differs"
    );
    ensure!(
        root["metadata"]["kani_version"] == kani_version,
        "The export Kani version differs"
    );
    ensure!(
        root["tools"]["kani"] == kani_version,
        "The exported tool version differs"
    );
    ensure!(
        root["tools"]["rustc"] == rustc_version,
        "The exported compiler identity differs"
    );
    for (tool, expected) in [
        ("cbmc", versions.cbmc),
        ("goto_cc", versions.goto_cc),
        ("goto_instrument", versions.goto_instrument),
    ] {
        ensure!(
            root["tools"][tool] == expected,
            "The exported backend identity differs: {tool}"
        );
    }
    ensure!(
        root["tools"]["solvers"] == serde_json::json!([{"name": "cadical", "version": null}]),
        "The solver identity differs"
    );
    ensure!(
        root["coverage"]["enabled"] == false,
        "Coverage results cannot prove this claim"
    );
    let harnesses = root["harness_metadata"]
        .as_array()
        .context("Missing harness metadata")?;
    ensure!(
        harnesses.len() == 1 && harnesses[0]["pretty_name"] == name,
        "The selected harness differs"
    );
    ensure!(
        harnesses[0]["attributes"]["kind"] == "Proof",
        "The harness is not a proof"
    );
    ensure!(
        harnesses[0]["attributes"]["should_panic"] == false,
        "Panic inversion is not allowed"
    );
    ensure!(
        harnesses[0]["is_automatically_generated"] == false,
        "The harness is not the supplied source"
    );
    let verification = &root["verification_results"];
    let summary = &verification["summary"];
    ensure!(
        count(summary, "total_harnesses")? == 1 && count(summary, "executed")? == 1,
        "The harness run is incomplete"
    );
    ensure!(
        summary["status"] == "completed",
        "The verification run did not complete"
    );
    let result = one(verification, "results", name)?;
    let errors = one(&root, "error_details", name)?;
    let backend = one(&root, "cbmc", name)?;
    ensure!(
        backend["cbmc_metadata"]["version"] == versions.version,
        "The proof backend version differs"
    );
    ensure!(
        backend["configuration"]["solver"] == "cadical",
        "The proof solver differs"
    );
    let success = match result["status"].as_str() {
        Some("Success") => true,
        Some("Failure") => false,
        _ => anyhow::bail!("The verification status is absent or unknown"),
    };
    ensure!(
        count(summary, "successful")? == u64::from(success),
        "The success count differs"
    );
    ensure!(
        count(summary, "failed")? == u64::from(!success),
        "The failure count differs"
    );
    ensure!(errors["has_errors"] == !success, "The error result differs");
    ensure!(
        success == process_success,
        "The command and structured status differ"
    );
    if success {
        let fields = errors
            .as_object()
            .context("The successful error record is not an object")?;
        ensure!(
            fields
                .keys()
                .all(|key| matches!(key.as_str(), "harness_id" | "has_errors")),
            "A successful result contains failure details"
        );
    }
    let checks = result["checks"]
        .as_array()
        .context("Missing verification checks")?;
    let properties = &one(&root, "property_details", name)?["property_details"];
    if checks.is_empty() {
        ensure!(
            !success && !process_success,
            "An empty result cannot prove a claim"
        );
        let outcome = match errors["exit_status"].as_str() {
            Some("timeout") => ResultKind::Timeout,
            Some("out_of_memory") => ResultKind::OutOfMemory,
            Some(code) if code.starts_with("exit_code_") => ResultKind::ToolError,
            _ => anyhow::bail!("No complete verification evidence exists"),
        };
        return Ok(Parsed {
            outcome,
            checks: 0,
            failed_checks: vec![],
            detail: errors.to_string(),
        });
    }
    if !success {
        ensure!(
            errors["exit_status"] == "properties_failed",
            "The backend did not complete its checks"
        );
    }
    ensure!(
        count(properties, "total_properties")? == checks.len() as u64,
        "The property count differs"
    );
    let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
    let mut ids = BTreeSet::new();
    let mut failed = vec![];
    let mut claim = vec![];
    let mut unsupported = false;
    let mut failed_unwind = false;
    let mut incomplete = false;
    let mut tool_error = false;
    for check in checks {
        let id = count(check, "id")?;
        ensure!(
            id > 0 && id <= checks.len() as u64 && ids.insert(id),
            "A check ID is invalid or repeated"
        );
        let status = check["status"].as_str().context("Missing check status")?;
        let bucket = status_bucket(status).context("Unknown check status")?;
        *counts.entry(bucket).or_default() += 1;
        let category = check["category"]
            .as_str()
            .context("Missing check category")?;
        let description = check["description"]
            .as_str()
            .context("Missing check description")?;
        ensure!(
            !category.is_empty() && !description.is_empty(),
            "A check is incomplete"
        );
        ensure!(
            check["function"].is_string() && check["location"].is_object(),
            "A check lacks source evidence"
        );
        if category == "assertion"
            && description
                .strip_prefix('"')
                .and_then(|text| text.strip_suffix('"'))
                == Some(name)
        {
            claim.push(status);
        }
        if status == "Failure" {
            failed.push(check.clone());
            failed_unwind |= unwind(check);
        }
        let terminal = matches!(status, "Success" | "Unreachable");
        unsupported |= !terminal
            && (description.contains("is not currently supported by Kani")
                || matches!(category, "unsupported_construct" | "missing_definition")
                || description.contains("undefined function"));
        incomplete |= !matches!(status, "Success" | "Unreachable" | "Failure");
        tool_error |= status == "Error";
    }
    for bucket in [
        "passed",
        "failed",
        "unreachable",
        "undetermined",
        "solver_error",
        "satisfied",
        "unsatisfiable",
        "covered",
        "uncovered",
    ] {
        ensure!(
            count(properties, bucket)? == *counts.get(bucket).unwrap_or(&0),
            "The {bucket} count differs"
        );
    }
    ensure!(
        claim.len() == 1,
        "The named claim assertion is absent or repeated"
    );
    ensure!(
        !success || failed.is_empty(),
        "A successful result contains a failed check"
    );
    let outcome = if unsupported {
        ResultKind::Unsupported
    } else if tool_error {
        ResultKind::ToolError
    } else if failed_unwind {
        // Incomplete bounds never become a proof or a counterexample control.
        ResultKind::Unverified
    } else if incomplete {
        ResultKind::Unverified
    } else if success && process_success && failed.is_empty() && claim[0] == "Success" {
        ResultKind::Proved
    } else if !success && !process_success && claim[0] == "Failure" && failed.len() == 1 && playback
    {
        ResultKind::Counterexample
    } else {
        ResultKind::Unverified
    };
    let detail = match outcome {
        ResultKind::Proved => "The named claim and all complete safety checks succeeded.",
        ResultKind::Counterexample => {
            "The named assertion failed. Kani emitted concrete playback code."
        }
        ResultKind::Unsupported => {
            "A reachable unsupported construct or missing function prevents a proof."
        }
        ResultKind::ToolError => "A solver error prevents a proof.",
        _ if failed_unwind => "The unwind bound is incomplete. This result is not a proof.",
        _ if incomplete => "One or more verification checks remain incomplete.",
        _ if claim[0] == "Failure" && !playback => {
            "The assertion failed without a complete concrete playback artifact."
        }
        _ => "The evidence does not establish the named claim or the expected control.",
    };
    Ok(Parsed {
        outcome,
        checks: checks.len(),
        failed_checks: failed,
        detail: detail.into(),
    })
}

/// The code is copied from Kani output. No input value is supplied by this adapter.
pub fn playback<'a>(stdout: &'a str, name: &str) -> Option<&'a str> {
    let prefix = format!("Concrete playback unit test for `{name}`:\n```\n");
    let (_, rest) = stdout.split_once(&prefix)?;
    let (code, _) = rest.split_once("\n```")?;
    (code.contains("#[test]")
        && code.contains(&format!("fn kani_concrete_playback_{name}_"))
        && code.contains("let concrete_vals: Vec<Vec<u8>> = vec![")
        && code.contains(&format!("/// Check for `assertion`: \"\"{name}\"\""))
        && code.lines().any(|line| {
            line.trim()
                .strip_prefix("vec![")
                .and_then(|rest| rest.strip_suffix("],"))
                .is_some_and(|bytes| {
                    !bytes.is_empty()
                        && bytes
                            .split(',')
                            .all(|byte| byte.trim().parse::<u8>().is_ok())
                })
        })
        && code.contains(&format!(
            "kani::concrete_playback_run(concrete_vals, {name});"
        ))
        && code.ends_with('}'))
    .then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BACKENDS: BackendVersions<'static> = BackendVersions {
        version: "6.11.0",
        cbmc: "6.11.0 (cbmc-6.11.0)",
        goto_cc: "6.11.0 (cbmc-6.11.0)",
        goto_instrument: "6.11.0 (cbmc-6.11.0)",
    };

    const NAME: &str = "addition_modulo_u64";
    const CLAIM: &str = "\"addition_modulo_u64\"";
    const RUSTC: &str = "rustc 1.100.0-nightly (8925ea358 2026-08-20)";

    fn check(id: u64, category: &str, description: &str, status: &str) -> Value {
        json!({
            "id": id, "category": category, "description": description, "status": status,
            "function": NAME, "location": {"file": "harnesses.rs", "line": "10", "column": "5"}
        })
    }

    fn export(checks: Vec<Value>, success: bool) -> Value {
        let mut counts = json!({
            "total_properties": checks.len(), "passed": 0, "failed": 0, "unreachable": 0,
            "undetermined": 0, "solver_error": 0, "satisfied": 0, "unsatisfiable": 0,
            "covered": 0, "uncovered": 0
        });
        for check in &checks {
            if let Some(bucket) = check["status"].as_str().and_then(status_bucket) {
                counts[bucket] = json!(counts[bucket].as_u64().unwrap() + 1);
            }
        }
        json!({
            "metadata": {"version": "1.0", "kani_version": "0.68.0"},
            "tools": {
                "kani": "0.68.0", "rustc": RUSTC, "cbmc": "6.11.0 (cbmc-6.11.0)",
                "goto_cc": "6.11.0 (cbmc-6.11.0)", "goto_instrument": "6.11.0 (cbmc-6.11.0)",
                "solvers": [{"name": "cadical", "version": null}]
            },
            "coverage": {"enabled": false},
            "harness_metadata": [{
                "pretty_name": NAME, "attributes": {"kind": "Proof", "should_panic": false},
                "is_automatically_generated": false
            }],
            "verification_results": {
                "summary": {"total_harnesses": 1, "executed": 1, "status": "completed",
                    "successful": u64::from(success), "failed": u64::from(!success)},
                "results": [{"harness_id": NAME, "status": if success { "Success" } else { "Failure" }, "checks": checks}]
            },
            "error_details": [if success {
                json!({"harness_id": NAME, "has_errors": false})
            } else {
                json!({"harness_id": NAME, "has_errors": true, "exit_status": "properties_failed"})
            }],
            "property_details": [{"harness_id": NAME, "property_details": counts}],
            "cbmc": [{"harness_id": NAME, "cbmc_metadata": {"version": "6.11.0"},
                "configuration": {"solver": "cadical", "object_bits": 16}}]
        })
    }

    fn parse_export(value: &Value, process_success: bool, playback: bool) -> Result<Parsed> {
        parse(
            &serde_json::to_vec(value)?,
            NAME,
            "0.68.0",
            RUSTC,
            &BACKENDS,
            Some(if process_success { 0 } else { 1 }),
            playback,
        )
    }

    fn proof() -> Value {
        export(
            vec![
                check(1, "assertion", CLAIM, "Success"),
                check(
                    2,
                    "overflow",
                    "arithmetic overflow on unsigned +",
                    "Success",
                ),
                check(3, "unwind", "unwinding assertion loop 0", "Success"),
            ],
            true,
        )
    }

    #[test]
    fn complete_safety_and_unwind_checks_prove_the_named_claim() {
        assert_eq!(
            parse_export(&proof(), true, false).unwrap().outcome,
            ResultKind::Proved
        );
    }

    #[test]
    fn successful_checks_cannot_override_a_resource_failure() {
        let mut value = proof();
        value["error_details"][0]["exit_status"] = json!("out_of_memory");
        assert!(parse_export(&value, true, false).is_err());
    }

    #[test]
    fn a_success_summary_cannot_replace_property_evidence() {
        for checks in [vec![], vec![check(1, "overflow", "overflow", "Success")]] {
            assert!(parse_export(&export(checks, true), true, false).is_err());
        }
        let mut value = proof();
        value["verification_results"]["results"][0]
            .as_object_mut()
            .unwrap()
            .remove("checks");
        assert!(parse_export(&value, true, false).is_err());
    }

    #[test]
    fn every_incomplete_status_stays_unverified() {
        for status in [
            "Undetermined",
            "Unknown",
            "Satisfied",
            "Unsatisfiable",
            "Covered",
            "Uncovered",
        ] {
            let value = export(vec![check(1, "assertion", CLAIM, status)], false);
            assert_eq!(
                parse_export(&value, false, false).unwrap().outcome,
                ResultKind::Unverified
            );
        }
        let value = export(vec![check(1, "assertion", CLAIM, "Error")], false);
        assert_eq!(
            parse_export(&value, false, false).unwrap().outcome,
            ResultKind::ToolError
        );
        let value = export(vec![check(1, "assertion", CLAIM, "NEW_STATUS")], false);
        assert!(parse_export(&value, false, false).is_err());
    }

    #[test]
    fn an_unreachable_claim_does_not_prove_the_claim() {
        let value = export(vec![check(1, "assertion", CLAIM, "Unreachable")], true);
        assert_eq!(
            parse_export(&value, true, false).unwrap().outcome,
            ResultKind::Unverified
        );
    }

    #[test]
    fn failed_safety_checks_cannot_be_counterexample_controls() {
        let value = export(
            vec![
                check(1, "assertion", CLAIM, "Failure"),
                check(2, "overflow", "arithmetic overflow", "Failure"),
            ],
            false,
        );
        assert_eq!(
            parse_export(&value, false, true).unwrap().outcome,
            ResultKind::Unverified
        );
    }

    #[test]
    fn a_counterexample_needs_the_named_assertion_and_real_playback() {
        let value = export(vec![check(1, "assertion", CLAIM, "Failure")], false);
        assert_eq!(
            parse_export(&value, false, false).unwrap().outcome,
            ResultKind::Unverified
        );
        assert_eq!(
            parse_export(&value, false, true).unwrap().outcome,
            ResultKind::Counterexample
        );
        let value = export(vec![check(1, "assertion", "other claim", "Failure")], false);
        assert!(parse_export(&value, false, true).is_err());
    }

    #[test]
    fn failed_unwinds_never_become_proofs_or_counterexamples() {
        let value = export(
            vec![
                check(1, "assertion", CLAIM, "Undetermined"),
                check(2, "unwind", "unwinding assertion loop 0", "Failure"),
            ],
            false,
        );
        let parsed = parse_export(&value, false, true).unwrap();
        assert_eq!(parsed.outcome, ResultKind::Unverified);
        assert_eq!(parsed.failed_checks.len(), 1);
    }

    #[test]
    fn reachable_unsupported_constructs_remain_explicit() {
        let value = export(
            vec![
                check(1, "assertion", CLAIM, "Undetermined"),
                check(
                    2,
                    "unsupported_construct",
                    "A construct is not currently supported by Kani",
                    "Failure",
                ),
            ],
            false,
        );
        assert_eq!(
            parse_export(&value, false, true).unwrap().outcome,
            ResultKind::Unsupported
        );
    }

    #[test]
    fn measured_counts_and_unique_harness_attribution_must_match() {
        let mut value = proof();
        value["property_details"][0]["property_details"]["passed"] = json!(2);
        assert!(parse_export(&value, true, false).is_err());
        let mut value = proof();
        value["verification_results"]["results"][0]["harness_id"] = json!("another_harness");
        assert!(parse_export(&value, true, false).is_err());
        let mut value = proof();
        let duplicate = value["verification_results"]["results"][0].clone();
        value["verification_results"]["results"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
        assert!(parse_export(&value, true, false).is_err());
        let mut value = proof();
        value["verification_results"]["summary"]["executed"] = json!(0);
        assert!(parse_export(&value, true, false).is_err());
        let mut value = proof();
        value["verification_results"]["results"][0]["checks"][1]["id"] = json!(1);
        assert!(parse_export(&value, true, false).is_err());
    }

    #[test]
    fn verifier_identity_and_process_status_must_match() {
        for (pointer, replacement) in [
            ("/metadata/kani_version", json!("0.67.0")),
            ("/tools/rustc", json!("another rustc")),
            ("/tools/cbmc", json!("6.10.0")),
            ("/tools/goto_cc", Value::Null),
            ("/cbmc/0/configuration/solver", json!("unknown")),
            ("/harness_metadata/0/attributes/should_panic", json!(true)),
            ("/coverage/enabled", json!(true)),
            (
                "/verification_results/summary/status",
                json!("completed_with_fail_fast"),
            ),
        ] {
            let mut value = proof();
            *value.pointer_mut(pointer).unwrap() = replacement;
            assert!(parse_export(&value, true, false).is_err(), "{pointer}");
        }
        assert!(parse_export(&proof(), false, false).is_err());
        for exit in [None, Some(2), Some(137)] {
            assert!(
                parse(
                    &serde_json::to_vec(&proof()).unwrap(),
                    NAME,
                    "0.68.0",
                    RUSTC,
                    &BACKENDS,
                    exit,
                    false
                )
                .is_err()
            );
        }
    }

    #[test]
    fn backend_timeout_and_out_of_memory_do_not_become_proofs() {
        for (status, expected) in [
            ("timeout", ResultKind::Timeout),
            ("out_of_memory", ResultKind::OutOfMemory),
            ("exit_code_137", ResultKind::ToolError),
        ] {
            let mut value = export(vec![], false);
            value["error_details"][0]["exit_status"] = json!(status);
            value["property_details"][0]["property_details"]["total_properties"] = Value::Null;
            assert_eq!(
                parse_export(&value, false, false).unwrap().outcome,
                expected
            );
        }
    }

    #[test]
    fn malformed_or_truncated_json_cannot_prove_a_claim() {
        let bytes = serde_json::to_vec(&proof()).unwrap();
        assert!(
            parse(
                &bytes[..bytes.len() - 1],
                NAME,
                "0.68.0",
                RUSTC,
                &BACKENDS,
                Some(0),
                false
            )
            .is_err()
        );
        assert!(
            parse(
                b"VERIFICATION SUCCESSFUL",
                NAME,
                "0.68.0",
                RUSTC,
                &BACKENDS,
                Some(0),
                false
            )
            .is_err()
        );
        assert!(
            parse(
                b"{\"status\":\"Failure\",\"status\":\"Success\"}",
                NAME,
                "0.68.0",
                RUSTC,
                &BACKENDS,
                Some(0),
                false
            )
            .is_err()
        );
    }

    #[test]
    fn playback_rejects_wrong_harnesses_and_incomplete_witnesses() {
        let name = "rotation_counterexample_control";
        let output = r#"Concrete playback unit test for `rotation_counterexample_control`:
```
/// Test generated for harness `rotation_counterexample_control`
///
/// Check for `assertion`: ""rotation_counterexample_control""

#[test]
fn kani_concrete_playback_rotation_counterexample_control_10255837943514740964() {
    let concrete_vals: Vec<Vec<u8>> = vec![
        // 9223372036854775808ul
        vec![0, 0, 0, 0, 0, 0, 0, 128],
    ];
    kani::concrete_playback_run(concrete_vals, rotation_counterexample_control);
}
```
"#;
        assert_eq!(playback(output, "other"), None);
        assert_eq!(playback(output.rsplit_once("\n```").unwrap().0, name), None);
        for damaged in [
            output.replace("vec![0, 0, 0, 0, 0, 0, 0, 128],", "vec![999],"),
            output.replace(
                "kani::concrete_playback_run(concrete_vals, rotation_counterexample_control);",
                "kani::concrete_playback_run(concrete_vals, other);",
            ),
        ] {
            assert_eq!(playback(&damaged, name), None);
        }
    }
}
