//! Admission for caller-supplied LLVM IR pairs.
//!
//! This lane reads one versioned request and binds both modules.
//! The first profile admits loop-free, memory-free integer functions.
//! It refuses unsupported mappings and externals before any check.
//! No independent pair checker exists on this host, so the relation stays unproved.

use super::{CommonOptions, Outcome, hash_file};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

const SCHEMA: u64 = 1;
const KIND: &str = "compiler-lab-llvm-pair-request";
const PROFILE: &str = "llvm-pair-v1";
const BITCODE_MAGIC: [u8; 4] = [0x42, 0x43, 0xc0, 0xde];
const INTEGER_TYPES: [&str; 6] = ["i1", "i8", "i16", "i32", "i64", "i128"];
const LOOP_TOKENS: [&str; 6] = [
    "br ",
    "switch ",
    "phi ",
    "indirectbr ",
    "invoke ",
    "callbr ",
];
const MEMORY_TOKENS: [&str; 7] = [
    "load ",
    "store ",
    "alloca ",
    "getelementptr ",
    "memset ",
    "memcpy ",
    "memmove ",
];
const UNPROVED_DETAIL: &str =
    "The pair admission holds, but this host has no independent LLVM pair checker.";

#[derive(clap::Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Caller-supplied pair request JSON
    #[arg(long)]
    pub request: PathBuf,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schema: u64,
    kind: String,
    source_module: Module,
    target_module: Module,
    relation: String,
    direction: String,
    triples: Triples,
    data_layouts: Triples,
    arguments: Vec<String>,
    result: String,
    calling_convention: String,
    attributes: Vec<String>,
    input_domain: String,
    poison_policy: String,
    permitted_externals: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Module {
    path: String,
    entry: String,
    triple: String,
    data_layout: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Triples {
    source: String,
    target: String,
}

#[derive(Debug, Clone, Serialize)]
struct Report {
    schema: u64,
    kind: &'static str,
    profile: &'static str,
    outcome: Outcome,
    detail: String,
    binding_sha256: String,
    reasons: Vec<String>,
    modules: Vec<Value>,
    trust_boundary: &'static str,
}

pub fn run(options: Options) -> Result<bool> {
    let session = options.common.session()?;
    let root = options
        .request
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let raw = fs::read(&options.request)
        .with_context(|| format!("Read the pair request at {}", options.request.display()))?;
    let request: Request =
        serde_json::from_slice(&raw).context("Parse the caller-supplied pair request")?;
    ensure!(
        request.schema == SCHEMA,
        "The pair request names an earlier schema"
    );
    ensure!(request.kind == KIND, "The pair request names another kind");

    let source_path = root.join(&request.source_module.path);
    let target_path = root.join(&request.target_module.path);
    let source = fs::read(&source_path)
        .with_context(|| format!("Read the source module at {}", source_path.display()))?;
    let target = fs::read(&target_path)
        .with_context(|| format!("Read the target module at {}", target_path.display()))?;

    let mut reasons = Vec::new();
    for (side, bytes) in [("source", &source), ("target", &target)] {
        if bytes.starts_with(&BITCODE_MAGIC) {
            reasons.push(format!(
                "The {side} module is bitcode. This profile reads textual IR only"
            ));
        }
    }
    if request.poison_policy != "exclude" && request.poison_policy != "preserve-symbolic" {
        reasons.push("The poison and undef policy is not explicit".to_owned());
    }
    if request.input_domain.trim().is_empty() {
        reasons.push("The input domain is not explicit".to_owned());
    }
    match request.relation.as_str() {
        "equivalence" => {
            if request.direction != "both" {
                reasons.push("An equivalence request needs both directions".to_owned());
            }
        }
        "refinement" => {
            if request.direction != "source-to-target" && request.direction != "target-to-source" {
                reasons.push("A refinement request names one direction".to_owned());
            }
        }
        _ => reasons.push("The relation is not equivalence or refinement".to_owned()),
    }

    for (side, module, bytes) in [
        ("source", &request.source_module, &source),
        ("target", &request.target_module, &target),
    ] {
        reasons.extend(module_reasons(side, module, bytes, &request));
    }

    let binding = binding_sha256(&request, &source, &target)?;
    let mut report = Report {
        schema: SCHEMA,
        kind: KIND,
        profile: PROFILE,
        outcome: Outcome::Unsupported,
        detail: UNPROVED_DETAIL.to_owned(),
        binding_sha256: binding.clone(),
        reasons: reasons.clone(),
        modules: vec![
            json!({"side": "source", "path": request.source_module.path,
                   "blake3": hash_file(&source_path)?, "entry": request.source_module.entry}),
            json!({"side": "target", "path": request.target_module.path,
                   "blake3": hash_file(&target_path)?, "entry": request.target_module.entry}),
        ],
        trust_boundary: "The caller supplies both modules and the relation. The caller owns their correctness.",
    };
    session.write("request.json", &request)?;
    session.write(
        "binding.json",
        &json!({"schema": SCHEMA, "profile": PROFILE, "binding_sha256": binding, "reasons": reasons}),
    )?;
    if !report.reasons.is_empty() {
        report.detail = format!(
            "The pair admission refused the request: {}",
            report.reasons[0]
        );
    }
    session.finish(&report, false)
}

fn module_reasons(side: &str, module: &Module, bytes: &[u8], request: &Request) -> Vec<String> {
    let mut reasons = Vec::new();
    let text = String::from_utf8_lossy(bytes);
    let declares = text.matches("define ").count();
    if declares != 1 {
        reasons.push(format!(
            "The {side} module holds {declares} function definitions"
        ));
        return reasons;
    }
    let line = text
        .lines()
        .find(|line| line.trim_start().starts_with("define "))
        .unwrap_or_default()
        .trim()
        .to_owned();
    let Some((signature, name)) = split_signature(&line) else {
        reasons.push(format!("The {side} definition has no readable signature"));
        return reasons;
    };
    if name != module.entry {
        reasons.push(format!(
            "The {side} entry names {name} rather than {}",
            module.entry
        ));
    }
    if signature.contains("ptr") && !request.attributes.is_empty() {
        reasons.push(format!("The {side} signature reads an attribute set"));
    }
    for argument in &request.arguments {
        if !INTEGER_TYPES.contains(&argument.as_str()) {
            reasons.push(format!(
                "The {side} argument {argument} is not an integer type"
            ));
        }
    }
    if !INTEGER_TYPES.contains(&request.result.as_str()) {
        reasons.push(format!(
            "The {side} result {} is not an integer type",
            request.result
        ));
    }
    let Some(triple) = target_triple(&text) else {
        reasons.push(format!("The {side} module declares no target triple"));
        return reasons;
    };
    if triple != module.triple {
        reasons.push(format!(
            "The {side} triple {triple} differs from its declaration"
        ));
    }
    let Some(layout) = data_layout(&text) else {
        reasons.push(format!("The {side} module declares no data layout"));
        return reasons;
    };
    if layout != module.data_layout {
        reasons.push(format!(
            "The {side} data layout differs from its declaration"
        ));
    }
    let body = function_body(&text);
    for token in LOOP_TOKENS {
        if body.contains(token) {
            reasons.push(format!(
                "The {side} body holds the loop token {}",
                token.trim()
            ));
        }
    }
    for token in MEMORY_TOKENS {
        if body.contains(token) {
            reasons.push(format!(
                "The {side} body holds the memory token {}",
                token.trim()
            ));
        }
    }
    for name in called_names(&body) {
        if !request.permitted_externals.contains(&name) {
            reasons.push(format!("The {side} body calls the external {name}"));
        }
    }
    reasons
}

fn split_signature(line: &str) -> Option<(String, String)> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    let head = line.get(..open)?;
    let name = head.rsplit('@').next()?.trim().to_owned();
    let arguments = line.get(open + 1..close)?;
    let mut types = Vec::new();
    for argument in arguments.split(',') {
        let word = argument.split_whitespace().next()?.to_owned();
        types.push(word);
    }
    Some((types.join(","), name))
}

