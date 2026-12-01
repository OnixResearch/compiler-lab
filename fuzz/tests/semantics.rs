use compiler_lab_fuzz::{MAX_BYTES, Outcome, check};
use serde_json::json;

const SCALAR: &[u8] = include_bytes!("../corpus/case_semantics/scalar.json");
const SWITCH: &[u8] = include_bytes!("../corpus/case_semantics/switch.json");
const BUFFER: &[u8] = include_bytes!("../corpus/case_semantics/buffer.json");

#[test]
fn seeds_reach_comparison() {
    for seed in [SCALAR, SWITCH, BUFFER] {
        assert_eq!(check(seed, false), Ok(Outcome::Match));
    }
}

#[test]
fn injected_return_differs_by_one_bit() {
    let mismatch = check(SCALAR, true).unwrap_err();
    assert_eq!(check(SCALAR, true).unwrap_err(), mismatch);
    assert_eq!((mismatch.schema, mismatch.seed, mismatch.row, mismatch.column), (1, 1, 0, 0));
    assert_eq!(mismatch.actual, Some(131_073));
    assert_eq!(mismatch.reference, Some(131_072));
    assert!(mismatch.to_string().starts_with("wrong-result-control: target=case_semantics"));
}

#[test]
fn rejects_bytes_and_models_before_control() {
    let rejected = Ok(Outcome::Rejected);
    let mut padded = SCALAR.to_vec();
    padded.resize(MAX_BYTES, b' ');
    assert_eq!(check(&padded, false), Ok(Outcome::Match));
    padded.push(b' ');
    assert_eq!(check(&padded, true), rejected);
    assert_eq!(check(b"not json", true), rejected);
    for case in [
        json!({"schema":3,"seed":0,"inputs":[[1,2]],"steps":[]}),
        json!({"schema":1,"seed":0,"inputs":vec![[1,2];129],"steps":[]}),
        json!({"schema":2,"seed":0,"inputs":[[1,2]],"steps":vec![json!({"kind":"save","slot":0});257]}),
        json!({"schema":1,"seed":0,"inputs":[[1,2]],"steps":[{"kind":"loop","limit":33,"op":"add","immediate":0}]}),
        json!({"schema":1,"seed":0,"inputs":[[1,2]],"steps":[{"kind":"switch","cases":(0..33).map(|i| json!([i,"add",0])).collect::<Vec<_>>(),"default":["sub",0]}]}),
        json!({"schema":2,"seed":0,"inputs":[[1,2]],"steps":[],"buffers":{"input":[],"output_len":17}}),
        json!({"schema":2,"seed":0,"inputs":[[1,2]],"steps":[{"kind":"load","index":0}],"buffers":{"input":[],"output_len":1}}),
    ] {
        assert_eq!(check(&serde_json::to_vec(&case).unwrap(), true), rejected);
    }
}
