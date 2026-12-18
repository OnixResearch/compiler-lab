//! Rust counterparts of Noble live-update scenarios, with their declared expectations.
//!
//! Every declared value comes from the fixture's stated arithmetic or from the frozen Relax
//! profile. None comes from a Relax run.

use super::{LiveRun, Selection};
use crate::validation::relax::host::Admission;
use serde_json::{Value, json};

/// What one check reads from a live run.
pub(crate) enum Target {
    /// One field of the first program line of `kind` in a run.
    Field {
        segment: usize,
        kind: &'static str,
        field: &'static str,
    },
    Rung {
        edit: usize,
    },
    Installed {
        edit: usize,
    },
    Codes {
        edit: usize,
    },
    NoteContains {
        edit: usize,
        text: &'static str,
    },
    Rollback {
        edit: usize,
    },
    Effects {
        segment: usize,
    },
    CrashContains {
        segment: usize,
        text: &'static str,
    },
    Segments,
    AllPassed,
    Process,
    EffectSequence,
    Unparsed,
}

pub(crate) enum Claim {
    Equals(Value),
    OneOf(Vec<Value>),
}

pub(crate) struct Check {
    pub(crate) id: &'static str,
    pub(crate) origin: &'static str,
    pub(crate) reference: &'static str,
    pub(crate) text: &'static str,
    pub(crate) target: Target,
    pub(crate) claim: Claim,
    pub(crate) mismatch_class: &'static str,
    pub(crate) mapping: &'static str,
    pub(crate) violation: Option<&'static str>,
}

/// The relation of one dimension, its observation, and the expectations that support it.
pub(crate) type Related = (&'static str, Value, Vec<&'static str>);

pub(crate) struct Scenario {
    pub(crate) name: &'static str,
    pub(crate) case_id: &'static str,
    pub(crate) files: &'static [(&'static str, &'static str)],
    pub(crate) admission_sensitive: bool,
    pub(crate) faithful_mapping: &'static str,
    pub(crate) unsupported_dimensions: &'static [&'static str],
    pub(crate) checks: fn(Admission) -> Vec<Check>,
    pub(crate) selections: fn(&LiveRun) -> Vec<Selection>,
    pub(crate) relate: fn(&str, &LiveRun, Admission) -> Related,
    /// The declared behavior of version `index` in a fresh run on its own.
    pub(crate) reference: fn(usize) -> Value,
}

/// Noble scenarios without a faithful Relax counterpart here, and why.
pub(crate) const NOT_RUN: &[(&str, &str)] = &[(
    "noble-live-update/ownership-duplicates-and-modules",
    "Noble's saved owners are host owner tokens with release orders. Retained Relax code has no per-value owner, so this lane maps no Relax counterpart and runs nothing for this scenario.",
)];

const DRIVER: &str = "A Noble root invocation maps to one test-function invocation; a Noble publication maps to one Relax edit step.";

#[allow(clippy::too_many_arguments)]
fn check(
    id: &'static str,
    origin: &'static str,
    reference: &'static str,
    text: &'static str,
    target: Target,
    declared: Value,
    mismatch_class: &'static str,
    violation: Option<&'static str>,
) -> Check {
    Check {
        id,
        origin,
        reference,
        text,
        target,
        claim: Claim::Equals(declared),
        mismatch_class,
        mapping: DRIVER,
        violation,
    }
}

fn one_of(
    id: &'static str,
    reference: &'static str,
    text: &'static str,
    target: Target,
    values: &[&str],
    violation: Option<&'static str>,
) -> Check {
    Check {
        id,
        origin: "relax-profile",
        reference,
        text,
        target,
        claim: Claim::OneOf(values.iter().map(|value| json!(value)).collect()),
        mismatch_class: "contract-violation",
        mapping: DRIVER,
        violation,
    }
}

