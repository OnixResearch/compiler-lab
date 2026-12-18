use super::*;
use crate::process::{ProcessStatus, ProcessTermination, UnknownTermination};

const TOKEN: &str = "token";

fn sample(segment: usize) -> String {
    format!(
        "CLRELAX sample segment={segment} session={TOKEN} image=00000000000000aa pid=7 rss_kb=10 hwm_kb=11 backend=relax domain=0\n"
    )
}

fn run_line(segment: usize, line: &str, verdict: &str) -> String {
    format!(
        "{}CLRELAX {line}\n  test live::root {verdict} (1.00 ms)\n",
        sample(segment)
    )
}

fn edit(step: &str, rung: &str, installed: &str) -> String {
    let count = if installed == "[]" {
        0
    } else {
        installed.matches(',').count() + 1
    };
    format!(
        "edit {step}: rung={rung} 1 changed item(s), {count} fn(s) installed {installed}; parse+classify 1.000 ms, check 2.000 ms, compile 3.000 ms, install 4.000 ms\n"
    )
}

fn held_root_stdout(held_after_edit: &str) -> String {
    format!(
        "v0: first run (lazy compile on first call)\n{}v0: second run (all compiled)\n{}{}{}",
        run_line(0, "held-root held=none fresh=1100101 transitive=71", "ok"),
        run_line(
            1,
            "held-root held=1100101 fresh=1100101 transitive=71",
            "ok"
        ),
        edit("v1.rs", "patch", "[\"live::leaf_b\", \"live::leaf_d\"]"),
        run_line(
            2,
            &format!("held-root held={held_after_edit} fresh=1200201 transitive=81"),
            "ok"
        ),
    )
}

fn saved_stdout() -> String {
    let line = |pointer: &str, saved: &str, fresh: &str| {
        format!(
            "saved-callables saved_fn={pointer} direct={pointer} saved_closure={saved} fresh_closure={fresh}"
        )
    };
    format!(
        "v0: first run (lazy compile on first call)\n{}v0: second run (all compiled)\n{}{}{}{}  held for a restart: stored values of a closure of `live::make` keep its old code (its captures or signature changed)\n{}{}{}",
        run_line(0, &line("1005", "16", "16"), "ok"),
        run_line(1, &line("1005", "16", "16"), "ok"),
        edit("v1.rs", "patch", "[\"live::leaf\", \"live::make\"]"),
        run_line(2, &line("2005", "17", "17"), "ok"),
        edit("v2.rs", "patch", "[\"live::make\"]"),
        run_line(3, &line("2005", "17", "19"), "ok"),
        edit("v3.rs", "patch", "[\"live::leaf\"]"),
        run_line(4, &line("3005", "17", "19"), "ok"),
    )
}

fn typed_stdout(admission: Admission) -> String {
    let line = |value: u64| format!("typed-admission value={value} scaled={} held=5", value * 2);
    let fourth = match admission {
        Admission::Default => format!(
            "{}{}",
            edit("v4.rs", "patch", "[\"live::value\"]"),
            run_line(5, &line(15), "ok")
        ),
        Admission::CheckFirst => format!(
            "{}  refused by the borrow checker (1 error(s))\n  error[E0506]: cannot assign to `x` because it is borrowed\n  --> /w/v4.rs:66:5\n   |\n65 |     let r = &x;\n   |             -- `x` is borrowed here\n\n{}",
            edit("v4.rs", "refuse", "[]"),
            run_line(5, &line(11), "ok")
        ),
    };
    format!(
        "v0: first run (lazy compile on first call)\n{}v0: second run (all compiled)\n{}{}  /w/v1.rs:64:21: E0308: mismatched types: expected `u64`, found `&str`\n{}{}  /w/v2.rs:81:77: E0061: this function takes 2 arguments but 1 was supplied -- missing argument `y: u64`\n{}{}  /w/v3.rs:18:1: struct `Held` changed its layout, and `live::HELD` may hold values of it in the old one -- restart the app\n{}{fourth}{}{}",
        run_line(0, &line(11), "ok"),
        run_line(1, &line(11), "ok"),
        edit("v1.rs", "refuse", "[]"),
        run_line(2, &line(11), "ok"),
        edit("v2.rs", "refuse", "[]"),
        run_line(3, &line(11), "ok"),
        edit("v3.rs", "restart", "[]"),
        run_line(4, &line(11), "ok"),
        edit("v5.rs", "patch", "[\"live::value\"]"),
        run_line(6, &line(16), "ok"),
    )
}

