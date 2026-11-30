use super::*;
use serde_json::Value;

const FIXTURES: &str = "validation/branch_variants";

fn fixture(name: &str) -> Case {
    read_json(&Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURES).join(name)).unwrap()
}

fn report(out: &Path, name: &str) -> Value {
    read_json(&out.join(name)).unwrap()
}

fn replay(bundle: &Path, out: &Path) -> Result<&'static str> {
    run(Command::Replay { bundle: bundle.into(), out: out.into() })
}

#[test]
fn frozen_agreement_preserves_the_full_case_and_excludes_the_diagnostic() {
    let temp = tempfile::tempdir().unwrap();
    let out = temp.path().join("check");
    let original = fixture("frozen.json");
    assert_eq!(
        check(original.clone(), backend::Settings::new("rustc".into()), Control::None,
            Some([1, 0]), None, &out).unwrap(),
        "frozen_agreement"
    );
    let manifest: Manifest = read_json(&out.join("manifest.json")).unwrap();
    assert_eq!(manifest.frozen.inputs, [[0, 0], [5, 5], [0, 0]]);
    assert_eq!(manifest.frozen.checksum_updates_per_row, Some(6));
    assert_eq!(manifest.frozen.expected.len(), 9);
    assert_eq!(manifest.edit.unwrap(), Edit { step: 0, arm: Arm::Else, before: Op::Add, after: Op::Sub });
    let variant: Case = read_json(&out.join("variant/case.json")).unwrap();
    let mut expected_variant = original.clone();
    let Step::Branch { else_op, .. } = &mut expected_variant.steps[0] else { unreachable!() };
    *else_op = Op::Sub;
    assert_eq!(variant, expected_variant);
    assert_eq!(read_json::<Case>(&out.join("original/case.json")).unwrap(), original);
    let model = report(&out, "model.json");
    assert_eq!(model["original"], model["variant"]);
    assert!(model["original_vs_variant"].is_null());
    let compiled = report(&out, "compiled.json");
    for side in ["original", "variant"] {
        assert_eq!(compiled[side]["reference"]["words"], model[side]);
        assert_eq!(compiled[side]["candidate"]["words"], model[side]);
    }
    assert!(compiled["original_vs_variant_candidate"].is_null());
    let summary = report(&out, "report.json");
    assert_eq!(summary["scope"], "frozen_inputs_only");
    assert_eq!(summary["outside"]["input"], json!([1, 0]));
    assert_ne!(summary["outside"]["original"], summary["outside"]["variant"]);
    assert_eq!(summary["outside"]["difference"]["word"], 0);

    fs::write(out.join("variant/case.rs"), "different source").unwrap();
    let target = temp.path().join("forged-replay");
    assert!(replay(&out, &target).unwrap_err().to_string().contains("Retained source differs"));
    assert!(!target.exists());
}

#[test]
fn no_eligible_variant_preserves_every_row() {
    let temp = tempfile::tempdir().unwrap();
    let out = temp.path().join("check");
    let original = fixture("no_eligible.json");
    assert_eq!(
        check(original.clone(), backend::Settings::new("not-a-compiler".into()), Control::None,
            None, None, &out).unwrap(),
        "no_eligible_variant"
    );
    let manifest: Manifest = read_json(&out.join("manifest.json")).unwrap();
    assert_eq!(manifest.frozen.inputs, original.inputs);
    assert_eq!(manifest.frozen.traces.len(), 4);
    assert!(manifest.edit.is_none());
    assert!(!out.join("variant").exists());
    assert!(!out.join("tools.json").exists());
    assert_eq!(replay(&out, &temp.path().join("replay")).unwrap(), "no_eligible_variant");
}

#[test]
fn taken_arm_control_rejects_the_pair_before_compilation() {
    let temp = tempfile::tempdir().unwrap();
    let out = temp.path().join("check");
    assert_eq!(
        check(fixture("frozen.json"), backend::Settings::new("not-a-compiler".into()),
            Control::TakenArm, None, None, &out).unwrap(),
        "invalid_model_pair"
    );
    let manifest: Manifest = read_json(&out.join("manifest.json")).unwrap();
    assert_eq!(manifest.edit.unwrap().arm, Arm::Then);
    let model = report(&out, "model.json");
    assert_eq!(model["original_vs_variant"]["row"], 0);
    assert_eq!(model["original_vs_variant"]["word"], 0);
    assert!(out.join("variant/case.json").is_file());
    assert!(!out.join("tools.json").exists());
    assert!(!out.join("compiled.json").exists());
}