/// The checks that every scenario shares: run count, verdicts, one process, strict output.
fn common(prefix: &'static [&'static str; 4], runs: usize, passed: Vec<bool>) -> Vec<Check> {
    vec![
        check(
            prefix[0],
            "driver",
            "libs/relax/compiler/src/live.rs:1-3",
            "The driver runs the test twice before the first edit, once after each edit step, and once more after a rollback.",
            Target::Segments,
            json!(runs),
            "runtime-failure",
            Some("runtime-failure"),
        ),
        check(
            prefix[1],
            "fixture",
            "the scenario's version comments",
            "Each run's test verdict follows the fixture: only a run of a deliberately panicking version fails.",
            Target::AllPassed,
            json!(passed),
            "runtime-failure",
            Some("runtime-failure"),
        ),
        check(
            prefix[2],
            "driver",
            "compiler-lab issue 190, session identity",
            "Every run reports the driver's session token from one process image and one process id under Relax's standard library, so each edit patched the running process.",
            Target::Process,
            json!({"samples": runs, "driver_session": true, "images": 1, "pids": 1, "backends": ["relax"]}),
            "contract-violation",
            Some("not-hot-patched"),
        ),
        check(
            prefix[3],
            "driver",
            "the strict output rule",
            "Every output line has a known form.",
            Target::Unparsed,
            json!(0),
            "runtime-failure",
            Some("malformed-output"),
        ),
    ]
}

pub(crate) fn all() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "held-root-and-new-root",
            case_id: "noble-live-update/held-root-and-new-root",
            files: &[
                ("v0.rs", include_str!("held_root/v0.rs")),
                ("v1.rs", include_str!("held_root/v1.rs")),
            ],
            admission_sensitive: false,
            faithful_mapping: "Noble's held root maps to a root_a call parked on a thread across the edit, its nested replacement to the edit of leaf_b, and the new root to a fresh root_a call after the edit. The transitive chain root_t -> mid_c -> leaf_d maps to Noble's transitive dispatch. Relax has no root-scoped map, so selected versions are compared, not maps or epochs.",
            unsupported_dimensions: &[
                "root-scoped-version-pin: Relax declares per-call selection.",
                "stale compare-and-set, omission and retention-budget controls: Relax has no publication compare-and-set or retention budget.",
            ],
            checks: held_root_checks,
            selections: held_root_selections,
            relate: held_root_relate,
            reference: held_root_reference,
        },
        Scenario {
            name: "saved-callables-and-retention",
            case_id: "noble-live-update/saved-program-and-package-retention",
            files: &[
                ("v0.rs", include_str!("saved_callables/v0.rs")),
                ("v1.rs", include_str!("saved_callables/v1.rs")),
                ("v2.rs", include_str!("saved_callables/v2.rs")),
                ("v3.rs", include_str!("saved_callables/v3.rs")),
            ],
            admission_sensitive: false,
            faithful_mapping: "A saved Noble Program maps to a stored boxed closure and to a stored fn pointer, both saved in the first run. Replacements map to edits of leaf and make. Retention maps to calls of the stored values after later edits. Relax declares no retention quota, so Noble's quota boundary has no counterpart.",
            unsupported_dimensions: &[
                "retention-quota: Relax declares no bound on retained code.",
                "package retirement order and saved-owner tokens: Relax has no per-value owner.",
            ],
            checks: saved_checks,
            selections: saved_selections,
            relate: saved_relate,
            reference: saved_reference,
        },
        Scenario {
            name: "effect-prefix-and-rollback",
            case_id: "noble-live-update/relocation-and-effect-prefix",
            files: &[
                ("v0.rs", include_str!("effect_prefix/v0.rs")),
                ("v1.rs", include_str!("effect_prefix/v1.rs")),
                ("v2.rs", include_str!("effect_prefix/v2.rs")),
            ],
            admission_sensitive: false,
            faithful_mapping: "Noble's abnormal effect prefix maps to the effect lines that the panicking version printed before its panic. Noble's abnormal root exit maps to Relax's rollback of the patch group and its rerun. Event relocation has no Relax counterpart.",
            unsupported_dimensions: &[
                "event-relocation: Relax has no counterpart of Noble's relocation witness.",
                "effect owner: Noble performs an effect for the checked target slot; a Relax effect belongs to the code that ran, so no owner correspondence is claimed.",
            ],
            checks: effect_checks,
            selections: effect_selections,
            relate: effect_relate,
            reference: effect_reference,
        },
        Scenario {
            name: "typed-admission",
            case_id: "noble-live-update/typed-cases-and-bounds",
            files: &[
                ("v0.rs", include_str!("typed_admission/v0.rs")),
                ("v1.rs", include_str!("typed_admission/v1.rs")),
                ("v2.rs", include_str!("typed_admission/v2.rs")),
                ("v3.rs", include_str!("typed_admission/v3.rs")),
                ("v4.rs", include_str!("typed_admission/v4.rs")),
                ("v5.rs", include_str!("typed_admission/v5.rs")),
            ],
            admission_sensitive: true,
            faithful_mapping: "Noble's negative admission families map to edits that the pinned rustc rejects: a type error, a signature change without its caller, and a borrow error. Noble's incompatible schema maps to a layout change of a struct that a thread-local holds. The admission of each candidate is compared by whether its body ran, not by message text.",
            unsupported_dimensions: &[
                "generated typed cases and declared host bounds: the Relax lane runs one fixed sequence.",
                "effect ceilings and nominal resource schemas: Rust has no direct counterpart.",
            ],
            checks: typed_checks,
            selections: typed_selections,
            relate: typed_relate,
            reference: typed_reference,
        },
    ]
}

