use super::*;
use crate::evaluator::Step;
use crate::integer::Op;

fn case() -> Case {
    Case {
        buffers: None,
        contract: None,
        schema: crate::case::SCHEMA,
        seed: 29,
        inputs: vec![[1, 2]],
        steps: vec![Step::Scalar {
            op: Op::Add,
            immediate: 0,
        }],
    }
}

#[test]
fn exact_output_comparison_preserves_input_and_both_results() {
    let mut report = json!({});
    let error = compare(
        &case(),
        &format!("ADDRESS {}\n0 0 0\n", runner::ADDRESS),
        &mut report,
    )
    .unwrap_err();
    assert_eq!(error.downcast_ref::<Stop>().unwrap().outcome, "mismatch");
    assert_eq!(report["comparisons"][0]["input"], json!([1, 2]));
    assert_eq!(report["comparisons"][0]["actual"], 0);
    assert_eq!(report["comparisons"][0]["expected"], case().expected()[0]);
}

#[test]
fn output_agreement_does_not_hide_abi_failure() {
    let mut report = json!({});
    let error = compare(
        &case(),
        &format!(
            "ADDRESS {}\n0 {} 1\n",
            runner::ADDRESS,
            case().expected()[0]
        ),
        &mut report,
    )
    .unwrap_err();
    assert_eq!(error.downcast_ref::<Stop>().unwrap().outcome, "abi_failure");
}

#[test]
fn missing_and_extra_output_fail() {
    let mut report = json!({});
    assert!(
        compare(
            &case(),
            &format!("ADDRESS {}\n", runner::ADDRESS),
            &mut report
        )
        .is_err()
    );
    assert!(
        compare(
            &case(),
            &format!(
                "ADDRESS {}\n0 {} 0\nextra\n",
                runner::ADDRESS,
                case().expected()[0]
            ),
            &mut report
        )
        .is_err()
    );
}

#[test]
fn incomplete_proof_evidence_cannot_authorize_admission() {
    assert!(!proof_complete(&json!({"outcome": "pass"})));
    assert!(!proof_complete(
        &json!({"outcome": "pass", "identity": "retained", "kernel_runs": 1,
        "controls": [{"rejected": true}]})
    ));
    assert!(!proof_complete(
        &json!({"outcome": "pass", "identity": "retained", "kernel_runs": 2,
        "controls": []})
    ));
    assert!(!proof_complete(
        &json!({"outcome": "pass", "identity": "retained", "kernel_runs": 2,
        "controls": [{"rejected": false}]})
    ));
}

fn buffered_case() -> Case {
    Case {
        schema: crate::case::SCHEMA,
        seed: 29,
        inputs: vec![[1, 2], [3, 4]],
        steps: vec![Step::Load { index: 0 }, Step::Store { index: 0 }],
        buffers: Some(crate::case::Buffers {
            input: vec![17],
            output_len: 2,
        }),
        contract: None,
    }
}

#[test]
fn buffer_comparison_observes_return_and_every_output_word() {
    let case = buffered_case();
    let expected = case.expected();
    let output = format!(
        "ADDRESS {}\n0 {} 0 {} {}\n1 {} 0 {} {}\n",
        runner::ADDRESS,
        expected[0],
        expected[1],
        expected[2],
        expected[3],
        expected[4],
        expected[5]
    );
    let mut report = json!({});
    compare(&case, &output, &mut report).unwrap();
    assert_eq!(report["observations"], json!(expected));
    let wrong = format!(
        "ADDRESS {}\n0 {} 0 {} 1\n1 {} 0 {} {}\n",
        runner::ADDRESS,
        expected[0],
        expected[1],
        expected[3],
        expected[4],
        expected[5]
    );
    let error = compare(&case, &wrong, &mut report).unwrap_err();
    assert_eq!(error.downcast_ref::<Stop>().unwrap().outcome, "mismatch");
    assert_eq!(report["comparisons"][0]["actual"], expected[0]);
    assert_eq!(report["comparisons"][0]["actual_output"], json!([17, 1]));
}
