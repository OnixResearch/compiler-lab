//! Required controls. Every admission constructs and checks each control again.
//!
//! Each control names the stage that must refuse it. A refusal at another stage does not
//! count, so an unrelated parse error cannot stand in for semantic-policy coverage.

use super::super::Session;
use super::checker::{self, CheckerStage, CheckerVerdict};
use super::subject::{self, mutate};
use super::{
    Admission, CheckerChoice, Evaluation, Frozen, Material, Obligation, Role, Shared, Stage,
    SubjectBytes, Verdict, admission, evaluate, spec, write_file,
};
use anyhow::Result;
use serde_json::{Value, json};
use std::time::Duration;

pub(super) const MANIFEST: &str = include_str!("controls/manifest.json");
/// The fixture files that admission checks. The `.mm1` sources stay provenance only.
const FIXTURES: [(&str, &[u8]); 7] = [
    ("sorry.mm0", include_bytes!("controls/sorry.mm0")),
    ("sorry.mmb", include_bytes!("controls/sorry.mmb")),
    ("oracle.mm0", include_bytes!("controls/oracle.mm0")),
    ("oracle.mmb", include_bytes!("controls/oracle.mmb")),
    (
        "oracle-named-sorry.mm0",
        include_bytes!("controls/oracle-named-sorry.mm0"),
    ),
    ("different.mm0", include_bytes!("controls/different.mm0")),
    ("different.mmb", include_bytes!("controls/different.mmb")),
];
/// The address-space limit of the resource control, below the static checker arrays.
const EXHAUSTED_ADDRESS_SPACE: u64 = 16 << 20;
/// The wall-clock limit of the timeout control. Its specification stream never ends.
const EXHAUSTED_WALL_CLOCK: Duration = Duration::from_millis(1000);

/// A change to the endpoint subject: replacement original and rewritten graphs.
type GraphChange = dyn Fn(
    &subject::Graph,
    &subject::Graph,
    &[subject::Step],
) -> Option<(Option<subject::Graph>, Option<subject::Graph>)>;

/// Every required control, in report order.
pub(super) const REQUIRED: [&str; 23] = [
    "mmb-sorry",
    "arbitrary-axiom",
    "arbitrary-axiom-named-sorry",
    "different-theorem",
    "different-proof-frozen-specification",
    "extra-axiom",
    "changed-axiom-formula",
    "renamed-axiom",
    "changed-definition",
    "missing-obligation",
    "weaker-postcondition",
    "stronger-precondition",
    "reordered-outputs",
    "unrelated-endpoint",
    "changed-shared-use",
    "changed-consumed-bits",
    "stale-subject",
    "truncated-proof",
    "malformed-proof",
    "no-parser-checker",
    "changed-checker-settings",
    "exhausted-address-space",
    "exhausted-wall-clock",
];

/// Controls that check only compiler-lab fixtures, independent of the submission.
const FIXTURE_CONTROLS: [&str; 4] = [
    "mmb-sorry",
    "arbitrary-axiom",
    "arbitrary-axiom-named-sorry",
    "different-theorem",
];

/// One fixture file, checked against the manifest digest.
pub(super) fn fixture(name: &str) -> Option<&'static [u8]> {
    let manifest: Value = serde_json::from_str(MANIFEST).ok()?;
    let bytes = FIXTURES
        .iter()
        .find(|(file, _)| *file == name)
        .map(|(_, bytes)| *bytes)?;
    let digest = checker::sha256_bytes(bytes);
    let pinned = manifest["fixtures"]
        .as_object()?
        .values()
        .filter_map(|entry| entry["files"][name].as_str())
        .collect::<Vec<_>>();
    (!pinned.is_empty() && pinned.iter().all(|value| *value == digest)).then_some(bytes)
}

struct Expected {
    stage: Stage,
    verdict: Verdict,
    checker_stages: &'static [CheckerStage],
    raw: Option<&'static str>,
    /// Text that the refusing stage must report, so an unrelated refusal cannot count.
    finding: Option<&'static str>,
}

const fn refused(stage: Stage, finding: &'static str) -> Expected {
    Expected {
        stage,
        verdict: Verdict::Refused,
        checker_stages: &[],
        raw: None,
        finding: Some(finding),
    }
}

