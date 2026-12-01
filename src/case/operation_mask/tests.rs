use super::*;
use crate::case::{Buffers, MAX_STEPS, OBSERVED_SCHEMA, generate_with_mask, mutate_with_mask};
use crate::evaluator::{Condition, Operand};
use serde_json::json;

#[test]
fn canonical_mask_records_and_draws() {
    let mask = OperationMask::from_names(["xor", "add"]).unwrap();
    assert_eq!(mask.policy_version(), 1);
    assert_eq!(mask.names(), ["add", "xor"]);
    assert_eq!(mask.mask_seed(), None);
    assert_eq!(
        serde_json::to_string(&mask).unwrap(),
        r#"{"policy_version":1,"operations":["add","xor"],"digest":"c3c458e7a8fd3d6457b2de509a01289dff2534f7a9be5bf07f5cd0510aa9f506"}"#
    );
    let full = OperationMask::full();
    assert_eq!(full.names().len(), Op::ALL.len());
    for op in Op::ALL {
        let name: String = serde_json::from_value(serde_json::to_value(op).unwrap()).unwrap();
        assert!(OperationMask::from_names([name]).unwrap().contains(op));
    }
    assert_eq!(
        full.digest(),
        "f16c09d8b76e93a372995bb303d87ed298f1b66e4557ed5c5cbfbfabe2d288c0"
    );
    assert_eq!(full.digest(), OperationMask::draw(42, 22).unwrap().digest());

    let draw = OperationMask::draw(42, 5).unwrap();
    assert_eq!(draw.names(), ["add", "and", "shl", "signed_max", "sub"]);
    assert_eq!(draw.mask_seed(), Some(42));
    assert_eq!(draw, OperationMask::draw(42, 5).unwrap());
    let record = serde_json::to_value(&draw).unwrap();
    assert_eq!(record["mask_seed"], 42);
    assert_eq!(draw, serde_json::from_value(record).unwrap());

    let explicit = OperationMask::from_names(draw.names().iter().rev()).unwrap();
    assert_eq!(draw.digest(), explicit.digest());
    for seed in [0, 42, u64::MAX] {
        let bytes = |mask| {
            serde_json::to_vec(&generate_with_mask(seed, 17, GenerationProfile::ScalarV2, mask).unwrap())
                .unwrap()
        };
        assert_eq!(bytes(&draw), bytes(&explicit));
    }
}

#[test]
fn refuse_invalid_mask_inputs_and_records() {
    assert!(OperationMask::from_names(Vec::<&str>::new()).is_err());
    assert!(OperationMask::from_names(["mul", "mul"]).is_err());
    assert!(OperationMask::from_names(["xor", "XOR"]).is_err());
    assert!(OperationMask::draw(0, 0).is_err());
    assert!(OperationMask::draw(0, 23).is_err());

    let original = serde_json::to_value(OperationMask::from_names(["add", "xor"]).unwrap()).unwrap();
    for replacement in [json!([]), json!(["xor", "add"]), json!(["xor", "xor"]), json!(["zzz"])] {
        let mut invalid = original.clone();
        invalid["operations"] = replacement;
        assert!(serde_json::from_value::<OperationMask>(invalid).is_err());
    }
    let mut invalid = original.clone();
    invalid["policy_version"] = json!(2);
    assert!(serde_json::from_value::<OperationMask>(invalid).is_err());
    let mut invalid = original;
    invalid["digest"] = json!("0".repeat(64));
    assert!(serde_json::from_value::<OperationMask>(invalid).is_err());
}

#[test]
fn scalar_v2_omits_only_ineligible_fixed_switches() {
    let xor = OperationMask::from_names(["xor"]).unwrap();
    for profile in [GenerationProfile::Scalar, GenerationProfile::Switch, GenerationProfile::BoundedBuffers] {
        assert!(xor.validate_profile(profile).is_err());
        assert!(generate_with_mask(48, 3, profile, &xor).is_err());
    }
    let full = OperationMask::full();
    let missing_arm = OperationMask::from_names(["add", "sub", "mul", "xor"]).unwrap();
    let missing_default = OperationMask::from_names(["add"]).unwrap();
    let two = OperationMask::from_names(["add", "xor"]).unwrap();
    // Seed 48 selects five targets. Seed 88 uses xor only in the default.
    for (seed, mask, has_switch) in [
        (48, &full, true),
        (48, &missing_arm, false),
        (88, &missing_default, false),
        (88, &two, true),
    ] {
        let case = generate_with_mask(seed, 3, GenerationProfile::ScalarV2, mask).unwrap();
        assert_eq!(matches!(case.steps[0], Step::Switch { .. }), has_switch);
        mask.validate_case(&case).unwrap();
    }
    let case = generate_with_mask(48, 3, GenerationProfile::ScalarV2, &two).unwrap();
    match case.steps[1] {
        Step::Branch { then_op, else_op, .. } => {
            assert_ne!(then_op, else_op);
        }
        ref other => panic!("Expected a branch, not {other:?}"),
    }
    assert!(matches!(case.steps[2], Step::Loop { .. }));
    two.validate_case(&case).unwrap();
}

