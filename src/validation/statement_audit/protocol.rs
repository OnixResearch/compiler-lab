use super::{AuditOutcome, Fixture};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::Path;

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

pub(super) const DIRECT_IMPORTS: [&str; 2] = ["Mathlib.Data.Nat.Basic", "Mathlib.Data.Int.Basic"];
const PROOF_DIRECTIONS: [&str; 2] = ["ref_to_cand", "cand_to_ref"];

pub(super) fn configuration() -> Value {
    serde_json::json!({
        "profile": "isolated-shadow-v1", "strict": true,
        "depth": 1, "lemma_cap": 24, "state_cap": 24,
        "discovery_budget": 64, "arm_budget": 80,
        "deep_level_budget": 1000000, "heartbeats": 100000,
        "pair_timeout_seconds": 20, "max_environments": 1,
        "disabled_audits": [], "imports": DIRECT_IMPORTS,
        "allowed_axioms": ["propext", "Classical.choice", "Quot.sound"],
        "assumed_placeholder": "antecedent only"
    })
}

fn search_terms(search: &Value) -> [Option<&str>; 2] {
    if matches!(search["verdict"].as_str(), Some("ExactMatch" | "DefEq")) {
        return [Some("antecedent"); 2];
    }
    let directions = &search["directions"];
    PROOF_DIRECTIONS.map(|name| {
        let direction = &directions[name];
        if direction["closed"] != true || direction["anteUsed"] != true {
            return None;
        }
        direction["proof"]
            .as_str()
            .filter(|term| !term.is_empty() && !term.contains("[truncated]"))
    })
}

// Audit.lean replaces both role names in search terms. Supplied terms stay literal.
fn proof_parts(term: &str, from_search: bool) -> impl Iterator<Item = &str> {
    let mut remaining = Some(term);
    std::iter::from_fn(move || {
        let text = remaining.take()?;
        if from_search {
            for (at, _) in text.match_indices("SemantEq") {
                if let Some(tail) = text[at..]
                    .strip_prefix("SemantEqRef.reference")
                    .or_else(|| text[at..].strip_prefix("SemantEqCand.candidate"))
                {
                    remaining = Some(tail);
                    return Some([&text[..at], "antecedent"]);
                }
            }
        }
        Some([text, ""])
    })
    .flatten()
}