const fn checker_refused(stages: &'static [CheckerStage]) -> Expected {
    Expected {
        stage: Stage::LogicalCheck,
        verdict: Verdict::Refused,
        checker_stages: stages,
        raw: None,
        finding: None,
    }
}

fn judge(evaluation: &Evaluation, expected: &Expected) -> (bool, String) {
    let Some(check) = evaluation.check(expected.stage) else {
        return (false, format!("The stage {:?} did not run", expected.stage));
    };
    let mut failures = Vec::new();
    if check.verdict != expected.verdict {
        failures.push(format!(
            "The stage {:?} gave {:?}, not {:?}",
            expected.stage, check.verdict, expected.verdict
        ));
    }
    if let Some(text) = expected.finding
        && !check.findings.iter().any(|finding| finding.contains(text))
    {
        failures.push(format!(
            "The stage {:?} did not report {text:?}",
            expected.stage
        ));
    }
    if !expected.checker_stages.is_empty() {
        match evaluation.run.as_ref().map(|run| &run.verdict) {
            Some(CheckerVerdict::Rejected { stage, .. })
                if expected.checker_stages.contains(stage) => {}
            other => failures.push(format!(
                "The checker verdict {other:?} is not a rejection at {:?}",
                expected.checker_stages
            )),
        }
    }
    if let Some(raw) = expected.raw {
        let observed = evaluation
            .run
            .as_ref()
            .map_or("not-run", |run| run.verdict.label());
        if observed != raw {
            failures.push(format!("The raw checker verdict is {observed}, not {raw}"));
        }
    }
    if admission(evaluation, true, false).0 == Admission::Accepted {
        failures.push("The control was accepted".into());
    }
    if failures.is_empty() {
        (true, check.detail.clone())
    } else {
        (false, failures.join(" "))
    }
}

fn record(
    name: &str,
    purpose: &str,
    expected: &Expected,
    evaluation: &Evaluation,
) -> (bool, Value) {
    let (passed, detail) = judge(evaluation, expected);
    let (class, first) = admission(evaluation, true, false);
    (
        passed,
        json!({
            "name": name,
            "purpose": purpose,
            "expected": {"stage": expected.stage, "verdict": expected.verdict,
                "checker_stages": expected.checker_stages, "raw_checker": expected.raw,
                "finding": expected.finding},
            "observed": {"admission": class, "first_stage": first,
                "refused_stages": evaluation.checks.iter().filter(|check| check.verdict == Verdict::Refused)
                    .map(|check| check.stage).collect::<Vec<_>>(),
                "stage_findings": evaluation.check(expected.stage).map(|check| check.findings.clone()),
                "checker": evaluation.run.as_ref().map(|run| run.summary())},
            "passed": passed,
            "detail": detail,
        }),
    )
}

fn missing(name: &str, purpose: &str, reason: &str) -> Value {
    json!({"name": name, "purpose": purpose, "passed": false, "constructed": false,
        "detail": format!("The control could not be constructed: {reason}")})
}

/// A control submission with changed bytes. Unchanged files keep their retained paths.
fn variant(
    session: &Session,
    base: &Material,
    name: &str,
    specification: Option<Vec<u8>>,
    proof: Option<Vec<u8>>,
) -> Result<Material> {
    let mut material = base.clone();
    if let Some(bytes) = specification {
        material.specification_path = write_file(
            session,
            &format!("controls/{name}/specification.mm0"),
            &bytes,
        )?;
        material.specification = bytes;
    }
    if let Some(bytes) = proof {
        material.proof_path = write_file(session, &format!("controls/{name}/proof.mmb"), &bytes)?;
    }
    Ok(material)
}

fn replace_statement(
    specification: &[u8],
    kind: spec::Kind,
    name: &str,
    replacement: &str,
) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(specification).ok()?;
    let statements = spec::statements(text).ok()?;
    let statement = statements
        .iter()
        .find(|statement| statement.kind == kind && statement.name.as_deref() == Some(name))?;
    let mut changed = text[..statement.span.start].to_owned();
    changed.push_str(replacement);
    changed.push_str(&text[statement.span.end..]);
    Some(changed.into_bytes())
}

fn statement_text(specification: &[u8], kind: spec::Kind, name: &str) -> Option<String> {
    let text = std::str::from_utf8(specification).ok()?;
    let statements = spec::statements(text).ok()?;
    statements
        .iter()
        .find(|statement| statement.kind == kind && statement.name.as_deref() == Some(name))
        .map(|statement| text[statement.span.clone()].to_owned())
}