fn field(segment: usize, kind: &'static str, field: &'static str) -> Target {
    Target::Field {
        segment,
        kind,
        field,
    }
}

fn held_root_checks(_: Admission) -> Vec<Check> {
    let fixture = "src/validation/relax_live/held_root/v0.rs:1-8";
    let mut checks = vec![
        check(
            "held-root.first-root",
            "fixture",
            fixture,
            "A fresh root of version 0 selects leaf_b version 0 twice: 1_000_000 + 100 * 1000 + 101.",
            field(0, "held-root", "fresh"),
            json!("1100101"),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "held-root.first-transitive",
            "fixture",
            fixture,
            "The transitive root of version 0 reaches leaf_d version 0: 7 * 10 + 1.",
            field(0, "held-root", "transitive"),
            json!("71"),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "held-root.held-before-edit",
            "fixture",
            fixture,
            "A root held and released before any edit selects version 0 throughout.",
            field(1, "held-root", "held"),
            json!("1100101"),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "held-root.edit-outcome",
            "relax-profile",
            "dimensions.update_group_atomicity",
            "The body edit of leaf_b and leaf_d applies as one patch.",
            Target::Rung { edit: 1 },
            json!("patch"),
            "unexpected-refusal",
            None,
        ),
        check(
            "held-root.edit-installs-changed-bodies",
            "relax-profile",
            "libs/relax/compiler/src/live.rs:1-3",
            "Only the two changed functions recompile and swap their slots.",
            Target::Installed { edit: 1 },
            json!(["live::leaf_b", "live::leaf_d"]),
            "contract-violation",
            None,
        ),
        check(
            "held-root.held-across-edit",
            "relax-profile",
            "dimensions.version_selection_boundary; dimensions.active_frames",
            "The held root finishes in root_a's old code, and its second leaf_b call selects the new slot code: 1_000_000 + 100 * 1000 + 201.",
            field(2, "held-root", "held"),
            json!("1100201"),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "held-root.new-root-after-edit",
            "relax-profile",
            "dimensions.version_selection_boundary",
            "A root started after the edit selects leaf_b version 1 twice: 1_000_000 + 200 * 1000 + 201.",
            field(2, "held-root", "fresh"),
            json!("1200201"),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "held-root.transitive-after-edit",
            "relax-profile",
            "dimensions.version_selection_boundary",
            "A transitive root after the edit reaches leaf_d version 1 through the unchanged mid_c: 8 * 10 + 1. Code that inlined leaf_d recompiles with the edit.",
            field(2, "held-root", "transitive"),
            json!("81"),
            "contract-violation",
            Some("stale-code"),
        ),
    ];
    checks.extend(common(
        &[
            "held-root.runs",
            "held-root.verdicts",
            "held-root.same-process",
            "held-root.strict-output",
        ],
        3,
        vec![true; 3],
    ));
    checks
}

/// Decode root_a's result: A's version digit, then leaf_b's two selections.
fn decode_root(value: &str) -> Option<[&'static str; 3]> {
    let value: u64 = value.parse().ok()?;
    let leaf = |selection: u64| match selection {
        100..=101 => Some("v0"),
        200..=201 => Some("v1"),
        _ => None,
    };
    if value / 1_000_000 != 1 {
        return None;
    }
    Some(["v0", leaf(value / 1000 % 1000)?, leaf(value % 1000)?])
}