fn effect_stdout() -> String {
    let effects = |segment: usize, first: u64, a: u64, b: u64| {
        format!(
            "{}CLRELAX effect sequence={first} step=a version={a}\nCLRELAX effect sequence={} step=b version={b}\n",
            sample(segment),
            first + 1
        )
    };
    format!(
        "v0: first run (lazy compile on first call)\n{}CLRELAX effect-prefix result=11\n  test live::root ok (1.00 ms)\nv0: second run (all compiled)\n{}CLRELAX effect-prefix result=11\n  test live::root ok (1.00 ms)\n{}{}  test live::root PANICKED (0.57 ms)\n  crash report: {{\"kind\":\"panic\",\"message\":\"index out of bounds: the len is 1 but the index is 5\"}}\n  rolled back patch 1 ([\"live::step_a\", \"live::step_b\"]) in 7.811 ms; rerun:\n{}CLRELAX effect-prefix result=11\n  test live::root ok (1.00 ms)\n{}{}CLRELAX effect-prefix result=13\n  test live::root ok (1.00 ms)\n",
        effects(0, 0, 0, 0),
        effects(1, 2, 0, 0),
        edit("v1.rs", "patch", "[\"live::step_a\", \"live::step_b\"]"),
        effects(2, 4, 1, 1),
        effects(3, 6, 0, 0),
        edit("v2.rs", "patch", "[\"live::step_b\"]"),
        effects(4, 8, 0, 2),
    )
}

fn scenario(name: &str) -> Scenario {
    scenarios::all()
        .into_iter()
        .find(|scenario| scenario.name == name)
        .expect("The scenario exists")
}

fn mismatches(expectations: &[Expectation]) -> Vec<&str> {
    expectations
        .iter()
        .filter(|expectation| expectation.status != "holds")
        .map(|expectation| expectation.expectation_id.as_str())
        .collect()
}

#[test]
fn the_live_parser_keeps_runs_edits_notes_and_rollbacks() {
    let run = parse_live(&effect_stdout());
    assert!(run.unparsed.is_empty(), "{:?}", run.unparsed);
    assert_eq!(run.segments.len(), 5);
    assert_eq!(run.segments[2].passed, Some(false));
    assert_eq!(run.segments[3].phase, "rerun-after-rollback");
    assert_eq!(run.segments[3].after_edit, Some(1));
    let rollback = run.edits[0].rollback.as_ref().unwrap();
    assert_eq!(rollback.group, Some(1));
    assert_eq!(rollback.functions, ["live::step_a", "live::step_b"]);
    assert_eq!(run.edits[0].milliseconds["parse+classify"], 1.0);
    assert_eq!(run.edits[0].milliseconds["install"], 4.0);
    let typed = parse_live(&typed_stdout(Admission::CheckFirst));
    assert!(typed.unparsed.is_empty(), "{:?}", typed.unparsed);
    assert_eq!(typed.edits[3].error_codes, ["E0506"]);
    assert!(
        typed.edits[3]
            .notes
            .iter()
            .any(|note| note.starts_with("65 |"))
    );
    assert_eq!(typed.edits[0].error_codes, ["E0308"]);
}

#[test]
fn an_unknown_line_is_unparsed() {
    let run =
        parse_live("v0: first run (lazy compile on first call)\nsurprise\nCLRELAX bad fields\n");
    assert_eq!(run.unparsed, ["surprise", "CLRELAX bad fields"]);
}