fn target_triple(text: &str) -> Option<String> {
    let line = text.lines().find(|line| line.contains("target triple"))?;
    let (_, value) = line.split_once('=')?;
    Some(value.trim().trim_matches('"').to_owned())
}

fn data_layout(text: &str) -> Option<String> {
    let line = text
        .lines()
        .find(|line| line.contains("target datalayout"))?;
    let (_, value) = line.split_once('=')?;
    Some(value.trim().trim_matches('"').to_owned())
}

fn function_body(text: &str) -> String {
    let mut body = String::new();
    let mut inside = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("define ") {
            inside = true;
            continue;
        }
        if !inside {
            continue;
        }
        if trimmed == "}" {
            break;
        }
        body.push_str(line);
        body.push('\n');
    }
    body
}

fn called_names(body: &str) -> Vec<String> {
    let mut names = Vec::new();
    for (index, _) in body.match_indices('@') {
        let rest = &body[index + 1..];
        let name: String = rest
            .chars()
            .take_while(|character| {
                character.is_alphanumeric() || *character == '_' || *character == '.'
            })
            .collect();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn binding_sha256(request: &Request, source: &[u8], target: &[u8]) -> Result<String> {
    let mut attributes = request.attributes.clone();
    attributes.sort();
    let mut externals = request.permitted_externals.clone();
    externals.sort();
    let canonical = json!({
        "schema": SCHEMA,
        "profile": PROFILE,
        "source": {"sha256": sha256(source), "entry": request.source_module.entry,
                   "triple": request.source_module.triple, "data_layout": request.source_module.data_layout},
        "target": {"sha256": sha256(target), "entry": request.target_module.entry,
                   "triple": request.target_module.triple, "data_layout": request.target_module.data_layout},
        "relation": request.relation,
        "direction": request.direction,
        "arguments": request.arguments,
        "result": request.result,
        "calling_convention": request.calling_convention,
        "attributes": attributes,
        "input_domain": request.input_domain,
        "poison_policy": request.poison_policy,
        "permitted_externals": externals,
    });
    let bytes = serde_json::to_vec(&canonical)?;
    Ok(sha256(&bytes))
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/validation/llvm_pair/fixtures")
            .join(name)
    }

    fn request() -> Request {
        let raw = fs::read(fixture("pair.json")).unwrap();
        serde_json::from_slice(&raw).unwrap()
    }

    fn module(name: &str) -> String {
        fs::read_to_string(fixture(name)).unwrap()
    }

    fn reasons(source: &str, target: &str) -> Vec<String> {
        let request = request();
        let mut reasons = Vec::new();
        for (side, name, text) in [
            ("source", &request.source_module, source),
            ("target", &request.target_module, target),
        ] {
            reasons.extend(module_reasons(side, name, text.as_bytes(), &request));
        }
        reasons
    }

    /// The fixture pair admits and binds both modules.
    #[test]
    fn the_fixture_pair_admits() {
        let request = request();
        let source = module("source.ll");
        let target = module("target.ll");
        assert!(reasons(&source, &target).is_empty());
        let binding = binding_sha256(&request, source.as_bytes(), target.as_bytes()).unwrap();
        assert_eq!(binding.len(), 64);
    }

    /// A loop token refuses before any check.
    #[test]
    fn a_loop_refuses() {
        let source =
            module("source.ll").replace("  ret i64", "  br label %again\nagain:\n  ret i64");
        let found = reasons(&source, &module("target.ll"));
        assert!(
            found.iter().any(|reason| reason.contains("loop token br")),
            "{found:?}"
        );
    }

    /// A memory token refuses before any check.
    #[test]
    fn a_memory_access_refuses() {
        let source = module("source.ll").replace("  ret i64", "  %p = alloca i64\n  ret i64");
        let found = reasons(&source, &module("target.ll"));
        assert!(
            found
                .iter()
                .any(|reason| reason.contains("memory token alloca")),
            "{found:?}"
        );
    }

    /// An external call outside the permitted set refuses.
    #[test]
    fn an_unresolved_external_refuses() {
        let source =
            module("source.ll").replace("  ret i64", "  %v = call i64 @decode(i64 %a)\n  ret i64");
        let found = reasons(&source, &module("target.ll"));
        assert!(
            found
                .iter()
                .any(|reason| reason.contains("external decode")),
            "{found:?}"
        );
    }

    /// A changed triple refuses against its declaration.
    #[test]
    fn a_changed_triple_refuses() {
        let source = module("source.ll").replace("aarch64", "x86_64");
        let found = reasons(&source, &module("target.ll"));
        assert!(
            found.iter().any(|reason| reason.contains("triple x86_64")),
            "{found:?}"
        );
    }

    /// A changed input domain moves the binding.
    #[test]
    fn a_changed_input_domain_moves_the_binding() {
        let source = module("source.ll");
        let target = module("target.ll");
        let mut request = request();
        let before = binding_sha256(&request, source.as_bytes(), target.as_bytes()).unwrap();
        request.input_domain = "All pairs of i64 values except zero".to_owned();
        let after = binding_sha256(&request, source.as_bytes(), target.as_bytes()).unwrap();
        assert_ne!(before, after);
    }
}
