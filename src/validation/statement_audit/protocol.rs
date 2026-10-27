use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NativeReport {
    pub schema: u32,
    pub id: String,
    pub input_blake3: String,
    pub reference_source: String,
    pub candidate_source: String,
    pub configuration: Value,
    pub search: Value,
    pub directions: Vec<Direction>,
    pub refusals: Vec<Refusal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Refusal {
    pub direction: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Direction {
    pub direction: String,
    pub fixture: String,
    pub proof: String,
    pub elaborated: Elaborated,
    pub modules: Vec<Module>,
    pub verdict: Verdict,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Elaborated {
    pub antecedent_name: String,
    pub goal_name: String,
    pub antecedent_type: String,
    pub goal_type: String,
    pub proof_term: String,
    pub axioms: Vec<String>,
    pub local_declarations: Vec<String>,
    pub roles_match: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Module {
    pub name: String,
    pub path: String,
    pub artifacts: Vec<ModuleArtifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ModuleArtifact {
    pub kind: String,
    pub path: String,
}

// This exact schema belongs to the pinned upstream FixtureResult.toJson.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Verdict {
    pub file: String,
    pub verdict: String,
    pub flags: usize,
    #[serde(rename = "flagDetails")]
    pub flag_details: Vec<String>,
    pub reasons: Vec<String>,
    pub ante: String,
    pub goal: String,
    pub assumed: Vec<String>,
}

pub(super) fn configuration() -> Value {
    serde_json::json!({
        "profile": "isolated-shadow-v1", "strict": true,
        "depth": 1, "lemma_cap": 24, "state_cap": 24,
        "discovery_budget": 64, "arm_budget": 80,
        "deep_level_budget": 1000000, "heartbeats": 100000,
        "pair_timeout_seconds": 20, "max_environments": 1,
        "disabled_audits": [], "imports": ["Mathlib.Data.Nat.Basic", "Mathlib.Data.Int.Basic"],
        "allowed_axioms": ["propext", "Classical.choice", "Quot.sound"],
        "assumed_placeholder": "antecedent only"
    })
}

pub(super) fn parse(output: &str, id: &str, input: &str) -> Result<NativeReport> {
    let report: NativeReport = serde_json::from_str(output)?;
    ensure!(report.schema == 1, "Unsupported statement-audit schema");
    ensure!(
        report.id == id && report.input_blake3 == input,
        "Stale input identity"
    );
    ensure!(
        report.configuration == configuration(),
        "The audit profile differs"
    );
    validate_search(&report.search, id)?;
    ensure!(
        !report.reference_source.is_empty() && !report.candidate_source.is_empty(),
        "Missing exact statement sources"
    );
    let mut seen = BTreeSet::new();
    ensure!(
        report.directions.len() + report.refusals.len() <= 2,
        "Extra direction records"
    );
    for refusal in &report.refusals {
        ensure!(
            matches!(refusal.direction.as_str(), "ref_to_cand" | "cand_to_ref"),
            "Unknown refusal direction"
        );
        ensure!(
            seen.insert(&refusal.direction) && !refusal.reason.is_empty(),
            "Duplicate or empty refusal"
        );
    }
    for direction in &report.directions {
        ensure!(
            matches!(direction.direction.as_str(), "ref_to_cand" | "cand_to_ref"),
            "Unknown direction"
        );
        ensure!(seen.insert(&direction.direction), "Duplicate direction");
        ensure!(
            !direction.proof.is_empty() && !direction.fixture.is_empty(),
            "Missing proof evidence"
        );
        let role = &direction.elaborated;
        ensure!(
            role.roles_match && role.antecedent_name == "antecedent" && role.goal_name == "goal",
            "The elaborated roles differ"
        );
        ensure!(
            role.local_declarations == ["antecedent", "goal"],
            "Extra local declarations"
        );
        ensure!(
            !role.antecedent_type.is_empty()
                && !role.goal_type.is_empty()
                && !role.proof_term.is_empty(),
            "Missing elaborated identity"
        );
        ensure!(
            role.axioms.iter().all(|axiom| matches!(
                axiom.as_str(),
                "propext" | "Classical.choice" | "Quot.sound" | "sorryAx"
            )),
            "Unexpected transitive axiom"
        );
        let verdict = &direction.verdict;
        ensure!(
            matches!(
                verdict.verdict.as_str(),
                "PASS" | "FAIL" | "SKIP_SORRY" | "ERROR"
            ),
            "Unknown upstream verdict"
        );
        ensure!(
            verdict.flags == verdict.flag_details.len(),
            "Malformed flag count"
        );
        ensure!(
            verdict.ante == "antecedent" && verdict.goal == "goal" && verdict.assumed.is_empty(),
            "Unexpected assumed theorem"
        );
        ensure!(!direction.modules.is_empty(), "Missing import closure");
        let mut modules = BTreeSet::new();
        for module in &direction.modules {
            ensure!(
                !module.name.is_empty() && !module.path.is_empty() && modules.insert(&module.name),
                "Malformed import closure"
            );
            ensure!(
                !module.artifacts.is_empty(),
                "Missing loaded module artifacts"
            );
            let mut artifacts = BTreeSet::new();
            for artifact in &module.artifacts {
                ensure!(
                    matches!(
                        artifact.kind.as_str(),
                        "olean" | "olean.server" | "olean.private" | "ir" | "ir.sig"
                    ),
                    "Unsupported loaded artifact"
                );
                ensure!(
                    !artifact.path.is_empty() && artifacts.insert(&artifact.kind),
                    "Duplicate or empty loaded artifact"
                );
            }
            ensure!(
                module
                    .artifacts
                    .iter()
                    .any(|artifact| artifact.kind == "olean" && artifact.path == module.path),
                "Missing primary module artifact"
            );
        }
    }
    Ok(report)
}

pub(super) fn equivalent(report: &NativeReport) -> bool {
    (report.search.is_null()
        || matches!(
            report.search["verdict"].as_str(),
            Some("ExactMatch" | "DefEq" | "EquivalentRestricted")
        ))
        && report.refusals.is_empty()
        && report.directions.len() == 2
        && report.directions.iter().all(|direction| {
            direction.verdict.verdict == "PASS"
                && direction.verdict.reasons.is_empty()
                && direction
                    .verdict
                    .flag_details
                    .iter()
                    .all(|flag| !flag.starts_with("axiom ") && !flag.starts_with("severe: "))
        })
}

fn exact_fields(value: &Value, required: &[&str], optional: &[&str]) -> Result<()> {
    let Some(object) = value.as_object() else {
        anyhow::bail!("A structured record is not an object");
    };
    ensure!(
        required.iter().all(|name| object.contains_key(*name)),
        "A structured record lacks required fields"
    );
    ensure!(
        object
            .keys()
            .all(|name| required.contains(&name.as_str()) || optional.contains(&name.as_str())),
        "A structured record has unsupported fields"
    );
    Ok(())
}

fn strings(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|values| values.iter().all(Value::is_string))
}

fn validate_search(search: &Value, id: &str) -> Result<()> {
    if search.is_null() {
        return Ok(());
    }
    exact_fields(
        search,
        &["id", "verdict"],
        &[
            "elapsedMs",
            "reference",
            "candidate",
            "comparison",
            "directions",
            "context",
            "errors",
            "error",
        ],
    )?;
    ensure!(search["id"] == id, "The search input identity differs");
    let verdict = search["verdict"].as_str().unwrap_or("");
    ensure!(
        matches!(
            verdict,
            "ExactMatch"
                | "DefEq"
                | "EquivalentRestricted"
                | "LikelyTooWeak"
                | "LikelyTooStrong"
                | "Inconclusive"
                | "Timeout"
                | "ReferenceCompileError"
                | "CandidateCompileError"
                | "BothCompileError"
                | "ContextMergeError"
                | "ReferenceNoStatement"
                | "CandidateNoStatement"
                | "NotAProposition"
                | "MalformedInput"
                | "InternalError"
        ),
        "Unsupported search verdict"
    );
    if matches!(verdict, "ExactMatch" | "DefEq" | "EquivalentRestricted") {
        ensure!(
            search.get("elapsedMs").is_some() && search.get("comparison").is_some(),
            "Missing accepted search evidence"
        );
        for name in ["reference", "candidate"] {
            ensure!(
                search[name]["ok"] == true
                    && search[name]["statement"]["name"].is_string()
                    && search[name]["statement"]["type"].is_string(),
                "Missing accepted search statement"
            );
        }
        if verdict == "ExactMatch" {
            ensure!(
                search["comparison"]["alphaEq"] == true,
                "The exact-match identity differs"
            );
        }
        if verdict == "DefEq" {
            ensure!(
                search["comparison"]["defEq"] == true,
                "The definitional identity differs"
            );
        }
    }
    if let Some(elapsed) = search.get("elapsedMs") {
        ensure!(elapsed.is_u64(), "Malformed search duration");
    }
    for name in ["reference", "candidate"] {
        if let Some(side) = search.get(name) {
            exact_fields(side, &["ok", "errors", "supersetEnv"], &["statement"])?;
            ensure!(
                side["ok"].is_boolean() && strings(&side["errors"]) && side["supersetEnv"] == false,
                "Malformed or superset search environment"
            );
            if let Some(statement) = side.get("statement") {
                exact_fields(statement, &["name", "type"], &[])?;
                ensure!(
                    statement["name"].is_string() && statement["type"].is_string(),
                    "Malformed elaborated search statement"
                );
            }
        }
    }
    if let Some(comparison) = search.get("comparison") {
        exact_fields(
            comparison,
            &["alphaEq", "defEq", "refUnfolded", "candUnfolded"],
            &[],
        )?;
        ensure!(
            comparison["alphaEq"].is_boolean()
                && (comparison["defEq"].is_boolean() || comparison["defEq"].is_null()),
            "Malformed comparison verdict"
        );
        ensure!(
            comparison["refUnfolded"].is_string() && comparison["candUnfolded"].is_string(),
            "Malformed comparison identity"
        );
    }
    if let Some(directions) = search.get("directions") {
        exact_fields(directions, &["ref_to_cand", "cand_to_ref"], &[])?;
        for name in ["ref_to_cand", "cand_to_ref"] {
            let direction = &directions[name];
            exact_fields(
                direction,
                &[
                    "closed",
                    "script",
                    "anteUsed",
                    "elapsedMs",
                    "goalDefeqTrue",
                    "proof",
                    "usedConstants",
                    "rejectedScripts",
                    "failedScripts",
                    "discovered",
                    "rejectedProofs",
                    "bridgeDepth",
                ],
                &[],
            )?;
            for boolean in ["closed", "anteUsed", "goalDefeqTrue"] {
                ensure!(direction[boolean].is_boolean(), "Malformed search boolean");
            }
            ensure!(
                direction["script"].is_string() && direction["proof"].is_string(),
                "Malformed search proof"
            );
            ensure!(
                direction["elapsedMs"].is_u64() && direction["bridgeDepth"].is_u64(),
                "Malformed search budget record"
            );
            for array in [
                "usedConstants",
                "rejectedScripts",
                "failedScripts",
                "discovered",
                "rejectedProofs",
            ] {
                ensure!(strings(&direction[array]), "Malformed search details");
            }
        }
        if verdict == "EquivalentRestricted" {
            ensure!(
                directions["ref_to_cand"]["closed"] == true
                    && directions["cand_to_ref"]["closed"] == true,
                "The search lacks both directions"
            );
        }
    } else {
        ensure!(
            verdict != "EquivalentRestricted",
            "The search lacks direction records"
        );
    }
    if let Some(context) = search.get("context") {
        exact_fields(context, &["importErrors", "refErrors", "candErrors"], &[])?;
        ensure!(
            ["importErrors", "refErrors", "candErrors"]
                .iter()
                .all(|name| strings(&context[*name])),
            "Malformed context errors"
        );
    }
    if let Some(errors) = search.get("errors") {
        ensure!(strings(errors), "Malformed search errors");
    }
    if let Some(error) = search.get("error") {
        ensure!(error.is_string(), "Malformed search error");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report() -> Value {
        let direction = |name: &str| {
            serde_json::json!({
                "direction": name, "fixture": "controlled", "proof": "antecedent",
                "elaborated": {"antecedent_name":"antecedent", "goal_name":"goal",
                    "antecedent_type":"P", "goal_type":"P", "proof_term":"antecedent",
                    "axioms":["sorryAx"], "local_declarations":["antecedent","goal"], "roles_match":true},
                "modules":[{"name":"Init","path":"/tools/Init.olean","artifacts":[{"kind":"olean","path":"/tools/Init.olean"}]}],
                "verdict":{"file":"fixture.lean","verdict":"PASS","flags":0,
                    "flagDetails":[],"reasons":[],"ante":"antecedent","goal":"goal","assumed":[]}
            })
        };
        serde_json::json!({"schema":1,"id":"control","input_blake3":"identity",
            "configuration":configuration(),"search":null,"refusals":[],
            "reference_source":"frozen reference source","candidate_source":"frozen candidate source",
            "directions":[direction("ref_to_cand"), direction("cand_to_ref")]})
    }

    fn accepted(value: &Value) -> bool {
        parse(&value.to_string(), "control", "identity").is_ok_and(|report| equivalent(&report))
    }

    #[test]
    fn protocol_controls_refuse_mutated_claims() {
        let positive = report();
        assert!(accepted(&positive));
        let mut mutations = Vec::new();
        let mut failed = positive.clone();
        failed["directions"][0]["verdict"]["verdict"] = "FAIL".into();
        mutations.push(failed);
        let mut missing = positive.clone();
        missing["directions"].as_array_mut().unwrap().pop();
        mutations.push(missing);
        let mut stale = positive.clone();
        stale["input_blake3"] = "stale".into();
        mutations.push(stale);
        let mut schema = positive.clone();
        schema["schema"] = 2.into();
        mutations.push(schema);
        let mut disabled = positive.clone();
        disabled["configuration"]["disabled_audits"] = serde_json::json!(["NO_PROOFAUDIT"]);
        mutations.push(disabled);
        let mut axiom = positive.clone();
        axiom["directions"][0]["elaborated"]["axioms"] = serde_json::json!(["unapproved"]);
        mutations.push(axiom);
        let mut extra = positive.clone();
        let first = extra["directions"][0].clone();
        extra["directions"].as_array_mut().unwrap().push(first);
        mutations.push(extra);
        let mut role = positive.clone();
        role["directions"][0]["elaborated"]["roles_match"] = false.into();
        mutations.push(role);
        let mut assumed = positive.clone();
        assumed["directions"][0]["verdict"]["assumed"] = serde_json::json!(["extra"]);
        mutations.push(assumed);
        for value in mutations {
            assert!(!accepted(&value), "{value}");
        }
        for malformed in ["", "not JSON", "{}", "{\"schema\":1}", "{}\n{}"] {
            assert!(parse(malformed, "control", "identity").is_err());
        }
    }
}
