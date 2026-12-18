use anyhow::{Context, Result, ensure};
use compiler_lab::case::{Case, GenerationProfile};
use serde::Deserialize;
use serde_json::{Value, json};
use std::borrow::Cow;

pub(super) const VERSION: u32 = 1;
pub(super) const FRAME_BYTES: usize = 1024 * 1024;
pub(super) const MAX_TIMEOUT_MS: u64 = 30_000;
pub(super) const DEFAULT_TIMEOUT_MS: u64 = 10_000;
pub(super) const TARGETS: &[(&str, &str)] = &[
    ("clif", "cranelift"),
    ("c", "cc"),
    ("c", "clang"),
    ("c", "gcc"),
    ("cpp", "c++"),
    ("cpp", "clang++"),
    ("cpp", "g++"),
];
pub(super) const GENERATIONS: &[(&str, GenerationProfile)] = &[
    ("scalar", GenerationProfile::Scalar),
    ("scalar-v2", GenerationProfile::ScalarV2),
    ("bounded-buffers", GenerationProfile::BoundedBuffers),
    ("switch", GenerationProfile::Switch),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request<'a> {
    #[serde(borrow)]
    pub jsonrpc: Cow<'a, str>,
    pub schema_version: u32,
    pub id: u32,
    #[serde(borrow)]
    pub method: Cow<'a, str>,
    #[serde(borrow)]
    pub params: &'a serde_json::value::RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Hello {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Generate {
    pub seed: String,
    pub size: u32,
    pub generation: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Compare {
    pub case: Value,
    pub lane: String,
    pub compiler: String,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

const fn default_timeout() -> u64 {
    DEFAULT_TIMEOUT_MS
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Replay {
    pub evidence_handle: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cancel {
    pub request_id: u32,
}

pub(super) fn success(id: u32, result: Value) -> Value {
    let mut response = json!({"jsonrpc": "2.0", "schema_version": VERSION, "id": id});
    response["result"] = result;
    response
}

pub(super) fn error(id: Option<u32>, code: i32, kind: &str, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "schema_version": VERSION, "id": id,
        "error": {"code": code, "message": message, "data": {"kind": kind}}})
}

pub(super) fn parse_word(text: &str) -> Result<u64> {
    ensure!(
        !text.is_empty()
            && text.len() <= 20
            && (text == "0" || !text.starts_with('0'))
            && text.bytes().all(|byte| byte.is_ascii_digit()),
        "expected a canonical unsigned decimal word"
    );
    text.parse().context("word exceeds u64")
}

// Visit only word positions. Counts, indices and schema tags stay JSON numbers.
fn case_words(
    value: &mut Value,
    mut word: impl FnMut(&mut Value) -> Result<()>,
) -> Result<()> {
    word(&mut value["seed"])?;
    for input in value["inputs"].as_array_mut().context("expected inputs array")? {
        let pair = input.as_array_mut().context("expected input pair")?;
        ensure!(pair.len() == 2, "expected two input words");
        for item in pair {
            word(item)?;
        }
    }
    if let Some(buffers) = value.get_mut("buffers").filter(|v| !v.is_null()) {
        for input in buffers["input"].as_array_mut().context("expected buffer input array")? {
            word(input)?;
        }
    }
    for step in value["steps"].as_array_mut().context("expected steps array")? {
        for field in ["immediate", "pivot", "mask"] {
            if let Some(value) = step.get_mut(field) {
                word(value)?;
            }
        }
        if step.get("kind").and_then(Value::as_str) == Some("switch") {
            for arm in step["cases"].as_array_mut().context("expected switch arms")? {
                let row = arm.as_array_mut().context("expected switch arm tuple")?;
                ensure!(row.len() == 3, "expected three items in switch arm");
                word(&mut row[0])?;
                word(&mut row[2])?;
            }
            let row = step["default"].as_array_mut().context("expected switch default tuple")?;
            ensure!(row.len() == 2, "expected two items in switch default");
            word(&mut row[1])?;
        }
    }
    Ok(())
}

pub(super) fn decode_case(mut value: Value) -> Result<Case> {
    ensure!(value.is_object(), "expected a case object");
    ensure!(value.get("contract").is_none_or(Value::is_null), "proof contracts are not accepted");
    // Avoid indexing an invalid nested object during conversion.
    if let Some(buffers) = value.get("buffers") {
        ensure!(buffers.is_null() || buffers.is_object(), "expected a buffer object");
    }
    case_words(&mut value, |word| {
        *word = parse_word(word.as_str().context("words must be decimal strings")?)?.into();
        Ok(())
    })?;
    let case: Case = serde_json::from_value(value)?;
    case.validate()?;
    Ok(case)
}

pub(super) fn encode_case(case: &Case) -> Result<Value> {
    let mut value = serde_json::to_value(case)?;
    case_words(&mut value, |word| {
        *word = word.as_u64().context("invalid core case word")?.to_string().into();
        Ok(())
    })?;
    Ok(value)
}

pub(super) fn words(values: &[u64]) -> Vec<String> {
    values.iter().map(u64::to_string).collect()
}