enum ProofRecord<'a> {
    Verdict(&'a Direction),
    Refusal(&'a str),
}

fn bind_proofs<'a>(
    report: &'a NativeReport,
    requested_terms: Option<[&'a str; 2]>,
) -> Result<[Option<ProofRecord<'a>>; 2]> {
    ensure!(
        report.directions.len() + report.refusals.len() <= PROOF_DIRECTIONS.len(),
        "Extra direction records"
    );
    let mut pending = if let Some(terms) = requested_terms {
        ensure!(
            report.search.is_null(),
            "Unexpected search result for a proof request"
        );
        terms.map(Some)
    } else {
        validate_search(&report.search, &report.id)?;
        search_terms(&report.search)
    };
    let mut records = [None, None];
    let mut take_term = |name: &str| {
        let slot = PROOF_DIRECTIONS
            .iter()
            .position(|&direction| direction == name)
            .ok_or_else(|| anyhow::anyhow!("Unknown proof direction: {name}"))?;
        pending[slot]
            .take()
            .map(|term| (slot, term))
            .ok_or_else(|| anyhow::anyhow!("Unexpected or duplicate proof record for {name}"))
    };
    for refusal in &report.refusals {
        let (slot, term) = take_term(&refusal.direction)?;
        records[slot] = Some(ProofRecord::Refusal(term));
        ensure!(
            !refusal.reason.is_empty(),
            "Empty refusal for {}",
            refusal.direction
        );
    }
    for direction in &report.directions {
        let (slot, term) = take_term(&direction.direction)?;
        ensure!(
            !direction.proof.is_empty() && !direction.fixture.is_empty(),
            "Missing proof evidence"
        );
        let matches = source_matches(
            &direction.proof,
            proof_parts(term, requested_terms.is_none()),
        );
        ensure!(
            matches,
            "The proof for {} differs from the selected term",
            direction.direction
        );
        records[slot] = Some(ProofRecord::Verdict(direction));
    }
    for (name, term) in PROOF_DIRECTIONS.into_iter().zip(pending) {
        ensure!(term.is_none(), "Missing verdict or refusal for {name}");
    }
    Ok(records)
}

fn validate_report<'a>(
    report: &'a NativeReport,
    id: &str,
    input: &str,
    requested_terms: Option<[&'a str; 2]>,
) -> Result<[Option<ProofRecord<'a>>; 2]> {
    ensure!(report.schema == 1, "Unsupported statement-audit schema");
    ensure!(
        report.id == id && report.input_blake3 == input,
        "Stale input identity"
    );
    ensure!(
        report.configuration == configuration(),
        "The audit profile differs"
    );
    let records = bind_proofs(report, requested_terms)?;
    ensure!(
        !report.reference_source.is_empty() && !report.candidate_source.is_empty(),
        "Missing exact statement sources"
    );
    // Both directions use the same header. Module order does not affect identity.
    let mut unmatched_imports = BTreeSet::new();
    for (index, direction) in report.directions.iter().enumerate() {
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
        // The pinned ProofAudit.auditFixture returns a FAIL only when it has failure reasons.
        match verdict.verdict.as_str() {
            "PASS" => ensure!(
                verdict.reasons.is_empty(),
                "PASS in {} reports failure reasons",
                direction.direction
            ),
            "FAIL" => ensure!(
                !verdict.reasons.is_empty()
                    && verdict
                        .reasons
                        .iter()
                        .all(|reason| !reason.trim_start().is_empty()),
                "FAIL in {} needs at least one failure reason and no blank entries",
                direction.direction
            ),
            "SKIP_SORRY" => ensure!(
                verdict.reasons.is_empty() && verdict.flag_details.is_empty(),
                "SKIP_SORRY in {} reports reasons or warnings",
                direction.direction
            ),
            "ERROR" => {}
            other => anyhow::bail!(
                "Unknown upstream verdict in {}: {other}",
                direction.direction
            ),
        }
        ensure!(
            verdict.flags == verdict.flag_details.len(),
            "Malformed flag count"
        );
        if verdict.verdict != "ERROR" {
            ensure!(
                verdict.ante == "antecedent"
                    && verdict.goal == "goal"
                    && verdict.assumed.is_empty(),
                "Unexpected assumed theorem"
            );
        }
        ensure!(!direction.modules.is_empty(), "Missing import closure");
        for module in &direction.modules {
            ensure!(
                !module.name.is_empty() && !module.path.is_empty(),
                "Malformed import closure"
            );
            let name = module.name.as_str();
            if index == 0 {
                ensure!(
                    unmatched_imports.insert(name),
                    "Duplicate imported module: {name}"
                );
            } else {
                ensure!(
                    unmatched_imports.remove(name),
                    "Unexpected or duplicate imported module in {}: {name}",
                    direction.direction
                );
            }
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
        if index == 0 {
            for name in DIRECT_IMPORTS {
                ensure!(
                    unmatched_imports.contains(name),
                    "Missing direct import in {}: {name}",
                    direction.direction
                );
            }
        } else if let Some(name) = unmatched_imports.first() {
            anyhow::bail!("Missing imported module in {}: {name}", direction.direction);
        }
    }
    Ok(records)
}

fn source_matches<'a>(source: &str, parts: impl IntoIterator<Item = &'a str>) -> bool {
    parts
        .into_iter()
        .try_fold(source, |rest, part| rest.strip_prefix(part))
        == Some("")
}

fn retained_fixture_matches<'a>(
    path: &Path,
    parts: impl IntoIterator<Item = &'a str>,
) -> io::Result<bool> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Ok(false);
    }
    let mut file = fs::File::open(path)?;
    let mut buffer = [0; 8192];
    let mut pending: &[u8] = &[];
    for part in parts {
        let mut expected = part.as_bytes();
        while !expected.is_empty() {
            if pending.is_empty() {
                let count = file.read(&mut buffer)?;
                if count == 0 {
                    return Ok(false);
                }
                pending = &buffer[..count];
            }
            let count = pending.len().min(expected.len());
            if pending[..count] != expected[..count] {
                return Ok(false);
            }
            pending = &pending[count..];
            expected = &expected[count..];
        }
    }
    Ok(pending.is_empty() && file.read(&mut buffer[..1])? == 0)
}

pub(super) fn read_case(
    directory: &Path,
    case: &Fixture,
    header: &str,
    input: &str,
    terms: Option<[&str; 2]>,
) -> Result<NativeReport> {
    let report = serde_json::from_slice(&fs::read(directory.join("native-output.json"))?)?;
    let records = validate_report(&report, &case.id, input, terms)?;
    for (role, statement, source) in [
        ("reference", &case.reference, &report.reference_source),
        ("candidate", &case.candidate, &report.candidate_source),
    ] {
        ensure!(
            source_matches(
                source,
                [
                    header,
                    "\ntheorem ",
                    role,
                    " : ",
                    statement,
                    " := by sorry\n"
                ]
            ),
            "The retained {role} source differs"
        );
    }
    for (name, record) in PROOF_DIRECTIONS.into_iter().zip(records) {
        let (term, verdict) = match record {
            Some(ProofRecord::Verdict(d)) => (d.proof.as_str(), Some(d)),
            Some(ProofRecord::Refusal(term)) => (term, None),
            None => continue,
        };
        let (antecedent, goal) = case.implication(name)?;
        let mut path = directory.join(name);
        path.set_extension("lean");
        let expected = [
            header,
            "\ntheorem antecedent : ",
            antecedent,
            " := by sorry\ntheorem goal : ",
            goal,
            " := ",
        ]
        .into_iter()
        .chain(proof_parts(term, verdict.is_none() && terms.is_none()))
        .chain(["\n"]);
        let retained = if let Some(d) = verdict {
            ensure!(
                path.to_str() == Some(d.verdict.file.as_str()),
                "The {name} verdict names {}, expected {}",
                d.verdict.file,
                path.display()
            );
            ensure!(
                source_matches(&d.fixture, expected),
                "The reported fixture for {} differs from the frozen implication or proof",
                path.display()
            );
            retained_fixture_matches(&path, [d.fixture.as_str()])
        } else {
            retained_fixture_matches(&path, expected)
        };
        ensure!(
            retained
                .with_context(|| format!("Cannot check the retained fixture {}", path.display()))?,
            "The retained fixture differs: {}",
            path.display()
        );
    }
    Ok(report)
}