fn held_root_selections(run: &LiveRun) -> Vec<Selection> {
    let mut selections = Vec::new();
    for segment in &run.segments {
        for line in segment.lines.iter().filter(|line| line.kind == "held-root") {
            for (subject, key) in [("held root", "held"), ("new root", "fresh")] {
                let Some(versions) = line.fields.get(key).and_then(|value| decode_root(value))
                else {
                    continue;
                };
                for (function, version) in ["root_a", "leaf_b call 0", "leaf_b call 1"]
                    .into_iter()
                    .zip(versions)
                {
                    selections.push(Selection {
                        segment: segment.index,
                        subject: subject.into(),
                        function: function.into(),
                        version: version.into(),
                    });
                }
            }
            let transitive = match line.fields.get("transitive").map(String::as_str) {
                Some("71") => "v0",
                Some("81") => "v1",
                _ => "unknown",
            };
            selections.push(Selection {
                segment: segment.index,
                subject: "transitive root".into(),
                function: "leaf_d".into(),
                version: transitive.into(),
            });
        }
    }
    selections
}

fn held_root_relate(dimension: &str, run: &LiveRun, _: Admission) -> Related {
    let held: Vec<String> = held_root_selections(run)
        .into_iter()
        .filter(|selection| selection.segment == 2 && selection.subject == "held root")
        .map(|selection| format!("{}={}", selection.function, selection.version))
        .collect();
    let observed = json!({"held_root_after_edit": held});
    let mixed = held == ["root_a=v0", "leaf_b call 0=v0", "leaf_b call 1=v1"];
    let pinned = held == ["root_a=v0", "leaf_b call 0=v0", "leaf_b call 1=v0"];
    match dimension {
        "version-selection-boundary" | "held-root-mixing" if mixed => (
            "intentional-semantic-difference",
            observed,
            vec!["held-root.held-across-edit"],
        ),
        "version-selection-boundary" | "held-root-mixing" if pinned => (
            "correspondence",
            observed,
            vec!["held-root.held-across-edit"],
        ),
        _ => ("unsupported", observed, Vec::new()),
    }
}

fn held_root_reference(index: usize) -> Value {
    let (fresh, transitive) = if index == 0 {
        ("1100101", "71")
    } else {
        ("1200201", "81")
    };
    json!({"passed": true, "lines": [{"kind": "held-root", "fields": {"held": "none", "fresh": fresh, "transitive": transitive}}]})
}

fn saved_checks(_: Admission) -> Vec<Check> {
    let fixture = "src/validation/relax_live/saved_callables/v0.rs:1-8";
    let line = |segment, name| field(segment, "saved-callables", name);
    let mut checks = vec![
        check(
            "saved.first-run",
            "fixture",
            fixture,
            "Version 0: leaf(5) = 1005 and the closure gives 5 * 3 + 1.",
            Target::Field {
                segment: 0,
                kind: "saved-callables",
                field: "saved_closure",
            },
            json!("16"),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "saved.edit-1-outcome",
            "relax-profile",
            "dimensions.update_group_atomicity",
            "The body edits of leaf and make apply as one patch.",
            Target::Installed { edit: 1 },
            json!(["live::leaf", "live::make"]),
            "unexpected-refusal",
            None,
        ),
        check(
            "saved.direct-after-edit-1",
            "relax-profile",
            "dimensions.version_selection_boundary",
            "A direct call after the edit runs leaf version 1: 5 + 2000.",
            line(2, "direct"),
            json!("2005"),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "saved.closure-follows-same-captures",
            "relax-profile",
            "dimensions.saved_callable_values",
            "The stored closure keeps its captures, so it runs the edited body: 5 * 3 + 2.",
            line(2, "saved_closure"),
            json!("17"),
            "contract-violation",
            Some("wrong-version"),
        ),
        one_of(
            "saved.fn-pointer-after-edit-1",
            "dimensions.saved_callable_values; dimensions.reclamation",
            "The profile states no selection rule for a stored fn pointer. It must call a retained version of leaf and must not trap.",
            line(2, "saved_fn"),
            &["1005", "2005"],
            Some("premature-retirement"),
        ),
        check(
            "saved.edit-2-outcome",
            "relax-profile",
            "dimensions.saved_callable_values",
            "The capture change of make applies as a patch and reports that stored closure values keep their old code.",
            Target::NoteContains {
                edit: 2,
                text: "keep its old code",
            },
            json!(true),
            "contract-violation",
            None,
        ),
        check(
            "saved.closure-keeps-old-code",
            "relax-profile",
            "dimensions.saved_callable_values",
            "After the capture change the stored closure keeps version 1 code, 5 * 3 + 2.",
            line(3, "saved_closure"),
            json!("17"),
            "contract-violation",
            Some("premature-retirement"),
        ),
        check(
            "saved.fresh-closure-after-edit-2",
            "relax-profile",
            "dimensions.saved_callable_values",
            "A fresh closure after the capture change runs version 2: 5 * 3 + 4.",
            line(3, "fresh_closure"),
            json!("19"),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "saved.retained-after-later-edit",
            "relax-profile",
            "dimensions.reclamation",
            "A later unrelated edit leaves the stored closure's retained version 1 code callable: 17.",
            line(4, "saved_closure"),
            json!("17"),
            "contract-violation",
            Some("premature-retirement"),
        ),
        check(
            "saved.direct-after-edit-3",
            "relax-profile",
            "dimensions.version_selection_boundary",
            "A direct call after the third edit runs leaf version 3: 5 + 3000.",
            line(4, "direct"),
            json!("3005"),
            "contract-violation",
            Some("wrong-version"),
        ),
        one_of(
            "saved.fn-pointer-after-edit-3",
            "dimensions.saved_callable_values; dimensions.reclamation",
            "The stored fn pointer calls a retained version of leaf and does not trap.",
            line(4, "saved_fn"),
            &["1005", "2005", "3005"],
            Some("premature-retirement"),
        ),
    ];
    checks.extend(common(
        &[
            "saved.runs",
            "saved.verdicts",
            "saved.same-process",
            "saved.strict-output",
        ],
        5,
        vec![true; 5],
    ));
    checks
}