fn first_endpoint(frozen: &Frozen) -> Option<(usize, &Obligation, spec::Statement)> {
    frozen
        .obligations
        .iter()
        .enumerate()
        .find(|(_, obligation)| obligation.role == Role::EndpointEquivalence)
        .and_then(|(index, obligation)| {
            spec::declaration(&obligation.declaration)
                .ok()
                .map(|statement| (index, obligation, statement))
        })
}

/// Replace one frozen obligation and the matching specification theorem together.
fn changed_obligation(
    material: &Material,
    index: usize,
    declaration: &str,
) -> Option<(Frozen, Vec<u8>)> {
    let original = spec::declaration(&material.frozen.obligations[index].declaration).ok()?;
    let name = original.name.clone()?;
    let specification = replace_statement(
        &material.specification,
        spec::Kind::Theorem,
        &name,
        declaration,
    )?;
    let mut frozen = material.frozen.clone();
    frozen.obligations[index].declaration = declaration.to_owned();
    Some((frozen, specification))
}

fn binder_text(statement: &spec::Statement) -> String {
    let names: Vec<String> = statement
        .binders
        .iter()
        .flat_map(|binder| binder.names.iter().map(|name| name.name.clone()))
        .collect();
    if names.is_empty() {
        String::new()
    } else {
        format!(" ({}: nat)", names.join(" "))
    }
}

fn decoded(
    material: &Material,
    name: &str,
) -> Option<(subject::Graph, subject::Graph, Vec<subject::Step>)> {
    let bytes = material.subjects.get(name)?;
    Some((
        subject::graph(&bytes.before).ok()?,
        subject::graph(&bytes.after).ok()?,
        subject::certificate(&bytes.certificate).ok()?,
    ))
}

fn with_subject(material: &Material, name: &str, bytes: SubjectBytes) -> Material {
    let mut changed = material.clone();
    changed.subjects.insert(name.to_owned(), bytes);
    changed
}