fn equivalent(report: &NativeReport) -> bool {
    (report.search.is_null()
        || matches!(
            report.search["verdict"].as_str(),
            Some("ExactMatch" | "DefEq" | "EquivalentRestricted")
        ))
        && report.refusals.is_empty()
        && report.directions.len() == 2
        && report.directions.iter().all(|direction| {
            direction.verdict.verdict == "PASS"
                && direction
                    .verdict
                    .flag_details
                    .iter()
                    .all(|flag| !flag.starts_with("axiom ") && !flag.starts_with("severe: "))
        })
}

pub(super) fn assessment(report: &NativeReport) -> Result<(AuditOutcome, Option<String>)> {
    if equivalent(report) {
        return Ok((AuditOutcome::RestrictedEquivalence, None));
    }
    let mut refused_verdict = None;
    let outcome = match report.search["verdict"].as_str() {
        Some("Timeout") => AuditOutcome::Timeout,
        Some("NotAProposition") => AuditOutcome::Unsupported,
        Some(
            "ReferenceCompileError"
            | "CandidateCompileError"
            | "BothCompileError"
            | "ContextMergeError"
            | "ReferenceNoStatement"
            | "CandidateNoStatement"
            | "MalformedInput"
            | "InternalError",
        ) => AuditOutcome::HarnessError,
        _ => {
            for direction in &report.directions {
                let verdict = &direction.verdict;
                match verdict.verdict.as_str() {
                    "ERROR" => {
                        let detail = verdict
                            .reasons
                            .first()
                            .map_or("No diagnostic", String::as_str);
                        return Ok((
                            AuditOutcome::HarnessError,
                            Some(format!(
                                "Proof audit error in {}: {detail}",
                                direction.direction
                            )),
                        ));
                    }
                    "FAIL" | "SKIP_SORRY" => {
                        refused_verdict.get_or_insert(direction);
                    }
                    _ => {}
                }
            }
            if refused_verdict.is_some() || !report.refusals.is_empty() {
                AuditOutcome::Refusal
            } else {
                AuditOutcome::Inconclusive
            }
        }
    };
    let reason = if !report.refusals.is_empty() {
        Some(serde_json::to_string(&report.refusals)?)
    } else if let Some(direction) = refused_verdict {
        let name = &direction.direction;
        let label = &direction.verdict.verdict;
        Some(match direction.verdict.reasons.first() {
            Some(detail) => format!("Proof audit {label} in {name}: {detail}"),
            None => format!("Proof audit {label} in {name}"),
        })
    } else if report.directions.len() != 2 {
        Some("Both audited implication directions are necessary. No proof does not establish inequivalence.".into())
    } else {
        None
    };
    Ok((outcome, reason))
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
    ensure!(
        !search.is_null(),
        "Missing search result for a search request"
    );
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
    // SemantEq derives these four verdicts from the two closed flags.
    let expected_closed = match verdict {
        "EquivalentRestricted" => Some([true, true]),
        "LikelyTooWeak" => Some([true, false]),
        "LikelyTooStrong" => Some([false, true]),
        "Inconclusive" => Some([false, false]),
        "ExactMatch"
        | "DefEq"
        | "Timeout"
        | "ReferenceCompileError"
        | "CandidateCompileError"
        | "BothCompileError"
        | "ContextMergeError"
        | "ReferenceNoStatement"
        | "CandidateNoStatement"
        | "NotAProposition"
        | "MalformedInput"
        | "InternalError" => None,
        _ => anyhow::bail!("Unsupported search verdict: {verdict}"),
    };
    if expected_closed.is_some() || matches!(verdict, "ExactMatch" | "DefEq") {
        ensure!(
            search.get("elapsedMs").is_some() && search.get("comparison").is_some(),
            "Missing search duration or comparison for {verdict}"
        );
        for name in ["reference", "candidate"] {
            let side = &search[name];
            ensure!(
                side["ok"] == true && side["statement"].is_object(),
                "Missing successful {name} statement for {verdict}"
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
        match verdict {
            "ExactMatch" => ensure!(
                comparison["alphaEq"] == true,
                "The exact-match identity differs"
            ),
            "DefEq" => ensure!(
                comparison["defEq"] == true,
                "The definitional identity differs"
            ),
            _ if expected_closed.is_some() => ensure!(
                comparison["alphaEq"] == false && comparison["defEq"] != true,
                "The {verdict} implication search contradicts its statement comparison"
            ),
            _ => {}
        }
    }
    if let Some(directions) = search.get("directions") {
        exact_fields(directions, &PROOF_DIRECTIONS, &[])?;
        for (index, name) in PROOF_DIRECTIONS.into_iter().enumerate() {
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
            if let Some(expected) = expected_closed {
                ensure!(
                    direction["closed"] == expected[index],
                    "The {verdict} search contradicts {name}.closed"
                );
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
    } else {
        ensure!(
            expected_closed.is_none(),
            "The {verdict} search lacks direction records"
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

    fn module(name: &str) -> Value {
        let path = format!("/tools/{name}.olean");
        serde_json::json!({"name":name,"path":path,"artifacts":[{"kind":"olean","path":path}]})
    }

    fn modules(direction: &mut Value) -> &mut Vec<Value> {
        direction["modules"].as_array_mut().unwrap()
    }

    const REQUESTED: [&str; 2] = ["antecedent", "(antecedent)"];
    const FAIL_REASON: &str = "proof never touches the antecedent";
    const HEADER: &str = "import Mathlib.Data.Nat.Basic\nimport Mathlib.Data.Int.Basic\n";

    fn report() -> Value {
        let direction = |name: &str, proof: &str| {
            serde_json::json!({
                "direction": name, "fixture": "controlled", "proof": proof,
                "elaborated": {"antecedent_name":"antecedent", "goal_name":"goal",
                    "antecedent_type":"P", "goal_type":"P", "proof_term":"antecedent",
                    "axioms":["sorryAx"], "local_declarations":["antecedent","goal"], "roles_match":true},
                "modules": DIRECT_IMPORTS.map(module),
                "verdict":{"file":"fixture.lean","verdict":"PASS","flags":0,
                    "flagDetails":[],"reasons":[],"ante":"antecedent","goal":"goal","assumed":[]}
            })
        };
        serde_json::json!({"schema":1,"id":"control","input_blake3":"identity",
            "configuration":configuration(),"search":null,"refusals":[],
            "reference_source":"frozen reference source","candidate_source":"frozen candidate source",
            "directions":[direction("ref_to_cand", REQUESTED[0]), direction("cand_to_ref", REQUESTED[1])]})
    }

    fn implication_search(verdict: &str, [forward, reverse]: [bool; 2]) -> Value {
        let side = |name: &str, ty: &str| {
            serde_json::json!({
                "ok":true,"errors":[],"supersetEnv":false,"statement":{"name":name,"type":ty}
            })
        };
        let direction = |closed: bool, term: &str| {
            serde_json::json!({
                "closed":closed,"anteUsed":closed,"proof":if closed { term } else { "" },
                "script":"","elapsedMs":1,"goalDefeqTrue":false,"bridgeDepth":0,
                "usedConstants":[],"rejectedScripts":[],"failedScripts":[],"discovered":[],"rejectedProofs":[]
            })
        };
        serde_json::json!({
            "id":"control","verdict":verdict,"elapsedMs":2,
            "reference":side("reference", "P"),"candidate":side("candidate", "Q"),
            "comparison":{"alphaEq":false,"defEq":false,"refUnfolded":"P","candUnfolded":"Q"},
            "directions":{"ref_to_cand":direction(forward, "SemantEqRef.reference"),
                "cand_to_ref":direction(reverse, "(SemantEqCand.candidate)")}
        })
    }

    fn case_report(case: &Fixture) -> Value {
        let mut value = report();
        value["id"] = case.id.as_str().into();
        value["reference_source"] = format!(
            "{HEADER}\ntheorem reference : {} := by sorry\n",
            case.reference
        )
        .into();
        value["candidate_source"] = format!(
            "{HEADER}\ntheorem candidate : {} := by sorry\n",
            case.candidate
        )
        .into();
        value
    }

    fn case_outcome(
        directory: &Path,
        case: &Fixture,
        terms: Option<[&str; 2]>,
        value: &Value,
    ) -> Result<AuditOutcome> {
        serde_json::to_writer(
            fs::File::create(directory.join("native-output.json"))?,
            value,
        )?;
        Ok(assessment(&read_case(directory, case, HEADER, "identity", terms)?)?.0)
    }

    #[test]
    fn a_verdict_needs_the_fixture_for_its_case_and_direction() -> Result<()> {
        let work = tempfile::tempdir()?;
        let manifest: super::super::Manifest = serde_json::from_str(super::super::MANIFEST)?;
        let case = manifest
            .cases
            .into_iter()
            .find(|c| c.id == "dead-reference-mention")
            .unwrap();
        let terms = case.proofs.as_ref().unwrap().each_ref().map(String::as_str);
        let mut value = case_report(&case);
        for (i, (name, ante, goal)) in [
            ("ref_to_cand", &case.reference, &case.candidate),
            ("cand_to_ref", &case.candidate, &case.reference),
        ]
        .into_iter()
        .enumerate()
        {
            let path = work.path().join(format!("{name}.lean"));
            let source = format!(
                "{HEADER}\ntheorem antecedent : {ante} := by sorry\ntheorem goal : {goal} := {}\n",
                terms[i]
            );
            fs::write(&path, &source)?;
            let direction = &mut value["directions"][i];
            direction["proof"] = terms[i].into();
            direction["fixture"] = source.into();
            direction["verdict"]["file"] = serde_json::to_value(path)?;
            direction["verdict"]["verdict"] = "FAIL".into();
            direction["verdict"]["reasons"] = serde_json::json!([FAIL_REASON]);
        }
        let check = |value: &Value| case_outcome(work.path(), &case, Some(terms), value);
        assert_eq!(check(&value)?, AuditOutcome::Refusal);
        let file = work.path().join("cand_to_ref.lean");
        let previous = work.path().join("older-case");
        fs::create_dir(&previous)?;
        let stale = previous.join("cand_to_ref.lean");
        fs::copy(&file, &stale)?;
        let mut other = value.clone();
        other["directions"][1]["verdict"]["file"] = serde_json::to_value(stale)?;
        let decision = check(&other);
        assert!(
            decision.is_err(),
            "A verdict for an older case counted as {decision:?}"
        );

        let reverse = value["directions"][1]["fixture"].as_str().unwrap();
        for wrong in [
            value["directions"][0]["fixture"]
                .as_str()
                .unwrap()
                .to_owned(),
            reverse.replace(terms[1], terms[0]),
        ] {
            fs::write(&file, &wrong)?;
            other = value.clone();
            other["directions"][1]["fixture"] = wrong.into();
            assert!(
                check(&other).is_err(),
                "Matching files can still contain the wrong implication"
            );
        }
        fs::write(&file, reverse.replace("goal :", "test :"))?;
        assert!(
            check(&value).is_err(),
            "The retained bytes differ at the same length"
        );
        fs::remove_file(&file)?;
        let error = check(&value).expect_err("The verdict lacks its retained fixture");
        assert!(
            format!("{error:#}").contains("cand_to_ref.lean"),
            "{error:#}"
        );
        Ok(())
    }

    #[test]
    fn a_refusal_needs_the_retained_source_for_its_proof_mode() -> Result<()> {
        let work = tempfile::tempdir()?;
        let case = Fixture {
            id: "control".into(),
            expected: "non_success".into(),
            reference: "True".into(),
            candidate: "False".into(),
            proofs: None,
        };
        let mut value = case_report(&case);
        value["directions"] = serde_json::json!([]);
        value["refusals"] = serde_json::json!([
            {"direction":"cand_to_ref", "reason":"Not a pure term"},
            {"direction":"ref_to_cand", "reason":"Not a pure term"}
        ]);
        let forward = work.path().join("ref_to_cand.lean");
        let reverse = work.path().join("cand_to_ref.lean");
        let raw = format!("by /- {} -/ exact SemantEqCand.candidate", "x".repeat(8192));
        let supplied = Some(["by exact SemantEqRef.reference", raw.as_str()]);
        fs::write(
            &forward,
            format!(
                "{HEADER}\ntheorem antecedent : True := by sorry\ntheorem goal : False := by exact SemantEqRef.reference\n"
            ),
        )?;
        let source = |term: &str| {
            format!(
                "{HEADER}\ntheorem antecedent : False := by sorry\ntheorem goal : True := {term}\n"
            )
        };
        fs::write(&reverse, source(&raw))?;
        assert_eq!(
            case_outcome(work.path(), &case, supplied, &value)?,
            AuditOutcome::Refusal
        );
        fs::remove_file(&reverse)?;
        let decision = case_outcome(work.path(), &case, supplied, &value);
        assert!(
            decision.is_err(),
            "Missing reverse refusal fixture: {decision:?}"
        );

        let adapted = source(&raw.replace("SemantEqCand.candidate", "antecedent"));
        fs::write(&reverse, &adapted)?;
        assert!(
            case_outcome(work.path(), &case, supplied, &value).is_err(),
            "Supplied terms remain literal"
        );
        value["search"] = implication_search("LikelyTooStrong", [false, true]);
        value["search"]["directions"]["cand_to_ref"]["proof"] = raw.as_str().into();
        value["refusals"].as_array_mut().unwrap().pop();
        fs::remove_file(forward)?;
        assert_eq!(
            case_outcome(work.path(), &case, None, &value)?,
            AuditOutcome::Refusal
        );
        for stale in [
            source(&raw),
            adapted.replace("goal : True", "goal : Bool"),
            adapted.replace("exact antecedent", "exact Antecedent"),
            adapted + "\n",
        ] {
            fs::write(&reverse, stale)?;
            let error = case_outcome(work.path(), &case, None, &value)
                .expect_err("Wrong refused search source");
            assert!(
                format!("{error:#}").contains("cand_to_ref.lean"),
                "{error:#}"
            );
        }
        Ok(())
    }

    fn assess_report(
        value: &Value,
        terms: Option<[&str; 2]>,
    ) -> Result<(AuditOutcome, Option<String>)> {
        let report = NativeReport::deserialize(value)?;
        validate_report(&report, "control", "identity", terms)?;
        assessment(&report)
    }

    fn assess(value: &Value) -> Result<(AuditOutcome, Option<String>)> {
        assess_report(value, Some(REQUESTED))
    }

    fn assess_search(value: &Value) -> Result<(AuditOutcome, Option<String>)> {
        assess_report(value, None)
    }

    fn accepted(value: &Value) -> bool {
        matches!(assess(value), Ok((AuditOutcome::RestrictedEquivalence, _)))
    }

    #[test]
    fn a_proof_verdict_needs_the_term_for_its_named_direction() {
        let mut value = report();
        value["directions"].as_array_mut().unwrap().reverse();
        assert!(accepted(&value), "Record order does not change the request");
        value["directions"][0]["proof"] = REQUESTED[0].into();
        let error = assess(&value).unwrap_err().to_string();
        assert!(error.contains("cand_to_ref"), "{error}");
    }

    #[test]
    fn the_request_mode_determines_the_evidence() -> Result<()> {
        let mut value = report();
        assert!(
            assess_search(&value).is_err(),
            "A search needs its native result"
        );
        value["search"] = implication_search("LikelyTooWeak", [true, false]);
        assert!(
            assess(&value).is_err(),
            "A proof request does not use search"
        );
        value["directions"].as_array_mut().unwrap().pop();
        assert_eq!(assess_search(&value)?.0, AuditOutcome::Inconclusive);
        value["search"] = Value::Null;
        assert!(
            assess(&value).is_err(),
            "The second requested proof lacks a record"
        );
        Ok(())
    }

    #[test]
    fn an_incomplete_search_cannot_satisfy_a_negative_control() -> Result<()> {
        let mut value = report();
        value["directions"] = serde_json::json!([]);
        value["search"] = implication_search("Inconclusive", [false, false]);
        assert_eq!(assess_search(&value)?.0, AuditOutcome::Inconclusive);
        for field in [
            "directions",
            "reference",
            "candidate",
            "comparison",
            "elapsedMs",
        ] {
            let mut incomplete = value.clone();
            incomplete["search"].as_object_mut().unwrap().remove(field);
            let decision = assess_search(&incomplete);
            assert!(
                decision.is_err(),
                "No {field} in the search result: {decision:?}"
            );
        }
        for field in ["alphaEq", "defEq"] {
            value["search"]["comparison"][field] = true.into();
            let decision = assess_search(&value);
            assert!(
                decision.is_err(),
                "{field} contradicts Inconclusive: {decision:?}"
            );
            value["search"]["comparison"][field] = false.into();
        }
        value["search"]["verdict"] = "Timeout".into();
        value["search"]
            .as_object_mut()
            .unwrap()
            .remove("directions");
        assert_eq!(assess_search(&value)?.0, AuditOutcome::Timeout);
        Ok(())
    }

    #[test]
    fn implication_verdicts_match_the_directions_that_closed() -> Result<()> {
        for (verdict, closed) in [
            ("Inconclusive", [false, false]),
            ("LikelyTooWeak", [true, false]),
            ("LikelyTooStrong", [false, true]),
            ("EquivalentRestricted", [true, true]),
        ] {
            let mut search = implication_search(verdict, closed);
            validate_search(&search, "control")?;
            for (name, expected) in ["ref_to_cand", "cand_to_ref"].into_iter().zip(closed) {
                search["directions"][name]["closed"] = (!expected).into();
                let error = validate_search(&search, "control").unwrap_err().to_string();
                assert!(error.contains(name) && error.contains(verdict), "{error}");
                search["directions"][name]["closed"] = expected.into();
            }
        }
        Ok(())
    }

    #[test]
    fn search_proof_verdicts_need_the_terms_selected_for_their_directions() -> Result<()> {
        let mut value = report();
        value["search"] = implication_search("EquivalentRestricted", [true, true]);
        value["search"]["directions"]["ref_to_cand"]["proof"] =
            "fun h => ⟨SemantEqRef.reference h, SemantEqRef.reference h⟩".into();
        value["directions"][0]["proof"] = "fun h => ⟨antecedent h, antecedent h⟩".into();
        value["directions"].as_array_mut().unwrap().reverse();
        assert_eq!(
            assess_search(&value)?.0,
            AuditOutcome::RestrictedEquivalence
        );
        value["directions"][0]["proof"] = "True.intro".into();
        let error = assess_search(&value).expect_err("Substituted reverse search term");
        assert!(error.to_string().contains("cand_to_ref"), "{error}");
        Ok(())
    }

    #[test]
    fn search_proof_records_require_one_selected_term_each() -> Result<()> {
        let mut value = report();
        value["directions"] = serde_json::json!([]);
        value["search"] = implication_search("LikelyTooWeak", [true, false]);
        let decision = assess_search(&value);
        assert!(
            decision.is_err(),
            "Missing forward proof audit: {decision:?}"
        );
        value["refusals"] = serde_json::json!([{"direction":"cand_to_ref", "reason":"No proof"}]);
        assert!(
            assess_search(&value).is_err(),
            "Search selected only the forward term"
        );
        value["refusals"][0]["direction"] = "ref_to_cand".into();
        assert_eq!(assess_search(&value)?.0, AuditOutcome::Refusal);

        for (field, change, verdict) in [
            ("closed", false.into(), "Inconclusive"),
            ("anteUsed", false.into(), "LikelyTooWeak"),
            ("proof", "".into(), "LikelyTooWeak"),
            ("proof", "term [truncated]".into(), "LikelyTooWeak"),
        ] {
            let mut skipped = value.clone();
            skipped["search"]["verdict"] = verdict.into();
            skipped["search"]["directions"]["ref_to_cand"][field] = change;
            assert!(
                assess_search(&skipped).is_err(),
                "No auditable proof: {field}"
            );
            skipped["refusals"] = serde_json::json!([]);
            assert_eq!(assess_search(&skipped)?.0, AuditOutcome::Inconclusive);
        }
        Ok(())
    }

    #[test]
    fn both_identity_shortcuts_select_only_the_antecedent_term() -> Result<()> {
        for (verdict, flag) in [("ExactMatch", "alphaEq"), ("DefEq", "defEq")] {
            let mut value = report();
            let mut search = implication_search(verdict, [false, false]);
            search.as_object_mut().unwrap().remove("directions");
            search["comparison"][flag] = true.into();
            value["search"] = search;
            value["directions"][1]["proof"] = "antecedent".into();
            assert_eq!(
                assess_search(&value)?.0,
                AuditOutcome::RestrictedEquivalence
            );
            value["directions"][0]["proof"] = "(antecedent)".into();
            assert!(
                assess_search(&value).is_err(),
                "{verdict} selected the literal antecedent"
            );
        }
        Ok(())
    }

    #[test]
    fn proof_directions_must_report_the_same_module_names() {
        let mut value = report();
        for direction in value["directions"].as_array_mut().unwrap() {
            modules(direction).push(module("Logic"));
        }
        modules(&mut value["directions"][1]).reverse();
        assert!(accepted(&value));

        modules(&mut value["directions"][1]).remove(0);
        assert!(!accepted(&value), "The reverse direction lacks Logic");
        modules(&mut value["directions"][1]).push(module("Other"));
        assert!(
            !accepted(&value),
            "Equal counts do not establish equal imports"
        );

        value["directions"].as_array_mut().unwrap().pop();
        value["refusals"] = serde_json::json!([{"direction":"cand_to_ref","reason":"No proof"}]);
        assert_eq!(assess(&value).unwrap().0, AuditOutcome::Refusal);
    }

    #[test]
    fn reported_modules_must_include_each_direct_import() {
        for import in DIRECT_IMPORTS {
            let mut value = report();
            for direction in value["directions"].as_array_mut().unwrap() {
                modules(direction).retain(|module| module["name"] != import);
            }
            assert!(assess(&value).is_err(), "Both directions omit {import}");
            value["directions"].as_array_mut().unwrap().remove(0);
            value["refusals"] =
                serde_json::json!([{"direction":"ref_to_cand","reason":"No proof"}]);
            assert!(
                assess(&value).is_err(),
                "The only proof direction omits {import}"
            );
        }
    }

    #[test]
    fn verdict_diagnostics_must_support_the_outcome() {
        let mut value = report();
        let other = &mut value["directions"][0]["verdict"];
        other["verdict"] = "FAIL".into();
        other["reasons"] = serde_json::json!([FAIL_REASON]);
        let cases: &[(&str, &[&str], &[&str])] = &[
            ("FAIL", &[], &[]),
            ("FAIL", &[" \t"], &[]),
            ("FAIL", &["failure", ""], &[]),
            ("PASS", &["failure"], &[]),
            ("SKIP_SORRY", &["failure"], &[]),
            ("SKIP_SORRY", &[], &["warning"]),
        ];
        for &(label, reasons, flags) in cases {
            let verdict = &mut value["directions"][1]["verdict"];
            verdict["verdict"] = label.into();
            verdict["reasons"] = serde_json::json!(reasons);
            verdict["flags"] = flags.len().into();
            verdict["flagDetails"] = serde_json::json!(flags);
            let decision = assess(&value);
            assert!(decision.is_err(), "Contradictory {label}: {decision:?}");
            let error = decision.unwrap_err().to_string();
            assert!(
                error.contains(label) && error.contains("cand_to_ref"),
                "{error}"
            );
        }
    }

    #[test]
    fn verdict_diagnostics_explain_a_proof_refusal() -> Result<()> {
        let mut value = report();
        let pass = &mut value["directions"][0]["verdict"];
        pass["flags"] = 1.into();
        pass["flagDetails"] = serde_json::json!(["ordinary warning"]);
        assert_eq!(assess(&value)?.0, AuditOutcome::RestrictedEquivalence);
        for (label, reasons) in [
            ("FAIL", &[FAIL_REASON, "another failure"][..]),
            ("SKIP_SORRY", &[][..]),
        ] {
            let verdict = &mut value["directions"][1]["verdict"];
            verdict["verdict"] = label.into();
            verdict["reasons"] = serde_json::json!(reasons);
            let (outcome, reason) = assess(&value)?;
            assert_eq!(outcome, AuditOutcome::Refusal);
            let reason = reason.expect("A refused verdict needs a case diagnostic");
            assert!(
                reason.contains("cand_to_ref") && reason.contains(label),
                "{reason}"
            );
            if label == "FAIL" {
                assert!(reason.contains(FAIL_REASON), "{reason}");
            }
        }
        Ok(())
    }

    #[test]
    fn an_upstream_error_is_not_a_proof_refusal() -> Result<()> {
        for (index, name) in ["ref_to_cand", "cand_to_ref"].into_iter().enumerate() {
            let mut value = report();
            let other = &mut value["directions"][1 - index]["verdict"];
            other["verdict"] = "FAIL".into();
            other["reasons"] = serde_json::json!([FAIL_REASON]);
            let why = "audit crashed: interrupted";
            let verdict = &mut value["directions"][index]["verdict"];
            verdict["verdict"] = "ERROR".into();
            verdict["reasons"] = serde_json::json!([why]);
            let (outcome, reason) = assess(&value)?;
            assert_eq!(outcome, AuditOutcome::HarnessError);
            let reason = reason.expect("A checker error needs a diagnostic");
            assert!(reason.contains(name) && reason.contains(why), "{reason}");
        }
        Ok(())
    }

    #[test]
    fn an_upstream_error_can_precede_role_selection() -> Result<()> {
        let mut value = report();
        value["directions"].as_array_mut().unwrap().remove(0);
        value["refusals"] = serde_json::json!([{"direction":"ref_to_cand","reason":"No proof"}]);
        let verdict = &mut value["directions"][0]["verdict"];
        verdict["ante"] = "[anonymous]".into();
        verdict["goal"] = "[anonymous]".into();
        verdict["verdict"] = "ERROR".into();
        let why = "expected ≥2 theorems, found 1";
        verdict["reasons"] = serde_json::json!([why]);
        let (outcome, reason) = assess(&value)?;
        assert_eq!(outcome, AuditOutcome::HarnessError);
        let reason = reason.expect("A checker error needs a diagnostic");
        assert!(
            reason.contains("cand_to_ref") && reason.contains(why),
            "{reason}"
        );
        for label in ["PASS", "FAIL", "SKIP_SORRY"] {
            let verdict = &mut value["directions"][0]["verdict"];
            verdict["verdict"] = label.into();
            verdict["reasons"] = if label == "FAIL" {
                serde_json::json!([FAIL_REASON])
            } else {
                serde_json::json!([])
            };
            assert!(assess(&value).is_err(), "{label} needs the audited roles");
        }
        Ok(())
    }

    #[test]
    fn protocol_controls_refuse_mutated_claims() {
        let positive = report();
        assert!(accepted(&positive));
        let mut mutations = Vec::new();
        let mut failed = positive.clone();
        failed["directions"][0]["verdict"]["verdict"] = "FAIL".into();
        failed["directions"][0]["verdict"]["reasons"] = serde_json::json!([FAIL_REASON]);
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
            assert!(serde_json::from_str::<NativeReport>(malformed).is_err());
        }
    }
}