#[test]
fn replay_reports_the_exact_buffer_only_difference() {
    let temp = tempfile::tempdir().unwrap();
    let out = temp.path().join("check");
    assert_eq!(
        check(fixture("frozen.json"), backend::Settings::new("rustc".into()),
            Control::BufferOnly, None, None, &out).unwrap(),
        "synthetic_buffer_discrepancy"
    );
    let replay_out = temp.path().join("replay");
    assert_eq!(replay(&out, &replay_out).unwrap(), "synthetic_buffer_discrepancy");
    assert_eq!(report(&out, "manifest.json"), report(&replay_out, "manifest.json"));
    let expected_difference = json!({"row": 2, "input": [0, 0], "word": 2, "left": 14, "right": 15});
    for root in [&out, &replay_out] {
        let model = report(root, "model.json");
        assert!(model["original_vs_variant"].is_null());
        let compiled = report(root, "compiled.json");
        for side in ["original", "variant"] {
            assert_eq!(compiled[side]["candidate"]["words"], model[side]);
            assert_eq!(compiled[side]["reference"]["words"], model[side]);
        }
        let mut injected = model["variant"].as_array().unwrap().clone();
        injected[8] = json!(15);
        assert_eq!(compiled["variant"]["injected_buffer_control_words"], json!(injected));
        assert!(compiled["original"]["candidate_vs_model"].is_null());
        assert!(compiled["variant"]["raw_candidate_vs_model"].is_null());
        assert!(compiled["original_vs_variant_reference"].is_null());
        assert_eq!(compiled["variant"]["candidate_vs_model"], expected_difference);
        assert_eq!(compiled["original_vs_variant_candidate"], expected_difference);
    }
}

#[test]
fn taken_arm_can_change_only_a_model_buffer_word() {
    use compiler_lab::case::SCHEMA;
    use compiler_lab::evaluator::Condition;

    let temp = tempfile::tempdir().unwrap();
    let out = temp.path().join("check");
    let case = Case {
        schema: SCHEMA,
        seed: 0,
        inputs: vec![[0, 0]],
        steps: vec![
            Step::branch(Condition::Equal, 0, Op::Add, Op::Add, 3),
            Step::Store { index: 0 },
            Step::Load { index: 0 },
        ],
        buffers: Some(Buffers { input: vec![7], output_len: 1 }),
        contract: None,
    };
    assert_eq!(
        check(case, backend::Settings::new("not-a-compiler".into()), Control::TakenArm,
            None, None, &out).unwrap(),
        "invalid_model_pair"
    );
    let model = report(&out, "model.json");
    assert_eq!(model["original"], json!([7, 3]));
    assert_eq!(model["variant"], json!([7, u64::MAX - 2]));
    assert_eq!(model["original_vs_variant"], json!({
        "row": 0, "input": [0, 0], "word": 1, "left": 3, "right": u64::MAX - 2,
    }));
    assert!(!out.join("tools.json").exists());
    assert!(!out.join("compiled.json").exists());
}

#[test]
fn select_the_first_arm_absent_after_a_state_change() {
    use compiler_lab::evaluator::Condition;

    let mut case = fixture("frozen.json");
    case.steps = vec![
        Step::branch(Condition::UnsignedLess, 4, Op::Add, Op::Add, 0),
        Step::Load { index: 0 },
        Step::branch(Condition::Equal, 0, Op::Add, Op::Add, 3),
        Step::branch(Condition::Equal, 0, Op::Sub, Op::Sub, 4),
    ];
    let frozen = Frozen::bind(&case, &case.to_rust()).unwrap();
    assert_eq!(choose_edit(&case, &frozen, Control::None), Some(Edit {
        step: 2, arm: Arm::Then, before: Op::Add, after: Op::Sub,
    }));
}