#[test]
fn each_declared_scenario_holds_for_its_declared_run() {
    for (name, stdout, admission) in [
        (
            "held-root-and-new-root",
            held_root_stdout("1100201"),
            Admission::Default,
        ),
        (
            "saved-callables-and-retention",
            saved_stdout(),
            Admission::Default,
        ),
        (
            "effect-prefix-and-rollback",
            effect_stdout(),
            Admission::Default,
        ),
        (
            "typed-admission",
            typed_stdout(Admission::Default),
            Admission::Default,
        ),
        (
            "typed-admission",
            typed_stdout(Admission::CheckFirst),
            Admission::CheckFirst,
        ),
    ] {
        let scenario = scenario(name);
        let run = parse_live(&stdout);
        let expectations = evaluate(&run, TOKEN, &(scenario.checks)(admission));
        assert_eq!(mismatches(&expectations), Vec::<&str>::new(), "{name}");
        assert_eq!(
            relax_class(true, &expectations).0,
            "supported-outcome",
            "{name}"
        );
    }
}

#[test]
fn a_root_pinned_held_root_is_a_wrong_version_under_the_relax_profile() {
    let scenario = scenario("held-root-and-new-root");
    let run = parse_live(&held_root_stdout("1100101"));
    let expectations = evaluate(&run, TOKEN, &(scenario.checks)(Admission::Default));
    assert_eq!(mismatches(&expectations), ["held-root.held-across-edit"]);
    let failed = expectations
        .iter()
        .find(|expectation| expectation.status == "mismatch")
        .unwrap();
    assert_eq!(failed.violation.as_deref(), Some("wrong-version"));
    assert_eq!(relax_class(true, &expectations).0, "contract-violation");
    assert_eq!(relax_class(false, &expectations).0, "runtime-failure");
}

#[test]
fn a_new_process_image_is_not_a_hot_patch() {
    let scenario = scenario("held-root-and-new-root");
    let stdout = held_root_stdout("1100201").replacen(
        "segment=2 session=token image=00000000000000aa",
        "segment=2 session=token image=00000000000000bb",
        1,
    );
    let expectations = evaluate(
        &parse_live(&stdout),
        TOKEN,
        &(scenario.checks)(Admission::Default),
    );
    assert_eq!(mismatches(&expectations), ["held-root.same-process"]);
}

#[test]
fn held_root_selections_name_each_callee_version() {
    let selections =
        (scenario("held-root-and-new-root").selections)(&parse_live(&held_root_stdout("1100201")));
    let held: Vec<&str> = selections
        .iter()
        .filter(|selection| selection.segment == 2 && selection.subject == "held root")
        .map(|selection| selection.version.as_str())
        .collect();
    assert_eq!(held, ["v0", "v0", "v1"]);
    let (relation, _, basis) = (scenario("held-root-and-new-root").relate)(
        "held-root-mixing",
        &parse_live(&held_root_stdout("1100201")),
        Admission::Default,
    );
    assert_eq!(relation, "intentional-semantic-difference");
    assert_eq!(basis, ["held-root.held-across-edit"]);
    let (relation, ..) = (scenario("held-root-and-new-root").relate)(
        "held-root-mixing",
        &parse_live(&held_root_stdout("1100101")),
        Admission::Default,
    );
    assert_eq!(relation, "correspondence");
}

fn bindings(names: &[&str]) -> Vec<EditBinding> {
    names
        .iter()
        .map(|name| EditBinding {
            version: (*name).to_owned(),
            artifact: Artifact {
                path: format!("source/{name}.rs"),
                bytes: 1,
                sha256: host::sha256(name.as_bytes()),
            },
        })
        .collect()
}

fn reference(version: &str, accepted: bool, codes: &[&str]) -> VersionRun {
    VersionRun {
        version: version.into(),
        compiler: "rustc".into(),
        accepted,
        error_codes: codes.iter().map(|code| (*code).to_owned()).collect(),
        lines: Vec::new(),
        passed: None,
        command: String::new(),
        declared: Value::Null,
        holds: true,
    }
}

fn typed_references() -> Vec<VersionRun> {
    vec![
        reference("v0", true, &[]),
        reference("v1", false, &["E0308"]),
        reference("v2", false, &["E0061"]),
        reference("v3", true, &[]),
        reference("v4", false, &["E0506"]),
        reference("v5", true, &[]),
    ]
}