fn saved_version(field: &str, value: &str) -> &'static str {
    match (field, value) {
        ("saved_fn" | "direct", "1005") | ("saved_closure" | "fresh_closure", "16") => "v0",
        ("saved_fn" | "direct", "2005") | ("saved_closure" | "fresh_closure", "17") => "v1",
        ("saved_closure" | "fresh_closure", "19") => "v2",
        ("saved_fn" | "direct", "3005") => "v3",
        _ => "unknown",
    }
}

fn saved_selections(run: &LiveRun) -> Vec<Selection> {
    let mut selections = Vec::new();
    for segment in &run.segments {
        for line in segment
            .lines
            .iter()
            .filter(|line| line.kind == "saved-callables")
        {
            for (key, subject, function) in [
                ("saved_fn", "stored fn pointer", "leaf"),
                ("direct", "direct call", "leaf"),
                ("saved_closure", "stored closure", "make closure"),
                ("fresh_closure", "fresh closure", "make closure"),
            ] {
                if let Some(value) = line.fields.get(key) {
                    selections.push(Selection {
                        segment: segment.index,
                        subject: subject.into(),
                        function: function.into(),
                        version: saved_version(key, value).into(),
                    });
                }
            }
        }
    }
    selections
}

fn saved_relate(dimension: &str, run: &LiveRun, _: Admission) -> Related {
    let selections = saved_selections(run);
    let stored: Vec<String> = selections
        .iter()
        .filter(|selection| selection.subject == "stored closure")
        .map(|selection| format!("run {}={}", selection.segment, selection.version))
        .collect();
    let pointer: Vec<String> = selections
        .iter()
        .filter(|selection| selection.subject == "stored fn pointer")
        .map(|selection| format!("run {}={}", selection.segment, selection.version))
        .collect();
    let observed = json!({"stored_closure": stored, "stored_fn_pointer": pointer});
    let retained = selections.iter().any(|selection| {
        selection.segment == 4 && selection.subject == "stored closure" && selection.version == "v1"
    });
    match dimension {
        "retention-unit" if retained => (
            "intentional-semantic-difference",
            observed,
            vec![
                "saved.closure-keeps-old-code",
                "saved.retained-after-later-edit",
            ],
        ),
        _ => ("unsupported", observed, Vec::new()),
    }
}