/// Run every required control against the presented submission and the fixtures.
pub(super) fn run(
    session: &mut Session,
    context: &Shared<'_>,
    material: &Material,
    main: &Evaluation,
) -> Result<Value> {
    let mut results = Vec::new();
    let mut passed_all = true;
    let mut push = |results: &mut Vec<Value>, passed: bool, value: Value| {
        passed_all &= passed;
        results.push(value);
    };
    let Ok(tools) = context.tools else {
        for name in REQUIRED {
            push(
                &mut results,
                false,
                missing(name, "", "the pinned checker closure did not authenticate"),
            );
        }
        return Ok(json!({"schema": 1, "required": REQUIRED, "passed": false, "results": results}));
    };
    let mut evaluate_control = |session: &mut Session,
                                results: &mut Vec<Value>,
                                name: &str,
                                purpose: &str,
                                expected: Expected,
                                control: Option<(Material, CheckerChoice)>|
     -> Result<()> {
        let Some((material, choice)) = control else {
            push(
                results,
                false,
                missing(name, purpose, "the submission lacks the required anchor"),
            );
            return Ok(());
        };
        let evaluation = evaluate(
            session,
            context,
            &material,
            choice,
            &format!("control-{name}"),
        )?;
        let (passed, value) = record(name, purpose, &expected, &evaluation);
        push(results, passed, value);
        Ok(())
    };
    let qualified = CheckerChoice::Qualified;
    let fixture_material = |session: &Session, name: &str, specification: &str, proof: &str| {
        let (Some(specification), Some(proof)) = (fixture(specification), fixture(proof)) else {
            return Ok(None);
        };
        variant(
            session,
            material,
            name,
            Some(specification.to_vec()),
            Some(proof.to_vec()),
        )
        .map(|material| Some((material, qualified)))
    };

    let control = fixture_material(session, "mmb-sorry", "sorry.mm0", "sorry.mmb")?;
    evaluate_control(
        session,
        &mut results,
        "mmb-sorry",
        "A proof stream with the MMB Sorry opcode must fail in the checker itself.",
        checker_refused(&[CheckerStage::Sorry]),
        control,
    )?;
    let control = fixture_material(session, "arbitrary-axiom", "oracle.mm0", "oracle.mmb")?;
    evaluate_control(
        session,
        &mut results,
        "arbitrary-axiom",
        "A valid derivation from a declared arbitrary-proposition axiom passes raw checking, and the assumption policy refuses it.",
        Expected {
            raw: Some("accepted"),
            ..refused(
                Stage::AssumptionPolicy,
                "concludes an arbitrary proposition",
            )
        },
        control,
    )?;
    let control = fixture_material(
        session,
        "arbitrary-axiom-named-sorry",
        "oracle-named-sorry.mm0",
        "oracle.mmb",
    )?;
    evaluate_control(
        session,
        &mut results,
        "arbitrary-axiom-named-sorry",
        "The same axiom named sorry passes raw checking, and the assumption policy still refuses it.",
        Expected {
            raw: Some("accepted"),
            ..refused(
                Stage::AssumptionPolicy,
                "The axiom sorry concludes an arbitrary proposition",
            )
        },
        control,
    )?;
    let control = fixture_material(
        session,
        "different-theorem",
        "different.mm0",
        "different.mmb",
    )?;
    evaluate_control(
        session,
        &mut results,
        "different-theorem",
        "A valid proof of another theorem against its own specification cannot satisfy the frozen inventory.",
        Expected {
            raw: Some("accepted"),
            ..refused(Stage::Obligations, "is missing")
        },
        control,
    )?;
    let control = match fixture("different.mmb") {
        Some(proof) => Some((
            variant(
                session,
                material,
                "different-proof-frozen-specification",
                None,
                Some(proof.to_vec()),
            )?,
            qualified,
        )),
        None => None,
    };
    evaluate_control(
        session,
        &mut results,
        "different-proof-frozen-specification",
        "A valid proof of another theorem fails against the frozen specification inside the parser-enabled checker.",
        checker_refused(&[
            CheckerStage::SpecificationMatch,
            CheckerStage::ProofOrSpecification,
        ]),
        control,
    )?;

    let mut extra = material.specification.clone();
    extra.extend_from_slice(b"\naxiom oracle_any (p: wff): $ p $;\n");
    let control = Some((
        variant(session, material, "extra-axiom", Some(extra), None)?,
        qualified,
    ));
    evaluate_control(
        session,
        &mut results,
        "extra-axiom",
        "An added arbitrary-proposition axiom cannot satisfy the frozen assumptions.",
        refused(
            Stage::AssumptionPolicy,
            "The axiom oracle_any concludes an arbitrary proposition",
        ),
        control,
    )?;
    let control = match replace_statement(
        &material.specification,
        spec::Kind::Axiom,
        "add0",
        "axiom add0 (a: nat): $ a + 0 = 0 $;",
    ) {
        Some(bytes) => Some((
            variant(
                session,
                material,
                "changed-axiom-formula",
                Some(bytes),
                None,
            )?,
            qualified,
        )),
        None => None,
    };
    evaluate_control(
        session,
        &mut results,
        "changed-axiom-formula",
        "A changed formula of an approved axiom is not an approved declaration.",
        refused(
            Stage::AssumptionPolicy,
            "The axiom add0 is not an approved declaration",
        ),
        control,
    )?;
    let control = match statement_text(&material.specification, spec::Kind::Axiom, "peano1")
        .and_then(|text| {
            text.strip_prefix("axiom peano1")
                .map(|rest| format!("axiom peano1_renamed{rest}"))
        })
        .and_then(|text| {
            replace_statement(&material.specification, spec::Kind::Axiom, "peano1", &text)
        }) {
        Some(bytes) => Some((
            variant(session, material, "renamed-axiom", Some(bytes), None)?,
            qualified,
        )),
        None => None,
    };
    evaluate_control(
        session,
        &mut results,
        "renamed-axiom",
        "The checker ignores axiom names, so raw checking accepts a renamed axiom. The exact declaration policy refuses it.",
        Expected {
            raw: Some("accepted"),
            ..refused(
                Stage::AssumptionPolicy,
                "The axiom peano1_renamed is not an approved declaration",
            )
        },
        control,
    )?;
    let names = &material.frozen.interpretation;
    let changed_definition = replace_statement(
        &material.specification,
        spec::Kind::Def,
        &names.add,
        &format!(
            "def {} (a b: nat): nat = $ (a * b) % {} $;",
            names.add, names.modulus
        ),
    );
    let control = match &changed_definition {
        Some(bytes) => Some((
            variant(
                session,
                material,
                "changed-definition",
                Some(bytes.clone()),
                None,
            )?,
            qualified,
        )),
        None => None,
    };
    evaluate_control(
        session,
        &mut results,
        "changed-definition",
        "A changed arithmetic definition cannot satisfy the frozen interpretation.",
        refused(Stage::Interpretation, "is not 64-bit wrapping +"),
        control,
    )?;
    let endpoint = first_endpoint(&material.frozen);
    let control = match &endpoint {
        Some((_, _, statement)) => match replace_statement(
            &material.specification,
            spec::Kind::Theorem,
            statement.name.as_deref().unwrap_or_default(),
            "",
        ) {
            Some(bytes) => Some((
                variant(session, material, "missing-obligation", Some(bytes), None)?,
                qualified,
            )),
            None => None,
        },
        None => None,
    };
    evaluate_control(
        session,
        &mut results,
        "missing-obligation",
        "A specification without a required theorem cannot satisfy the frozen inventory.",
        refused(Stage::Obligations, "is missing"),
        control,
    )?;
    let control = match &endpoint {
        Some((index, obligation, statement)) => {
            let weaker = material
                .frozen
                .obligations
                .iter()
                .filter(|other| other.role == Role::FoldFact && other.subject == obligation.subject)
                .find_map(|other| spec::declaration(&other.declaration).ok())
                .and_then(|fact| fact.conclusion().map(str::to_owned))
                .unwrap_or_else(|| "0 = 0".into());
            let declaration = format!(
                "theorem {}{}: $ {weaker} $;",
                statement.name.clone().unwrap_or_default(),
                binder_text(statement)
            );
            match changed_obligation(material, *index, &declaration) {
                Some((frozen, bytes)) => {
                    let mut changed =
                        variant(session, material, "weaker-postcondition", Some(bytes), None)?;
                    changed.frozen = frozen;
                    Some((changed, qualified))
                }
                None => None,
            }
        }
        None => None,
    };
    evaluate_control(
        session,
        &mut results,
        "weaker-postcondition",
        "A frozen endpoint obligation that states only a scalar fact does not state the subject claim.",
        refused(
            Stage::ClaimReconstruction,
            "does not state the subject claim",
        ),
        control,
    )?;
    let control = match &endpoint {
        Some((index, _, statement)) => {
            let variables: Vec<String> = statement
                .binders
                .iter()
                .flat_map(|binder| binder.names.iter().map(|name| name.name.clone()))
                .collect();
            let hypothesis = variables
                .first()
                .map_or("0 = 1".to_owned(), |name| format!("{name} = 0"));
            let declaration = format!(
                "theorem {}{} (h: $ {hypothesis} $): $ {} $;",
                statement.name.clone().unwrap_or_default(),
                binder_text(statement),
                statement.conclusion().unwrap_or_default()
            );
            match changed_obligation(material, *index, &declaration) {
                Some((frozen, bytes)) => {
                    let mut changed = variant(
                        session,
                        material,
                        "stronger-precondition",
                        Some(bytes),
                        None,
                    )?;
                    changed.frozen = frozen;
                    Some((changed, qualified))
                }
                None => None,
            }
        }
        None => None,
    };
    evaluate_control(
        session,
        &mut results,
        "stronger-precondition",
        "A frozen endpoint obligation with an added hypothesis does not state the subject claim.",
        refused(Stage::ClaimReconstruction, "stronger precondition"),
        control,
    )?;

    let subject_name = endpoint
        .as_ref()
        .and_then(|(_, obligation, _)| obligation.subject.clone())
        .unwrap_or_default();
    let graphs = decoded(material, &subject_name);
    // Each change returns replacement original and rewritten graphs for the endpoint subject.
    let subject_control = |change: &GraphChange| {
        let (before, after, steps) = graphs.as_ref()?;
        let mut bytes = material.subjects.get(&subject_name)?.clone();
        let (new_before, new_after) = change(before, after, steps)?;
        if let Some(graph) = new_before {
            bytes.before = subject::render(&graph).into_bytes();
        }
        if let Some(graph) = new_after {
            bytes.after = subject::render(&graph).into_bytes();
        }
        Some((with_subject(material, &subject_name, bytes), qualified))
    };
    let control =
        subject_control(&|_, after, _| Some((None, Some(mutate::reorder_outputs(after)?))));
    evaluate_control(
        session,
        &mut results,
        "reordered-outputs",
        "Swapped ordered outputs change the endpoint claim.",
        refused(
            Stage::ClaimReconstruction,
            "does not state the subject claim",
        ),
        control,
    )?;
    let control =
        subject_control(&|_, after, _| Some((None, Some(mutate::redirect_operand(after, None)?))));
    evaluate_control(
        session,
        &mut results,
        "unrelated-endpoint",
        "Another valid rewritten graph does not satisfy the frozen endpoint claim.",
        refused(
            Stage::ClaimReconstruction,
            "does not state the subject claim",
        ),
        control,
    )?;
    let control = subject_control(&|before, _, steps| {
        Some((
            Some(mutate::redirect_operand(
                before,
                steps.first().map(|step| step.node),
            )?),
            None,
        ))
    });
    evaluate_control(
        session,
        &mut results,
        "changed-shared-use",
        "A changed use of the folded node changes the original endpoint.",
        refused(
            Stage::ClaimReconstruction,
            "does not state the subject claim",
        ),
        control,
    )?;
    let control = subject_control(&|before, _, steps| {
        Some((Some(mutate::consumed_bits(before, steps)?), None))
    });
    evaluate_control(
        session,
        &mut results,
        "changed-consumed-bits",
        "Changed constant bits under the fold break the certified replay and the claim.",
        refused(
            Stage::ClaimReconstruction,
            "does not state the subject claim",
        ),
        control,
    )?;
    let control = subject_control(&|before, after, _| {
        Some((
            Some(mutate::stale_subject(before)?),
            Some(mutate::stale_subject(after)?),
        ))
    });
    evaluate_control(
        session,
        &mut results,
        "stale-subject",
        "A graph pair with a stale subject identity keeps its meaning, so only the exact subject bytes refuse it.",
        refused(Stage::SubjectIdentity, "differs from the frozen digest"),
        control,
    )?;

    let proof = std::fs::read(&material.proof_path)?;
    let control = Some((
        variant(
            session,
            material,
            "truncated-proof",
            None,
            Some(truncated(&proof)),
        )?,
        qualified,
    ));
    evaluate_control(
        session,
        &mut results,
        "truncated-proof",
        "A proof cut inside its proof stream cannot produce acceptance. The checker names the stage that refused it.",
        checker_refused(&[
            CheckerStage::MmbHeader,
            CheckerStage::MmbProof,
            CheckerStage::ProofOrSpecification,
        ]),
        control,
    )?;
    let mut malformed = proof.clone();
    for byte in malformed.iter_mut().take(16) {
        *byte = 0;
    }
    let control = Some((
        variant(session, material, "malformed-proof", None, Some(malformed))?,
        qualified,
    ));
    evaluate_control(
        session,
        &mut results,
        "malformed-proof",
        "A proof with a destroyed header fails in the checker header stage.",
        checker_refused(&[CheckerStage::MmbHeader]),
        control,
    )?;
    let control = match &changed_definition {
        Some(bytes) => Some((
            variant(
                session,
                material,
                "no-parser-checker",
                Some(bytes.clone()),
                None,
            )?,
            CheckerChoice::Negative,
        )),
        None => None,
    };
    evaluate_control(
        session,
        &mut results,
        "no-parser-checker",
        "The NO_PARSER build accepts the changed-definition specification, and its identity cannot satisfy the profile.",
        Expected {
            raw: Some("accepted"),
            ..refused(Stage::CheckerIdentity, "NO_PARSER")
        },
        control,
    )?;
    let mut settings = material.clone();
    settings.frozen.checker.defines = vec!["HIGHWATER".into()];
    evaluate_control(
        session,
        &mut results,
        "changed-checker-settings",
        "A diagnostic build option needs a separately qualified profile.",
        refused(Stage::CheckerProfile, "HIGHWATER"),
        Some((settings, qualified)),
    )?;

    // The resource controls check an accepted presented proof when one exists, and a fixture otherwise.
    let accepted = matches!(
        main.run.as_ref().map(|run| &run.verdict),
        Some(CheckerVerdict::Accepted)
    );
    let (specification, proof, input) = if accepted {
        (
            material.specification_path.clone(),
            material.proof_path.clone(),
            "presented",
        )
    } else {
        match (fixture("oracle.mm0"), fixture("oracle.mmb")) {
            (Some(specification), Some(proof)) => (
                write_file(
                    session,
                    "controls/resource/specification.mm0",
                    specification,
                )?,
                write_file(session, "controls/resource/proof.mmb", proof)?,
                "fixture",
            ),
            _ => {
                for name in ["exhausted-address-space", "exhausted-wall-clock"] {
                    push(
                        &mut results,
                        false,
                        missing(name, "", "the oracle fixture changed"),
                    );
                }
                return Ok(
                    json!({"schema": 1, "required": REQUIRED, "passed": false, "results": results}),
                );
            }
        }
    };
    for (name, purpose, limits, blocked, deadline, expected) in [
        (
            "exhausted-address-space",
            "An address-space limit below the checker arrays stops the run without acceptance.",
            checker::Limits {
                address_space_bytes: EXHAUSTED_ADDRESS_SPACE,
                ..context.pins.limits
            },
            false,
            None,
            "resource-exhausted",
        ),
        (
            "exhausted-wall-clock",
            "A specification stream that never ends reaches the wall-clock limit without acceptance.",
            context.pins.limits,
            true,
            Some(EXHAUSTED_WALL_CLOCK),
            "timeout",
        ),
    ] {
        let run = checker::run(
            session,
            checker::Run {
                label: &format!("control-{name}"),
                program: &tools.checker,
                time: &tools.time,
                specification: &specification,
                proof: &proof,
                limits,
                reduced_limits: !blocked,
                blocked_input: blocked,
                deadline,
            },
        )?;
        let passed = run.verdict.label() == expected;
        push(
            &mut results,
            passed,
            json!({"name": name, "purpose": purpose, "input": input,
            "expected": {"checker_verdict": expected}, "observed": {"checker": run.summary()},
            "passed": passed,
            "detail": if passed { "The run stopped without acceptance.".to_owned() }
                else { format!("The run gave {}, not {expected}", run.verdict.label()) }}),
        );
    }
    for result in &mut results {
        let derived = {
            let name = result["name"].as_str().unwrap_or_default();
            !FIXTURE_CONTROLS.contains(&name) && result["input"] != "fixture"
        };
        result["derived_from_submission"] = Value::Bool(derived);
    }
    let names: Vec<&str> = results
        .iter()
        .filter_map(|result| result["name"].as_str())
        .collect();
    let complete =
        REQUIRED.iter().all(|name| names.contains(name)) && names.len() == REQUIRED.len();
    let held = results
        .iter()
        .filter(|result| result["passed"] == true)
        .count();
    Ok(
        json!({"schema": 1, "required": REQUIRED, "complete": complete,
        "passed": passed_all && complete, "held": held, "failed": results.len() - held,
        "presented_proof_checked": accepted,
        "scope": "Controls derived from the submission need a submission whose proof checks. A refused submission stays refused whatever these controls show.",
        "results": results}),
    )
}