#[test]
fn a_rejected_version_that_runs_fails_checked_before_execution() {
    let edits = bindings(&["v0", "v1", "v2", "v3", "v4", "v5"]);
    let default = temporal(
        Admission::Default,
        &parse_live(&typed_stdout(Admission::Default)),
        &edits,
        &typed_references(),
    );
    assert_eq!(default.outcome, "fail");
    let borrow = &default.edits[3];
    assert_eq!(borrow.version, "v4");
    assert_eq!(borrow.rust_reference, "rejected E0506");
    assert_eq!(borrow.executed_in_segments, [5]);
    assert_eq!(borrow.recovery, "accepted-replacement");
    assert_eq!(default.edits[2].recovery, "restart-required");
    assert_eq!(default.edits[0].recovery, "old-version-continues");
    let checked = temporal(
        Admission::CheckFirst,
        &parse_live(&typed_stdout(Admission::CheckFirst)),
        &edits,
        &typed_references(),
    );
    assert_eq!(checked.outcome, "pass");
    assert!(
        checked
            .edits
            .iter()
            .all(|edit| edit.version == "v5" || edit.executed_in_segments.is_empty())
    );
    let missing = temporal(
        Admission::CheckFirst,
        &parse_live("v0: first run (lazy compile on first call)\n"),
        &edits,
        &typed_references(),
    );
    assert_eq!(missing.outcome, "unverified");
}

#[test]
fn timestamps_use_utc_calendar_dates() {
    assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
    assert_eq!(
        rfc3339(UNIX_EPOCH + std::time::Duration::from_millis(1_700_000_000_123)),
        "2023-11-14T22:13:20.123Z"
    );
    assert_eq!(
        rfc3339(UNIX_EPOCH + std::time::Duration::from_secs(951_782_400)),
        "2000-02-29T00:00:00.000Z"
    );
}