fn saved_reference(index: usize) -> Value {
    let (pointer, closure) = match index {
        0 => ("1005", "16"),
        1 => ("2005", "17"),
        2 => ("2005", "19"),
        _ => ("3005", "19"),
    };
    json!({"passed": true, "lines": [{"kind": "saved-callables", "fields": {"saved_fn": pointer, "direct": pointer, "saved_closure": closure, "fresh_closure": closure}}]})
}

fn effect_checks(_: Admission) -> Vec<Check> {
    let fixture = "src/validation/relax_live/effect_prefix/v0.rs:1-8";
    let mut checks = vec![
        check(
            "effect.first-run",
            "fixture",
            fixture,
            "Version 0 prints its two effects, then 10 + 1.",
            Target::Effects { segment: 0 },
            json!(["0:a:0", "1:b:0"]),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "effect.edit-1-outcome",
            "relax-profile",
            "dimensions.update_group_atomicity",
            "The edit of step_a and step_b installs one patch group.",
            Target::Installed { edit: 1 },
            json!(["live::step_a", "live::step_b"]),
            "unexpected-refusal",
            None,
        ),
        check(
            "effect.abnormal-prefix",
            "fixture",
            "src/validation/relax_live/effect_prefix/v1.rs:1-8",
            "Version 1 performs both effects before step_b panics.",
            Target::Effects { segment: 2 },
            json!(["4:a:1", "5:b:1"]),
            "contract-violation",
            Some("erased-effect"),
        ),
        check(
            "effect.panic",
            "fixture",
            "src/validation/relax_live/effect_prefix/v1.rs:1-8",
            "The run of version 1 panics with an out-of-bounds index.",
            Target::CrashContains {
                segment: 2,
                text: "index out of bounds",
            },
            json!(true),
            "runtime-failure",
            None,
        ),
        check(
            "effect.group-rollback",
            "relax-profile",
            "dimensions.update_group_atomicity; dimensions.abnormal_exit",
            "The rollback removes the whole patch group: both step_a and step_b.",
            Target::Rollback { edit: 1 },
            json!(["live::step_a", "live::step_b"]),
            "contract-violation",
            Some("partial-rollback"),
        ),
        check(
            "effect.rerun-after-rollback",
            "relax-profile",
            "dimensions.abnormal_exit",
            "The rerun selects version 0 of both steps again.",
            Target::Effects { segment: 3 },
            json!(["6:a:0", "7:b:0"]),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "effect.no-effect-erased",
            "relax-profile",
            "dimensions.abnormal_exit",
            "A rollback restores code, not effects or state: the effect counter runs from 0 to 9 without a gap or reset.",
            Target::EffectSequence,
            json!([0, 1, 2, 3, 4, 5, 6, 7, 8, 9]),
            "contract-violation",
            Some("erased-effect"),
        ),
        check(
            "effect.edit-against-running-version",
            "relax-profile",
            "libs/relax/compiler/tests/live/rollback_then_edit/v0.rs:1-5",
            "The next edit applies against the running version: step_a stays version 0 and step_b becomes version 2.",
            Target::Effects { segment: 4 },
            json!(["8:a:0", "9:b:2"]),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "effect.result-after-edit-2",
            "fixture",
            "src/validation/relax_live/effect_prefix/v2.rs:1-8",
            "The final run returns 10 + 3.",
            field(4, "effect-prefix", "result"),
            json!("13"),
            "contract-violation",
            Some("wrong-version"),
        ),
    ];
    checks.extend(common(
        &[
            "effect.runs",
            "effect.verdicts",
            "effect.same-process",
            "effect.strict-output",
        ],
        5,
        vec![true, true, false, true, true],
    ));
    checks
}

fn effect_selections(run: &LiveRun) -> Vec<Selection> {
    run.segments
        .iter()
        .flat_map(|segment| {
            segment
                .lines
                .iter()
                .filter(|line| line.kind == "effect")
                .map(|line| Selection {
                    segment: segment.index,
                    subject: format!(
                        "effect {}",
                        line.fields.get("sequence").map_or("?", String::as_str)
                    ),
                    function: format!(
                        "step_{}",
                        line.fields.get("step").map_or("?", String::as_str)
                    ),
                    version: format!(
                        "v{}",
                        line.fields.get("version").map_or("?", String::as_str)
                    ),
                })
        })
        .collect()
}

