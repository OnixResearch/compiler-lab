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

/// An ABI stop names the input and the state from the runner line.
#[test]
fn an_abi_stop_names_the_input_and_the_state() {
    assert_eq!(
        abi_detail(&case(), "ADDRESS 1\n0 0 3\n"),
        "The input [1, 2] returned ABI state 3, and a pass needs 0"
    );
    assert_eq!(
        abi_detail(&case(), "ADDRESS 1\n1 0 3\n"),
        "The runner returned ABI state 3 for the input at index 1, and a pass needs 0"
    );
    assert_eq!(
        abi_detail(&case(), "ADDRESS 1\n"),
        "The runner exited 86, and its last line names no ABI state"
    );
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

#[test]
fn kernel_batch_telemetry_is_bounded_and_repeatable() {
    let case = case();
    let stdout = format!(
        "ADDRESS {}\n0 {} 0\nBENCH-META clock=CLOCK_MONOTONIC_RAW warmups=1 batch=1 samples=2 reset=outside-timed-region output=outside-timed-region overhead=clock\nBENCH 0 1 11\nBENCH 1 1 13\n",
        runner::ADDRESS,
        case.expected()[0]
    );
    let measurement = benchmark_measurement(&case, &stdout, 1, 2, "abc").unwrap();
    assert_eq!(measurement["samples"], 2);
    assert_eq!(measurement["batch_elapsed_ns"], json!([11, 13]));
    assert_eq!(measurement["batch_inputs"], 1);
    assert_eq!(measurement["artifact_sha256"], "abc");
    assert!(
        measurement["trust_boundary"]
            .as_str()
            .unwrap()
            .contains("untrusted")
    );
}

#[test]
fn missing_forged_or_inconsistent_telemetry_fails() {
    let case = case();
    let address = runner::ADDRESS;
    let expected = case.expected()[0];
    let cases = [
        format!("ADDRESS {address}\n0 {expected} 0\nBENCH 0 1 11\n"),
        format!(
            "ADDRESS {address}\n0 {expected} 0\nBENCH-META clock=CLOCK_MONOTONIC_RAW warmups=0 batch=1 samples=2 reset=x output=x overhead=x\nBENCH 0 1 11\n"
        ),
        format!(
            "ADDRESS {address}\n0 {expected} 0\nBENCH-META clock=CLOCK_MONOTONIC_RAW warmups=1 batch=1 samples=2 reset=x output=x overhead=x\nBENCH 0 2 11\nBENCH 1 2 12\n"
        ),
        format!(
            "ADDRESS {address}\n0 {expected} 0\nBENCH-META clock=CLOCK_MONOTONIC_RAW warmups=1 batch=1 samples=2 reset=x output=x overhead=x\nBENCH 0 1 0\nBENCH 1 1 12\n"
        ),
        format!(
            "ADDRESS {address}\n0 {expected} 0\nBENCH-META clock=CLOCK_MONOTONIC_RAW warmups=1 batch=1 samples=2 reset=x output=x overhead=x\nBENCH-META clock=CLOCK_MONOTONIC_RAW warmups=1 batch=1 samples=2 reset=x output=x overhead=x\nBENCH 0 1 11\nBENCH 1 1 12\n"
        ),
        format!(
            "ADDRESS {address}\n0 {expected} 0\nBENCH-META clock=CLOCK_MONOTONIC_RAW warmups=1 batch=1 samples=2 reset=x output=x overhead=x\nBENCH 1 1 11\nBENCH 0 1 12\n"
        ),
        format!(
            "ADDRESS {address}\n0 {expected} 0\nBENCH-META clock=CLOCK_MONOTONIC_RAW warmups=1 batch=1 samples=2 reset=x output=x overhead=x\nBENCH 0 1 11 FORGED\nBENCH 1 1 12\n"
        ),
    ];
    for stdout in cases {
        assert!(
            benchmark_measurement(&case, &stdout, 1, 2, "abc").is_err(),
            "Telemetry was admitted: {stdout}"
        );
    }
}

#[test]
fn a_wrong_result_receives_no_kernel_measurement() {
    let case = case();
    let stdout = format!(
        "ADDRESS {}\n0 {} 0\nBENCH-META clock=CLOCK_MONOTONIC_RAW warmups=1 batch=1 samples=1 reset=x output=x overhead=x\nBENCH 0 1 11\n",
        runner::ADDRESS,
        0
    );
    let mut report = json!({});
    let error = compare(&case, &stdout, &mut report).unwrap_err();
    assert_eq!(error.downcast_ref::<Stop>().unwrap().outcome, "mismatch");
    assert!(report.get("kernel_batch_cost").is_none());
}

/// A stopped candidate ends its detail with one full stop.
#[test]
fn a_stopped_candidate_ends_its_detail() {
    let error = stop(
        "mismatch",
        "The input [0] returned 2, but the reference expects 1",
    );
    assert_eq!(
        format!("{error:#}"),
        "The input [0] returned 2, but the reference expects 1."
    );
    let already = stop(
        "mismatch",
        "The input [0] returned 2, but the reference expects 1.",
    );
    assert_eq!(
        format!("{already:#}"),
        "The input [0] returned 2, but the reference expects 1."
    );
    let bracket = stop(
        "mismatch",
        "The input [0] returned [2], but the reference expects [1, 2]",
    );
    assert_eq!(
        format!("{bracket:#}"),
        "The input [0] returned [2], but the reference expects [1, 2]."
    );
}