#[test]
fn canonical_json_sorts_keys_at_every_depth() {
    let value = json!({"b": [{"z": 1, "a": 2}], "a": null});
    assert_eq!(canonical(&value), br#"{"a":null,"b":[{"a":2,"z":1}]}"#);
}

#[test]
fn the_frozen_profile_names_every_compared_dimension() {
    let profile: Value = serde_json::from_slice(PROFILE).unwrap();
    assert_eq!(profile["id"], PROFILE_ID);
    assert_eq!(profile["status"], "frozen");
    for dimension in [
        "version_selection_boundary",
        "active_frames",
        "saved_callable_values",
        "update_group_atomicity",
        "incompatible_layout_behavior",
        "reclamation",
        "admission",
        "abnormal_exit",
    ] {
        assert!(
            profile["dimensions"][dimension]["statement"].is_string(),
            "{dimension}"
        );
    }
    for source in profile["frozen_from"].as_array().unwrap() {
        assert_eq!(source["sha256"].as_str().unwrap().len(), 64);
    }
}

fn corpus_scenario(case_id: &str, dimensions: &[&str]) -> Value {
    json!({
        "case_id": case_id,
        "title": "t",
        "profile_refs": ["dimensions.version_selection_boundary"],
        "comparison": {"runtime": "noble", "result_class": "supported-outcome"},
        "expectations": [{"expectation_id": "e", "status": "holds"}],
        "other_runtime": {
            "name": "makepad-relax",
            "profile": null,
            "result_class": "not-run",
            "reason": "r",
            "anticipated_differences": dimensions.iter().map(|dimension| json!({
                "dimension": dimension, "noble": "n", "relax": "x", "classification_rule": "c"
            })).collect::<Vec<_>>(),
        },
    })
}

fn corpus() -> Value {
    json!({
        "schema": CORPUS_SCHEMA,
        "corpus_revision": "r1",
        "generated_at": "2026-11-13T00:00:00Z",
        "profile": {"path": "verification/live-update-corpus/profiles/noble.json", "id": "noble-live-update-profile/noble-v1", "sha256": "a".repeat(64)},
        "source": {"commit": "b".repeat(40), "clean": true},
        "result_classes": RESULT_CLASSES.iter().map(|id| json!({"id": id, "meaning": "m"})).collect::<Vec<_>>(),
        "scenarios": [
            corpus_scenario("noble-live-update/held-root-and-new-root", &["version-selection-boundary", "held-root-mixing"]),
            corpus_scenario("noble-live-update/saved-program-and-package-retention", &["retention-unit"]),
            corpus_scenario("noble-live-update/relocation-and-effect-prefix", &["effect-performed-for"]),
            corpus_scenario("noble-live-update/typed-cases-and-bounds", &["typed-admission"]),
            corpus_scenario("noble-live-update/ownership-duplicates-and-modules", &["owner-identity"]),
        ],
    })
}

fn session(directory: &Path) -> Session {
    CommonOptions {
        out: directory.join("out"),
        toolchain: crate::PINNED_RUST.into(),
        timeout_ms: 1000,
        max_storage_mib: 64,
        min_free_mib: 0,
        check_lifecycle: false,
    }
    .session()
    .unwrap()
}

#[test]
fn the_corpus_reader_binds_noble_identities_and_refuses_another_schema() {
    let directory = tempfile::tempdir().unwrap();
    let session = session(directory.path());
    let path = directory.path().join("corpus.json");
    fs::write(&path, serde_json::to_vec(&corpus()).unwrap()).unwrap();
    let (binding, scenarios) = read_corpus(&session, &path).unwrap();
    assert_eq!(binding.corpus_revision, "r1");
    assert_eq!(binding.noble_profile_sha256, "a".repeat(64));
    assert_eq!(binding.sha256, host::sha256(&fs::read(&path).unwrap()));
    assert_eq!(scenarios.len(), 5);
    let held = &scenarios["noble-live-update/held-root-and-new-root"];
    assert_eq!(held.other_runtime.anticipated_differences.len(), 2);
    assert_eq!(held.sha256.len(), 64);
    let mut other = corpus();
    other["schema"] = json!("noble-live-update-corpus/v2");
    fs::write(&path, serde_json::to_vec(&other).unwrap()).unwrap();
    assert!(read_corpus(&session, &path).is_err());
    let mut dirty = corpus();
    dirty["source"]["clean"] = json!(false);
    fs::write(&path, serde_json::to_vec(&dirty).unwrap()).unwrap();
    assert!(read_corpus(&session, &path).is_err());
}

/// Build a held-root and a saved-callables record whose evidence lives in the session.
fn records(session: &Session) -> Vec<ScenarioRecord> {
    let corpus_path = session.root.join("corpus-input.json");
    fs::write(&corpus_path, serde_json::to_vec(&corpus()).unwrap()).unwrap();
    let (binding, noble) = read_corpus(session, &corpus_path).unwrap();
    let profile = host::write_bytes(session, "profile.json", PROFILE).unwrap();
    let identity = host::fixture_identity();
    [
        ("held-root-and-new-root", held_root_stdout("1100201")),
        ("saved-callables-and-retention", saved_stdout()),
    ]
    .into_iter()
    .map(|(name, stdout)| {
        let scenario = scenario(name);
        let edits: Vec<EditBinding> = scenario
            .files
            .iter()
            .map(|(file, text)| EditBinding {
                version: file.trim_end_matches(".rs").to_owned(),
                artifact: host::write_bytes(
                    session,
                    &format!("{name}/source/{file}"),
                    text.as_bytes(),
                )
                .unwrap(),
            })
            .collect();
        let provenance = vec![Provenance {
            role: "live-stdout".into(),
            artifact: host::write_bytes(session, &format!("{name}/live.stdout"), stdout.as_bytes())
                .unwrap(),
        }];
        let output = ProcessOutput {
            termination: ProcessTermination::unknown(UnknownTermination::Unavailable),
            status: ProcessStatus::Success,
            exit_code: Some(0),
            stdout,
            stderr: String::new(),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            peak_group_rss_bytes: None,
            elapsed_ms: 5,
        };
        assemble(
            Assembly {
                scenario: &scenario,
                admission: Admission::Default,
                corpus: &binding,
                noble: &noble[scenario.case_id],
                profile: &profile,
                identity: &identity,
                token: TOKEN,
                edits,
                provenance,
                references: Vec::new(),
                output: &output,
                started: UNIX_EPOCH,
                ended: UNIX_EPOCH,
            },
            true,
        )
    })
    .collect()
}

#[test]
fn assembled_records_classify_against_the_profile_and_noble() {
    let directory = tempfile::tempdir().unwrap();
    let session = session(directory.path());
    let records = records(&session);
    let held = &records[0];
    assert_eq!(held.relax_contract, "supported-outcome");
    assert_eq!(held.result_class, "intentional-semantic-difference");
    assert_eq!(
        held.intentional_differences,
        ["version-selection-boundary", "held-root-mixing"]
    );
    assert_eq!(
        held.timing.bound_to["result_class"],
        "intentional-semantic-difference"
    );
    assert_eq!(
        held.timing.bound_to["event_binding_sha256"],
        held.event_binding_sha256
    );
    assert_eq!(
        held.ordering
            .iter()
            .filter(|event| event["event"] == "edit")
            .count(),
        1
    );
    let saved = &records[1];
    assert_eq!(saved.result_class, "intentional-semantic-difference");
    assert_eq!(saved.relations[0].dimension, "retention-unit");
}

#[test]
fn each_control_fails_for_its_intended_reason() {
    let directory = tempfile::tempdir().unwrap();
    let session = session(directory.path());
    let records = records(&session);
    for record in &records {
        assert_eq!(
            verify(record, &DirectoryFiles(&session.root), PROFILE),
            Ok(())
        );
    }
    let controls = controls(&session, &records).unwrap();
    let names: Vec<&str> = controls.iter().map(|control| control.name).collect();
    assert_eq!(
        names,
        [
            "unchanged-evidence",
            "wrong-version",
            "stale-evidence",
            "premature-retirement",
            "event-binding",
            "profile"
        ]
    );
    assert!(
        controls.iter().all(|control| control.passed),
        "{controls:?}"
    );
}

#[test]
fn a_control_without_evidence_does_not_pass() {
    let directory = tempfile::tempdir().unwrap();
    let session = session(directory.path());
    let controls = controls(&session, &[]).unwrap();
    assert!(controls.iter().skip(1).all(|control| !control.passed));
}

#[test]
fn noble_columns_name_each_record_digest_and_the_unsupported_case() {
    let directory = tempfile::tempdir().unwrap();
    let session = session(directory.path());
    let scenarios = records(&session);
    for record in &scenarios {
        session
            .write(
                &format!(
                    "scenarios/{}/{}/record.json",
                    record.scenario,
                    record.admission.label()
                ),
                record,
            )
            .unwrap();
    }
    let report = Report {
        schema: 1,
        outcome: Outcome::Pass,
        detail: String::new(),
        scope: "",
        non_claims: [""; 5],
        result_classes: RESULT_CLASSES,
        pins: None,
        profile: Some(
            json!({"path": PROFILE_PATH, "id": PROFILE_ID, "sha256": host::sha256(PROFILE)}),
        ),
        profile_sources: Vec::new(),
        identity: None,
        identity_unchanged: true,
        reference: None,
        corpus: None,
        replay_of: None,
        scenarios,
        temporal_admission: Vec::new(),
        noble_columns: Vec::new(),
        unsupported: vec![NotRun {
            case_id: scenarios::NOT_RUN[0].0.to_owned(),
            result_class: "unsupported",
            reason: scenarios::NOT_RUN[0].1,
        }],
        controls: Vec::new(),
        replay: Vec::new(),
    };
    let columns = noble_columns(&session, &report).unwrap();
    assert_eq!(columns.len(), 3);
    let held = &columns[0];
    assert_eq!(held["case_id"], "noble-live-update/held-root-and-new-root");
    assert_eq!(held["name"], "makepad-relax");
    assert_eq!(held["result_class"], "intentional-semantic-difference");
    assert_eq!(held["profile"]["id"], PROFILE_ID);
    let setting = &held["admission_settings"][0];
    let path = setting["record"]["path"].as_str().unwrap();
    assert_eq!(
        setting["record"]["sha256"],
        host::sha256(&fs::read(session.root.join(path)).unwrap())
    );
    assert_eq!(columns[2]["result_class"], "unsupported");
    assert_eq!(columns[2]["admission_settings"], json!([]));
}