fn effect_relate(dimension: &str, run: &LiveRun, _: Admission) -> Related {
    let abnormal: Vec<String> = run
        .segments
        .iter()
        .filter(|segment| segment.passed == Some(false))
        .flat_map(|segment| segment.lines.iter())
        .filter(|line| line.kind == "effect")
        .map(super::effect_label)
        .collect();
    let observed = json!({"abnormal_effects": abnormal});
    match dimension {
        // Noble's rule: no correspondence without a justified mapping of the effect owner.
        "effect-performed-for" => ("unsupported", observed, vec!["effect.abnormal-prefix"]),
        _ => ("unsupported", observed, Vec::new()),
    }
}

fn effect_reference(index: usize) -> Value {
    match index {
        0 => json!({"passed": true, "lines": [
            {"kind": "effect", "fields": {"sequence": "0", "step": "a", "version": "0"}},
            {"kind": "effect", "fields": {"sequence": "1", "step": "b", "version": "0"}},
            {"kind": "effect-prefix", "fields": {"result": "11"}}]}),
        1 => json!({"passed": false, "lines": [
            {"kind": "effect", "fields": {"sequence": "0", "step": "a", "version": "1"}},
            {"kind": "effect", "fields": {"sequence": "1", "step": "b", "version": "1"}}]}),
        _ => json!({"passed": true, "lines": [
            {"kind": "effect", "fields": {"sequence": "0", "step": "a", "version": "0"}},
            {"kind": "effect", "fields": {"sequence": "1", "step": "b", "version": "2"}},
            {"kind": "effect-prefix", "fields": {"result": "13"}}]}),
    }
}

/// The `value` field that each version's own body prints, if it ever runs.
pub(crate) fn typed_version_values(version: &str) -> &'static [&'static str] {
    match version {
        "v0" => &["11"],
        "v1" => &["12"],
        "v3" => &["13"],
        "v4" => &["14", "15"],
        "v5" => &["16"],
        _ => &[],
    }
}

fn typed_checks(admission: Admission) -> Vec<Check> {
    let value = |segment| field(segment, "typed-admission", "value");
    let mut checks = vec![
        check(
            "typed.first-run",
            "fixture",
            "src/validation/relax_live/typed_admission/v0.rs:1-7",
            "Version 0 prints value 11.",
            value(0),
            json!("11"),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "typed.type-error-refused",
            "relax-profile",
            "dimensions.incompatible_layout_behavior; libs/relax/compiler/tests/live/item_refuse/v0.rs:1-4",
            "The type error of version 1 refuses the edit whole.",
            Target::Rung { edit: 1 },
            json!("refuse"),
            "contract-violation",
            Some("admitted-invalid-edit"),
        ),
        check(
            "typed.type-error-reason",
            "rust-reference",
            "the pinned rustc rejects version 1 with E0308",
            "Relax names the same type error as the rustc reference.",
            Target::Codes { edit: 1 },
            json!(["E0308"]),
            "contract-violation",
            None,
        ),
        check(
            "typed.old-version-after-type-error",
            "relax-profile",
            "dimensions.incompatible_layout_behavior",
            "After the refusal, version 0 keeps running.",
            value(2),
            json!("11"),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "typed.signature-change-refused",
            "relax-profile",
            "dimensions.incompatible_layout_behavior; libs/relax/compiler/tests/live/sig_change/v0.rs:1-4",
            "A signature change without its caller is refused with the caller's error, E0061.",
            Target::Codes { edit: 2 },
            json!(["E0061"]),
            "contract-violation",
            Some("admitted-invalid-edit"),
        ),
        check(
            "typed.old-version-after-signature-change",
            "relax-profile",
            "dimensions.incompatible_layout_behavior",
            "After the refusal, version 0 keeps running.",
            value(3),
            json!("11"),
            "contract-violation",
            Some("wrong-version"),
        ),
        check(
            "typed.layout-change-restart",
            "relax-profile",
            "dimensions.incompatible_layout_behavior; libs/relax/compiler/tests/live/pattern_refuse_restart/v0.rs:1-7",
            "A layout change of the struct that a thread-local holds needs a restart.",
            Target::Rung { edit: 3 },
            json!("restart"),
            "contract-violation",
            Some("admitted-invalid-edit"),
        ),
        check(
            "typed.old-version-after-layout-change",
            "relax-profile",
            "dimensions.incompatible_layout_behavior",
            "The live driver does not restart, so version 0 keeps running.",
            value(4),
            json!("11"),
            "contract-violation",
            Some("wrong-version"),
        ),
    ];
    match admission {
        Admission::Default => {
            checks.push(check(
                "typed.borrow-error-default",
                "relax-profile",
                "dimensions.admission (default: lazy-borrow-check)",
                "Without check-first the borrow-invalid version 4 installs as a patch.",
                Target::Rung { edit: 4 },
                json!("patch"),
                "unexpected-refusal",
                None,
            ));
            checks.push(one_of(
                "typed.borrow-error-runs-default",
                "dimensions.admission (default: lazy-borrow-check)",
                "Without check-first the borrow-invalid body can run before its verdict, and its value is 14 or 15.",
                value(5),
                &["14", "15"],
                Some("wrong-version"),
            ));
        }
        Admission::CheckFirst => {
            checks.push(check(
                "typed.borrow-error-check-first",
                "relax-profile",
                "dimensions.admission (check-first: borrow-check-before-install)",
                "With check-first the borrow checker refuses version 4 with E0506.",
                Target::Codes { edit: 4 },
                json!(["E0506"]),
                "contract-violation",
                Some("admitted-invalid-edit"),
            ));
            checks.push(check(
                "typed.old-version-after-borrow-error",
                "relax-profile",
                "dimensions.admission (check-first: borrow-check-before-install)",
                "After the refusal, version 0 keeps running.",
                value(5),
                json!("11"),
                "contract-violation",
                Some("wrong-version"),
            ));
        }
    }
    checks.push(check(
        "typed.corrected-edit",
        "relax-profile",
        "dimensions.version_selection_boundary",
        "The corrected version 5 applies as a patch, and the next run prints 16.",
        value(6),
        json!("16"),
        "unexpected-refusal",
        Some("wrong-version"),
    ));
    checks.extend(common(
        &[
            "typed.runs",
            "typed.verdicts",
            "typed.same-process",
            "typed.strict-output",
        ],
        7,
        vec![true; 7],
    ));
    checks
}