#[test]
fn singleton_generation_and_mutation_use_only_eligible_shapes() {
    for name in ["xor", "byte_swap", "signed_div"] {
        let mask = OperationMask::from_names([name]).unwrap();
        let bounded = generate_with_mask(48, usize::MAX, GenerationProfile::ScalarV2, &mask).unwrap();
        assert_eq!(bounded.steps.len(), MAX_STEPS);
        mask.validate_case(&bounded).unwrap();
        assert!(bounded.steps.iter().all(|step| !matches!(step, Step::Branch { .. } | Step::Switch { .. })));
        if name == "signed_div" {
            assert!(bounded.steps.iter().all(|step| !matches!(step, Step::Loop { .. })));
        }
        assert!(bounded.steps.iter().all(|step| !matches!(step, Step::Narrow { bits: 8, op: Op::ByteSwap, .. })));
        let parent = generate_with_mask(1, 0, GenerationProfile::ScalarV2, &mask).unwrap();
        assert_eq!(parent.steps.len(), 3);
        for seed in 0..64 {
            let child = mutate_with_mask(&parent, seed, &mask).unwrap();
            assert_eq!(child, mutate_with_mask(&parent, seed, &mask).unwrap());
            assert_eq!(child.seed, seed);
            assert_ne!((&child.steps, &child.inputs), (&parent.steps, &parent.inputs));
            mask.validate_case(&child).unwrap();
        }
    }

    let xor = OperationMask::from_names(["xor"]).unwrap();
    let mut buffered = case_with(Step::scalar(Op::Xor, 7));
    buffered.buffers = Some(Buffers { input: vec![], output_len: 0 });
    for seed in 0..64 {
        let child = mutate_with_mask(&buffered, seed, &xor).unwrap();
        xor.validate_case(&child).unwrap();
        assert!(child.buffers.is_none() || !child.steps.is_empty());
    }
}

fn case_with(step: Step) -> Case {
    Case {
        schema: OBSERVED_SCHEMA,
        seed: 0,
        inputs: vec![[7, 7]],
        steps: vec![step],
        buffers: None,
        contract: None,
    }
}

#[test]
fn admission_rejects_unreached_operations_and_foreign_parents() {
    let mask = OperationMask::from_names(["add", "xor"]).unwrap();
    let then_only = Step::branch(Condition::Equal, 0, Op::Add, Op::Mul, 0);
    let else_only = Step::branch(Condition::Equal, 1, Op::Mul, Op::Xor, 0);
    let hidden_default = Step::Switch { cases: vec![(7, Op::Add, 1)], default: (Op::Mul, 0) };
    let hidden_arm = Step::Switch { cases: vec![(8, Op::Mul, 1)], default: (Op::Xor, 0) };
    let no_iterations = Step::repeat(0, Op::Mul, 14);
    let narrow = Step::Narrow { bits: 8, signed: false, op: Op::Mul, immediate: 0, operand: Operand::Mixed };
    for step in [then_only, else_only, hidden_default, hidden_arm, no_iterations, narrow, Step::scalar(Op::Mul, 0)] {
        let case = case_with(step);
        case.validate().unwrap();
        assert!(mask.validate_case(&case).is_err());
        assert!(mutate_with_mask(&case, 4, &mask).is_err());
    }

    let xor = OperationMask::from_names(["xor"]).unwrap();
    let reduced = case_with(Step::scalar(Op::Xor, 7));
    xor.validate_case(&reduced).unwrap();
    mask.validate_case(&reduced).unwrap();
    assert_ne!(mask.digest(), xor.digest());
}