fn little_endian(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .rev()
        .fold(0, |value, byte| (value << 8) | usize::from(*byte))
}

/// The offset of the `CMD_END` byte that ends the MMB statement stream.
///
/// The header holds `p_proof` at offset 24. Each statement starts with a command byte whose
/// two high bits give the width of its data field, and that data is the offset of the next
/// statement, as in the pinned `verify` loop.
pub(super) fn stream_end(proof: &[u8]) -> Option<usize> {
    let mut position = little_endian(proof.get(24..28)?);
    loop {
        let command = *proof.get(position)?;
        if command == 0 {
            return Some(position);
        }
        let width = [0, 1, 2, 4][usize::from(command >> 6)];
        let data = little_endian(proof.get(position + 1..position + 1 + width)?);
        if data == 0 {
            return None;
        }
        position = position.checked_add(data)?;
    }
}

/// Cut a proof halfway through its statement stream.
///
/// Debugging names and the index can follow the stream. A cut there can leave a valid
/// proof, so the cut falls inside the statements themselves.
pub(super) fn truncated(proof: &[u8]) -> Vec<u8> {
    let start = proof.get(24..28).map(little_endian);
    let cut = match (start, stream_end(proof)) {
        (Some(start), Some(end)) if start < end => start + (end - start) / 2,
        _ => proof.len() / 2,
    };
    proof[..cut].to_vec()
}