fn typed_selections(run: &LiveRun) -> Vec<Selection> {
    run.segments
        .iter()
        .flat_map(|segment| {
            segment
                .lines
                .iter()
                .filter(|line| line.kind == "typed-admission")
                .map(|line| {
                    let value = line.fields.get("value").map_or("", String::as_str);
                    let version = ["v0", "v1", "v3", "v4", "v5"]
                        .into_iter()
                        .find(|version| typed_version_values(version).contains(&value))
                        .unwrap_or("unknown");
                    Selection {
                        segment: segment.index,
                        subject: "root".into(),
                        function: "value".into(),
                        version: version.into(),
                    }
                })
        })
        .collect()
}

fn typed_relate(dimension: &str, run: &LiveRun, admission: Admission) -> Related {
    let selections = typed_selections(run);
    let rejected_ran = selections
        .iter()
        .any(|selection| matches!(selection.version.as_str(), "v1" | "v4"));
    let observed = json!({
        "admission": admission,
        "rungs": run.edits.iter().map(|edit| edit.rung.clone()).collect::<Vec<_>>(),
        "versions_by_run": selections.iter().map(|selection| selection.version.clone()).collect::<Vec<_>>(),
    });
    match dimension {
        "typed-admission" if rejected_ran => (
            "intentional-semantic-difference",
            observed,
            vec!["typed.borrow-error-runs-default"],
        ),
        "typed-admission" if selections.len() == 7 => (
            "correspondence",
            observed,
            vec![
                "typed.type-error-refused",
                "typed.signature-change-refused",
                "typed.layout-change-restart",
                "typed.borrow-error-check-first",
            ],
        ),
        _ => ("unsupported", observed, Vec::new()),
    }
}

fn typed_reference(index: usize) -> Value {
    let accepted = |value: &str, scaled: &str| json!({"passed": true, "lines": [{"kind": "typed-admission", "fields": {"value": value, "scaled": scaled, "held": "5"}}]});
    match index {
        0 => accepted("11", "22"),
        1 => json!({"rejected": "E0308"}),
        2 => json!({"rejected": "E0061"}),
        3 => accepted("13", "26"),
        4 => json!({"rejected": "E0506"}),
        _ => accepted("16", "32"),
    }
}
