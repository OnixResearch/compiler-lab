//! Admission for caller-supplied LLVM IR pairs.
//!
//! This lane reads one versioned request and binds both modules.
//! The first profile admits loop-free, memory-free integer functions.
//! It refuses unsupported mappings and externals before any check.
//! No independent pair checker exists on this host, so the relation stays unproved.

use super::sentence;
use super::llvm_translation::alive;
use super::llvm_translation::Verdict;
use super::{CommonOptions, Outcome, Session, hash_file, process_passed, tools};
use crate::process::ProcessStatus;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SCHEMA: u64 = 1;
const KIND: &str = "compiler-lab-llvm-pair-request";
const PROFILE: &str = "llvm-pair-v1";
const BITCODE_MAGIC: [u8; 4] = [0x42, 0x43, 0xc0, 0xde];
const INTEGER_TYPES: [&str; 6] = ["i1", "i8", "i16", "i32", "i64", "i128"];
const LOOP_TOKENS: [&str; 6] = ["br", "switch", "phi", "indirectbr", "invoke", "callbr"];
const ATTRIBUTES: [&str; 4] = ["nounwind", "noundef", "signext", "zeroext"];
const VALUE_ATTRIBUTES: [&str; 3] = ["noundef", "signext", "zeroext"];
const FUNCTION_ATTRIBUTES: [&str; 1] = ["nounwind"];
const SYMBOLIC_VALUES: [&str; 2] = ["poison", "undef"];
const VALUE_CONSTRAINTS: [&str; 2] = ["range", "nofpclass"];
const POISON_FLAGS: [&str; 9] = [
    "nuw", "nsw", "exact", "disjoint", "nneg", "samesign", "nnan", "ninf", "fast",
];
const UNSUPPORTED_FLOAT_FLAGS: [&str; 5] = ["contract", "nsz", "arcp", "reassoc", "afn"];
const SHIFT_OPERATIONS: [&str; 3] = ["shl", "lshr", "ashr"];
const SATURATING_SHIFT_INTRINSICS: [&str; 2] = ["llvm.sshl.sat", "llvm.ushl.sat"];
const DIVISION_OPERATIONS: [&str; 4] = ["udiv", "sdiv", "urem", "srem"];
const FLOAT_BINARY_OPERATIONS: [&str; 5] = ["fadd", "fsub", "fmul", "fdiv", "frem"];
const FLOAT_WIDTH_CONVERSIONS: [&str; 2] = ["fptrunc", "fpext"];
const POISON_INTRINSICS: [&str; 3] = ["llvm.abs", "llvm.ctlz", "llvm.cttz"];
const FLOAT_MIN_MAX_INTRINSICS: [&str; 6] = [
    "llvm.minnum",
    "llvm.maxnum",
    "llvm.minimum",
    "llvm.maximum",
    "llvm.minimumnum",
    "llvm.maximumnum",
];
const FLOAT_UNARY_INTRINSICS: [&str; 10] = [
    "llvm.floor",
    "llvm.ceil",
    "llvm.trunc",
    "llvm.round",
    "llvm.roundeven",
    "llvm.rint",
    "llvm.nearbyint",
    "llvm.canonicalize",
    "llvm.exp",
    "llvm.exp2",
];
const FLOAT_FINITE_INTRINSICS: [&str; 2] = ["llvm.sin", "llvm.cos"];
const FLOAT_NONNEGATIVE_INTRINSICS: [&str; 4] =
    ["llvm.sqrt", "llvm.log", "llvm.log2", "llvm.log10"];
const UNSUPPORTED_INTRINSICS: [&str; 19] = [
    "llvm.assume",
    "llvm.experimental.widenable.condition",
    "llvm.allow.runtime.check",
    "llvm.allow.ubsan.check",
    "llvm.readcyclecounter",
    "llvm.readsteadycounter",
    "llvm.read_register",
    "llvm.read_volatile_register",
    "llvm.write_register",
    "llvm.sdiv.fix",
    "llvm.udiv.fix",
    "llvm.smul.fix",
    "llvm.umul.fix",
    "llvm.lround",
    "llvm.llround",
    "llvm.lrint",
    "llvm.llrint",
    "llvm.fmuladd",
    "llvm.powi",
];
const VECTOR_INDEX_OPERATIONS: [&str; 2] = ["extractelement", "insertelement"];
const UNSUPPORTED_CONVERSIONS: [&str; 3] = ["fptosi", "fptoui", "ptrtoint"];
const MEMORY_TOKENS: [&str; 20] = [
    "load",
    "store",
    "alloca",
    "getelementptr",
    "memset",
    "memcpy",
    "memmove",
    "atomicrmw",
    "cmpxchg",
    "fence",
    "gather",
    "scatter",
    "expandload",
    "compressstore",
    "va_arg",
    "va_start",
    "va_copy",
    "va_end",
    "stacksave",
    "stackrestore",
];
const UNPROVED_DETAIL: &str =
    "The pair admission holds, but this host has no independent LLVM pair checker.";

#[derive(clap::Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Caller-supplied pair request JSON
    #[arg(long)]
    pub request: Option<PathBuf>,
    /// Replay a retained pair and its copied modules
    #[arg(long)]
    pub replay: Option<PathBuf>,
    /// Pinned alive2 checker for the requested relation
    #[arg(long)]
    pub alive_tv: Option<PathBuf>,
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
    /// A declared control that this pair must refute
    #[serde(default)]
    control: Option<String>,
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
    obligation: String,
    reasons: Vec<String>,
    modules: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replay: Option<Value>,
    /// The retained bundle that this run replayed, when it replayed one.
    #[serde(skip_serializing_if = "Option::is_none")]
    replay_of: Option<std::path::PathBuf>,
    /// The pinned checker verdict on the retained modules, when one ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    checker: Option<Value>,
    /// The fresh counterexample replay, when the checker refuted the relation.
    #[serde(skip_serializing_if = "Option::is_none")]
    checker_replay: Option<Value>,
    trust_boundary: &'static str,
}

pub fn run(options: Options) -> Result<bool> {
    let session = options.common.session()?;
    ensure!(
        options.request.is_some() != options.replay.is_some(),
        "Name either --request or --replay"
    );
    let (raw, request_path, _root, source_path, target_path) = if let Some(retained) =
        &options.replay
    {
        let retained_request = retained.join("request.json");
        (
            fs::read(&retained_request).map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    anyhow::anyhow!(
                        "The retained request is absent at {}",
                        retained_request.display()
                    )
                } else {
                    anyhow::Error::new(error).context(format!(
                        "The retained request is unreadable at {}",
                        retained_request.display()
                    ))
                }
            })?,
            retained_request,
            retained.clone(),
            retained.join("source/module.ll"),
            retained.join("target/module.ll"),
        )
    } else {
        let supplied = options
            .request
            .clone()
            .context("The pair request is absent")?;
        let root = supplied
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let raw = fs::read(&supplied)
            .with_context(|| format!("Cannot read the pair request at {}", supplied.display()))?;
        let parsed: Request = serde_json::from_slice(&raw)
            .with_context(|| format!("Cannot parse the pair request at {}", supplied.display()))?;
        (
            raw,
            supplied,
            root.clone(),
            root.join(&parsed.source_module.path),
            root.join(&parsed.target_module.path),
        )
    };
    let request: Request = serde_json::from_slice(&raw)
        .with_context(|| format!("Cannot parse the pair request at {}", request_path.display()))?;
    ensure!(
        request.schema == SCHEMA,
        "The pair request at {} names schema {}, and this lane needs {SCHEMA}",
        request_path.display(),
        request.schema
    );
    ensure!(
        request.kind == KIND,
        "The pair request at {} names kind {}, and this lane needs {KIND}",
        request_path.display(),
        request.kind
    );

/// Read one module, and name an absent file without an OS tail.
fn read_module(path: &Path, role: &str) -> Result<Vec<u8>> {
    fs::read(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!("The {role} module is absent at {}", path.display())
        } else {
            anyhow::Error::new(error).context(format!(
                "The {role} module is unreadable at {}",
                path.display()
            ))
        }
    })
}

    let source = read_module(&source_path, "source")?;
    let target = read_module(&target_path, "target")?;
    if let Some(retained) = &options.replay {
        let retained_binding = retained.join("binding.json");
        let binding_bytes = fs::read(&retained_binding).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                anyhow::anyhow!(
                    "The retained binding is absent at {}",
                    retained_binding.display()
                )
            } else {
                anyhow::Error::new(error).context(format!(
                    "The retained binding is unreadable at {}",
                    retained_binding.display()
                ))
            }
        })?;
        let saved: Value = serde_json::from_slice(&binding_bytes).with_context(|| {
            format!(
                "The retained binding does not decode at {}",
                retained_binding.display()
            )
        })?;
        let current = binding_sha256(&request, &source, &target)?;
        ensure!(
            saved["profile"] == PROFILE,
            "The retained binding at {} names profile {}, and this lane needs {PROFILE}",
            retained.display(),
            saved["profile"]
        );
        let request_differs = saved["request_sha256"]
            .as_str()
            .is_some_and(|recorded| recorded != request_sha256(&request));
        let modules_differ = saved["modules_sha256"]
            .as_str()
            .is_some_and(|recorded| recorded != modules_sha256(&source, &target));
        ensure!(
            saved["binding_sha256"] == current.as_str(),
            binding_difference_detail(request_differs, modules_differ)
        );
    }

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
    if request.input_domain != "all-u64-pairs" {
        reasons.push("This profile checks the all-u64-pairs domain only".to_owned());
    }
    reasons.extend(relation_reasons(&request));
    reasons.extend(request_reasons(&request));

    for (side, module, bytes) in [
        ("source", &request.source_module, &source),
        ("target", &request.target_module, &target),
    ] {
        let mut module_reasons_list = module_reasons(side, module, bytes, &request);
        if request.poison_policy == "preserve-symbolic" {
            // The symbolic profile admits the shapes the native replay alone
            // refuses, and skips that replay. The profile-shape refusals stay.
            module_reasons_list.retain(|reason| !reason.contains("native replay"));
        }
        reasons.extend(module_reasons_list);
    }

    reasons.extend(shape_reasons(&request));
    let binding = binding_sha256(&request, &source, &target)?;
    let mut report = Report {
        schema: SCHEMA,
        kind: KIND,
        profile: PROFILE,
        outcome: Outcome::Unsupported,
        detail: UNPROVED_DETAIL.to_owned(),
        binding_sha256: binding.clone(),
        obligation: obligation(&request),
        reasons: reasons.clone(),
        replay: None,
        replay_of: options.replay.clone(),
        checker: None,
        checker_replay: None,
        modules: vec![
            json!({"side": "source", "path": request.source_module.path,
                   "blake3": hash_file(&source_path)?, "entry": request.source_module.entry}),
            json!({"side": "target", "path": request.target_module.path,
                   "blake3": hash_file(&target_path)?, "entry": request.target_module.entry}),
        ],
        trust_boundary: "The caller supplies both modules and the relation. The caller owns their correctness.",
    };
    session.write("request.json", &request)?;
    fs::create_dir_all(session.root.join("source"))?;
    fs::create_dir_all(session.root.join("target"))?;
    fs::write(session.root.join("source/module.ll"), &source)?;
    fs::write(session.root.join("target/module.ll"), &target)?;
    session.write(
        "binding.json",
        &json!({
            "schema": SCHEMA,
            "profile": PROFILE,
            "binding_sha256": binding,
            "request_sha256": request_sha256(&request),
            "modules_sha256": modules_sha256(&source, &target),
            "reasons": reasons,
        }),
    )?;
    if !report.reasons.is_empty() {
        report.detail = sentence(format!(
            "The pair admission refused the request: {}",
            report.reasons[0]
        ));
        return session.finish(&report, false);
    }
    let mut session = session;
    let replay = if request.poison_policy == "preserve-symbolic" {
        json!({
            "outcome": "symbolic",
            "reason": "The poison policy preserves symbolic witnesses, and this profile runs no native replay.",
        })
    } else {
        replay(&mut session, &request, &source_path, &target_path)?
    };
    report.replay = Some(replay.clone());
    if let Some(alive_tv) = &options.alive_tv {
        let checker = check_relation(
            &mut session,
            &request,
            alive_tv,
            &source_path,
            &target_path,
            &source,
            &target,
        )?;
        report.checker = Some(checker.clone());
        if let Some(control) = &request.control {
            let refuted = checker["outcome"] == json!("refuted");
            let mut fresh = None;
            if refuted && let Some(pair) = checker_counterexample(&checker) {
                let replayed =
                    replay_counterexample(&mut session, &request, &source_path, &target_path, &pair)?;
                report.checker_replay = Some(replayed.clone());
                fresh = Some(replayed);
            }
            report.checker_replay = fresh;
            let refused = refuted || replay["outcome"] == json!("disagreement");
            report.outcome = if refused { Outcome::Pass } else { Outcome::Fail };
            report.detail = control_detail(control, refuted);
            return session.finish(&report, refused);
        }
        match checker["outcome"].as_str() {
            Some("sound") => {
                report.outcome = Outcome::Pass;
                report.detail = sentence(format!(
                    "The pinned checker verifies the {} on the retained modules",
                    request.relation
                ));
            }
            Some("refuted") => {
                report.outcome = Outcome::Fail;
                let witness = checker["directions"]
                    .as_array()
                    .and_then(|directions| directions.iter().find(|record| {
                        record["verdict"] == json!(Verdict::CounterexampleUnreproduced)
                    }))
                    .map(|record| record["witness_kind"].clone())
                    .unwrap_or(json!("none"));
                if witness == json!("symbolic") {
                    report.detail = sentence(
                        "The checker refuted the relation with a symbolic input witness, and this lane keeps it symbolic"
                            .to_owned(),
                    );
                } else {
                    let pair = checker_counterexample(&checker);
                    match pair {
                        Some(pair) => {
                            let fresh = replay_counterexample(
                                &mut session,
                                &request,
                                &source_path,
                                &target_path,
                                &pair,
                            )?;
                            report.checker_replay = Some(fresh.clone());
                            report.detail = match fresh["outcome"].as_str() {
                                Some("defined-disagreement") => sentence(format!(
                                    "The checker refuted the relation, and the counterexample {pair:?} reproduced as a defined-output disagreement"
                                )),
                                Some("target-crash") => sentence(format!(
                                    "The checker refuted the relation, and the target crashed at the counterexample {pair:?}"
                                )),
                                Some("timeout") => sentence(format!(
                                    "The checker refuted the relation, and the counterexample {pair:?} replay timed out"
                                )),
                                _ => sentence(format!(
                                    "The checker refuted the relation, and the counterexample {pair:?} did not reproduce on the retained modules"
                                )),
                            };
                        }
                        None => {
                            report.detail = sentence(
                                "The checker refuted the relation without a concrete counterexample"
                                    .to_owned(),
                            );
                        }
                    }
                }
            }
            Some("unproved") => {
                report.outcome = Outcome::Unverified;
                report.detail =
                    sentence("The checker did not prove the requested relation".to_owned());
            }
            _ => {
                report.outcome = Outcome::Unsupported;
                report.detail =
                    sentence("The checker could not check the requested relation".to_owned());
            }
        }
        return session.finish(&report, report.outcome == Outcome::Pass);
    }
    if replay["outcome"] == json!("symbolic") {
        report.outcome = Outcome::Unverified;
        report.detail = sentence(
            "The poison policy preserves symbolic witnesses, and no checker ran".to_owned(),
        );
        return session.finish(&report, false);
    }
    if let Some(control) = &request.control
        && matches!(
            replay["outcome"].as_str(),
            Some("agreement" | "disagreement")
        )
    {
        return finish_control(session, &report, &replay, control);
    }
    match replay["outcome"].as_str() {
        Some("disagreement") => {
            let sample = replay["samples"]
                .as_array()
                .and_then(|samples| samples.iter().find(|sample| sample["agree"] == false));
            report.outcome = Outcome::Fail;
            report.detail = match sample {
                Some(sample) => {
                    let input = sample["input"]
                        .as_array()
                        .map(|words| {
                            words
                                .iter()
                                .map(|word| word.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    format!(
                        "The modules disagree at input ({input}): source {}, target {}",
                        sample["source"], sample["target"]
                    )
                }
                None => "The modules disagree on one boundary input pair".to_owned(),
            };
        }
        Some("agreement") => {
            report.outcome = Outcome::Unverified;
            let pairs = replay["samples"].as_array().map_or(0, Vec::len);
            report.detail = agreement_detail(&request.relation, pairs);
        }
        Some("timeout") => {
            report.outcome = Outcome::Timeout;
            report.detail = stopped_detail(&replay, "process timeout");
        }
        Some("storage_limit") => {
            report.outcome = Outcome::StorageLimit;
            report.detail = stopped_detail(&replay, "storage limit");
        }
        Some("invalid_output") => {
            report.outcome = Outcome::HarnessError;
            report.detail = replay["detail"]
                .as_str()
                .unwrap_or("The replay output is invalid.")
                .to_owned();
        }
        Some("unavailable") => {
            report.outcome = Outcome::Unavailable;
            report.detail = "The replay needs a Clang binary, and this host names none.".to_owned();
        }
        _ => {
            report.outcome = Outcome::Unsupported;
            report.detail = build_failure_detail(&replay);
        }
    }
    session.finish(&report, false)
}

/// The report outcome for a failed replay process.
fn failure_name(status: &ProcessStatus) -> &'static str {
    match status {
        ProcessStatus::Timeout => "timeout",
        ProcessStatus::StorageLimit => "storage_limit",
        _ => "unsupported",
    }
}

/// A control claim says declared, not injected.
fn control_detail(control: &str, refused: bool) -> String {
    if refused {
        format!("The declared control {control} was refuted as expected.")
    } else {
        format!("The declared control {control} changed no boundary result.")
    }
}

/// A declared control must refute the pair.
fn finish_control(
    session: Session,
    report: &Report,
    replay: &Value,
    control: &str,
) -> Result<bool> {
    let mut report = report.clone();
    let refused = replay["outcome"] == "disagreement";
    report.outcome = if refused {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    report.detail = control_detail(control, refused);
    session.finish(&report, refused)
}

/// A control claim says declared, not injected.
#[test]
fn a_control_claim_says_declared() {
    assert_eq!(
        control_detail("anything", true),
        "The declared control anything was refuted as expected."
    );
    assert_eq!(
        control_detail("anything", false),
        "The declared control anything changed no boundary result."
    );
}

/// The boundary input pairs that the executable replay compares.
pub(super) fn boundary_pairs() -> Vec<[u64; 2]> {
    let words = [0_u64, 1, 1 << 63, u64::MAX];
    let mut pairs = Vec::new();
    for first in words {
        for second in words {
            pairs.push([first, second]);
        }
    }
    pairs
}

fn replay(
    session: &mut Session,
    request: &Request,
    source_path: &Path,
    target_path: &Path,
) -> Result<Value> {
    let Ok(clang) = tools::locate(None, "clang") else {
        return Ok(json!({"outcome": "unavailable"}));
    };
    let pairs = boundary_pairs();
    let mut outputs = Vec::with_capacity(2);
    let mut identities = Vec::with_capacity(2);
    for (label, module, entry) in [
        ("source", source_path, request.source_module.entry.as_str()),
        ("target", target_path, request.target_module.entry.as_str()),
    ] {
        let mut harness = String::from(
            "#include <stdint.h>\n#include <inttypes.h>\n#include <stdio.h>\nextern uint64_t ",
        );
        harness.push_str(entry);
        harness.push_str("(uint64_t, uint64_t);\nint main(void) {\n");
        for pair in &pairs {
            harness.push_str(&format!(
                "  printf(\"%\" PRIu64 \"\\n\", {}(UINT64_C({}), UINT64_C({})));\n",
                entry, pair[0], pair[1]
            ));
        }
        harness.push_str("  return 0;\n}\n");
        let harness_path = session.root.join(format!("replay-{label}.c"));
        fs::write(&harness_path, harness)?;
        let binary = session.root.join(format!("replay-{label}"));
        let mut command = Command::new(&clang);
        command
            .arg("-O2")
            .arg("-Wno-override-module")
            .arg(module)
            .arg(&harness_path)
            .arg("-o")
            .arg(&binary);
        let compiled = session.run(&format!("llvm-pair-{label}-compile"), &mut command)?;
        if !process_passed(&compiled) {
            return Ok(
                json!({"outcome": failure_name(&compiled.status), "stage": label,
                "compile": compiled}),
            );
        }
        identities.push(json!({
            "side": label,
            "entry": entry,
            "driver": hash_file(&harness_path)?,
            "binary": hash_file(&binary)?,
            "module": hash_file(module)?,
        }));
        let executed = session.run(
            &format!("llvm-pair-{label}-execute"),
            &mut Command::new(&binary),
        )?;
        if !process_passed(&executed) {
            return Ok(
                json!({"outcome": failure_name(&executed.status), "stage": label,
                "execute": executed}),
            );
        }
        outputs.push(executed);
    }
    let mut values = Vec::with_capacity(outputs.len());
    for (side, executed) in ["source", "target"].into_iter().zip(&outputs) {
        match replay_values(side, &executed.stdout, pairs.len()) {
            Ok(parsed) => values.push(parsed),
            Err(error) => {
                return Ok(json!({
                    "outcome": "invalid_output",
                    "stage": side,
                    "detail": sentence(format!("{error:#}")),
                    "execute": executed,
                    "identities": identities,
                    "tool": clang,
                }));
            }
        }
    }
    let mut samples = Vec::with_capacity(pairs.len());
    for (index, pair) in pairs.iter().enumerate() {
        let (source, source_word) = values[0][index];
        let (target, target_word) = values[1][index];
        samples.push(
            json!({"input": pair, "source": source, "target": target, "agree": source_word == target_word}),
        );
    }
    let disagreement = samples
        .iter()
        .find(|sample| sample["agree"] == false)
        .map(|sample| sample["input"].clone());
    Ok(
        json!({"outcome": if disagreement.is_some() { "disagreement" } else { "agreement" },
        "samples": samples, "identities": identities, "tool": clang}),
    )
}

/// Run the pinned checker on the exact retained modules in the requested
/// direction. Equivalence needs both directions to read as sound.
fn check_relation(
    session: &mut Session,
    request: &Request,
    checker: &Path,
    source_path: &Path,
    target_path: &Path,
    source: &[u8],
    target: &[u8],
) -> Result<Value> {
    let directions: Vec<(&str, &Path, &Path, &[u8], &str)> = match request.direction.as_str() {
        "both" => vec![
            (
                "source-to-target",
                source_path,
                target_path,
                source,
                request.source_module.entry.as_str(),
            ),
            (
                "target-to-source",
                target_path,
                source_path,
                target,
                request.target_module.entry.as_str(),
            ),
        ],
        "target-to-source" => vec![(
            "target-to-source",
            target_path,
            source_path,
            target,
            request.target_module.entry.as_str(),
        )],
        _ => vec![(
            "source-to-target",
            source_path,
            target_path,
            source,
            request.source_module.entry.as_str(),
        )],
    };
    let mut records = Vec::new();
    let mut all_sound = true;
    let mut any_refuted = false;
    for (direction, first, second, first_ir, first_entry) in directions {
        let mut command = Command::new(checker);
        command.arg(first).arg(second);
        // The exclude policy bounds the obligation to concrete inputs, so the
        // checker skips undef and poison inputs. The preserve-symbolic policy
        // keeps them in the obligation.
        if request.poison_policy == "exclude" {
            command.arg("--disable-undef-input");
            command.arg("--disable-poison-input");
        }
        command.arg("--smt-to=120000");
        let label = format!("llvm-pair-checker-{direction}");
        let output = session.run(&label, &mut command)?;
        let verdict = alive::classify(&output, false);
        let checker_text = String::from_utf8_lossy(output.stdout.as_bytes()).to_string();
        let counterexample = if verdict == Verdict::CounterexampleUnreproduced {
            alive::counterexample(
                &String::from_utf8_lossy(first_ir),
                &checker_text,
                first_entry,
            )
        } else {
            None
        };
        let witness_kind = if counterexample.is_some() {
            "concrete"
        } else if verdict == Verdict::CounterexampleUnreproduced
            && checker_text.contains("Example:")
        {
            // The witness holds a poison or undef input, which no concrete
            // replay can fabricate.
            "symbolic"
        } else {
            "none"
        };
        all_sound &= verdict == Verdict::Correct;
        any_refuted |= verdict == Verdict::CounterexampleUnreproduced;
        records.push(json!({
            "direction": direction, "verdict": verdict, "counterexample": counterexample,
            "witness_kind": witness_kind, "process": output,
        }));
    }
    let outcome = if all_sound {
        "sound"
    } else if any_refuted {
        "refuted"
    } else {
        "unproved"
    };
    Ok(json!({"outcome": outcome, "directions": records, "tool": checker}))
}

/// The first concrete counterexample the checker reported, if one exists.
fn checker_counterexample(checker: &Value) -> Option<[u64; 2]> {
    checker["directions"]
        .as_array()?
        .iter()
        .find_map(|record| {
            let values = record["counterexample"].as_array()?;
            Some((
                values.first().and_then(Value::as_u64)?,
                values.get(1).and_then(Value::as_u64)?,
            ))
        })
        .map(|(first, second)| [first, second])
}

/// Replay one concrete counterexample pair on both retained modules.
fn replay_counterexample(
    session: &mut Session,
    request: &Request,
    source_path: &Path,
    target_path: &Path,
    pair: &[u64; 2],
) -> Result<Value> {
    let Ok(clang) = tools::locate(None, "clang") else {
        return Ok(json!({"outcome": "unavailable"}));
    };
    let mut outputs = Vec::with_capacity(2);
    for (label, module, entry) in [
        ("source", source_path, request.source_module.entry.as_str()),
        ("target", target_path, request.target_module.entry.as_str()),
    ] {
        let harness = format!(
            "#include <stdint.h>\n#include <inttypes.h>\n#include <stdio.h>\nextern uint64_t {}(uint64_t, uint64_t);\nint main(void) {{\n  printf(\"%\" PRIu64 \"\\n\", {}(UINT64_C({}), UINT64_C({})));\n  return 0;\n}}\n",
            entry, entry, pair[0], pair[1]
        );
        let harness_path = session.root.join(format!("counterexample-{label}.c"));
        fs::write(&harness_path, harness)?;
        let binary = session.root.join(format!("counterexample-{label}"));
        let mut command = Command::new(&clang);
        command
            .arg("-O2")
            .arg("-Wno-override-module")
            .arg(module)
            .arg(&harness_path)
            .arg("-o")
            .arg(&binary);
        let compiled = session.run(
            &format!("llvm-pair-counterexample-{label}-compile"),
            &mut command,
        )?;
        if !process_passed(&compiled) {
            return Ok(
                json!({"outcome": failure_name(&compiled.status), "stage": label, "compile": compiled}),
            );
        }
        let executed = session.run(
            &format!("llvm-pair-counterexample-{label}-execute"),
            &mut Command::new(&binary),
        )?;
        if !process_passed(&executed) {
            let kind = if executed.status == ProcessStatus::Timeout {
                "timeout"
            } else if label == "target" {
                // The target crashed on the counterexample: the witness of the
                // undefined behavior reproduced as a process failure.
                "target-crash"
            } else {
                "source-crash"
            };
            return Ok(
                json!({"outcome": kind, "stage": label, "execute": executed,
                "disagreement": kind == "target-crash", "tool": clang}),
            );
        }
        outputs.push(executed.stdout.trim().to_owned());
    }
    Ok(json!({
        "outcome": if outputs[0] != outputs[1] { "defined-disagreement" } else { "agreement" },
        "input": pair,
        "source": outputs[0], "target": outputs[1],
        "disagreement": outputs[0] != outputs[1],
        "tool": clang,
    }))
}

fn replay_values<'a>(side: &str, stdout: &'a str, expected: usize) -> Result<Vec<(&'a str, u64)>> {
    let mut values = Vec::with_capacity(expected);
    for (index, line) in stdout.lines().enumerate() {
        ensure!(
            index < expected,
            "The {side} replay returned more than {expected} output records."
        );
        ensure!(
            !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit()),
            "The {side} replay output record {} is not an unsigned decimal integer.",
            index + 1
        );
        let value = line.parse::<u64>().map_err(|_| {
            anyhow::anyhow!(
                "The {side} replay output record {} is outside the u64 range.",
                index + 1
            )
        })?;
        values.push((line, value));
    }
    ensure!(
        values.len() == expected,
        "The {side} replay returned {} output records, but expected {expected}.",
        values.len()
    );
    Ok(values)
}

fn request_reasons(request: &Request) -> Vec<String> {
    let mut reasons = Vec::new();
    if request.calling_convention != "ccc" {
        reasons.push("This profile reads the ccc calling convention only".to_owned());
    }
    for attribute in &request.attributes {
        if !ATTRIBUTES.contains(&attribute.as_str()) {
            reasons.push(format!("The attribute {attribute} is not supported"));
        }
    }
    reasons.extend(control_reasons(request));
    reasons
}

fn control_reasons(request: &Request) -> Vec<String> {
    match request.control.as_deref() {
        None => Vec::new(),
        Some(name) if name.trim().is_empty() => vec!["The control name is empty".to_owned()],
        Some(_) => Vec::new(),
    }
}

/// A stopped process names its stage too.
fn stopped_detail(replay: &Value, limit: &str) -> String {
    format!(
        "The {} stage stopped at the {limit}.",
        replay["stage"].as_str().unwrap_or("unknown")
    )
}

/// A build failure names its stage and its first error line.
fn build_failure_detail(replay: &Value) -> String {
    let stage = replay["stage"].as_str().unwrap_or("unknown");
    let first = replay["compile"]["stderr"]
        .as_str()
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default()
        .trim();
    if first.is_empty() {
        format!("The {stage} module did not build or link.")
    } else {
        format!("The {stage} module did not build or link: {first}")
    }
}

/// Agreement is not a refinement.
fn agreement_detail(relation: &str, pairs: usize) -> String {
    if relation == "refinement" {
        format!(
            "Both modules agree on {pairs} boundary input pairs. Agreement does not establish a refinement. No relation checker ran."
        )
    } else {
        format!("Both modules agree on {pairs} boundary input pairs. No relation checker ran.")
    }
}

fn relation_reasons(request: &Request) -> Vec<String> {
    match (request.relation.as_str(), request.direction.as_str()) {
        ("equivalence", "both") => Vec::new(),
        ("equivalence", _) => vec!["An equivalence request needs both directions".to_owned()],
        ("refinement", "source-to-target") | ("refinement", "target-to-source") => Vec::new(),
        ("refinement", _) => vec!["A refinement request names one direction".to_owned()],
        _ => vec!["The relation is not equivalence or refinement".to_owned()],
    }
}

fn obligation(request: &Request) -> String {
    let direction = match request.direction.as_str() {
        "both" => "both directions".to_owned(),
        "source-to-target" => "source to target".to_owned(),
        "target-to-source" => "target to source".to_owned(),
        other => other.to_owned(),
    };
    format!("{direction} on 16 boundary pairs of one two-i64-to-i64 function")
}

fn shape_reasons(request: &Request) -> Vec<String> {
    if request.arguments == ["i64".to_owned(), "i64".to_owned()] && request.result == "i64" {
        return Vec::new();
    }
    vec!["This profile reads the two-i64-to-i64 shape only".to_owned()]
}

fn module_reasons(side: &str, module: &Module, bytes: &[u8], request: &Request) -> Vec<String> {
    let mut reasons = Vec::new();
    let Ok(text) = std::str::from_utf8(bytes) else {
        reasons.push(format!("The {side} module text is not UTF-8"));
        return reasons;
    };
    let declarations = match module_declarations(text) {
        Ok(declarations) => declarations,
        Err(error) => {
            reasons.push(format!(
                "The {side} module did not pass declaration admission. {error:#}"
            ));
            return reasons;
        }
    };
    if declarations.has_assembly {
        reasons.push(format!(
            "The {side} module contains assembly outside the scalar replay profile"
        ));
        return reasons;
    }
    let declares = declarations.definition_count;
    if declares != 1 {
        reasons.push(format!(
            "The {side} module holds {declares} function definitions"
        ));
        return reasons;
    }
    let Some(signature) = split_signature(declarations.definition) else {
        reasons.push(format!("The {side} definition has no readable signature"));
        return reasons;
    };
    if signature.entry.as_ref() != module.entry {
        reasons.push(format!(
            "The {side} entry names {} rather than {}",
            signature.entry, module.entry
        ));
    }
    if !signature
        .arguments
        .iter()
        .copied()
        .eq(request.arguments.iter().map(String::as_str))
    {
        reasons.push(format!(
            "The {side} argument types ({}) differ from the request ({})",
            signature.arguments.join(", "),
            request.arguments.join(", ")
        ));
    }
    if signature.result != request.result {
        reasons.push(format!(
            "The {side} result type {} differs from the requested {}",
            signature.result, request.result
        ));
    }
    if let Some(reason) = prefix_reason(side, signature.prefix) {
        reasons.push(reason);
    }
    if let Some(attribute) = signature.unsupported_parameter_attribute {
        reasons.push(format!(
            "The {side} parameter attribute {attribute} is outside the replay profile"
        ));
    }
    match function_attribute_reason(side, signature.suffix, &declarations.attribute_groups, None) {
        Ok(Some(reason)) => reasons.push(reason),
        Ok(None) => {}
        Err(error) => reasons.push(format!(
            "The {side} function attributes are unreadable: {error}"
        )),
    }
    if signature
        .arguments
        .iter()
        .any(|argument| argument.contains("ptr"))
        && !request.attributes.is_empty()
    {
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
    let triple = declarations.triple.as_ref();
    if triple != module.triple {
        reasons.push(format!(
            "The {side} triple {triple} differs from the declared {}",
            module.triple
        ));
    }
    let layout = declarations.data_layout.as_ref();
    if layout != module.data_layout {
        reasons.push(format!(
            "The {side} data layout {layout} differs from the declared {}",
            module.data_layout
        ));
    }
    let features = match scan_body(declarations.body) {
        Ok(features) => features,
        Err(error) => {
            reasons.push(format!("The {side} external name is unsupported. {error}"));
            return reasons;
        }
    };
    for (token, found) in LOOP_TOKENS.into_iter().zip(features.loops) {
        if found {
            reasons.push(format!("The {side} body holds the loop token {token}"));
        }
    }
    for (token, found) in MEMORY_TOKENS.into_iter().zip(features.memory) {
        if found {
            reasons.push(format!("The {side} body holds the memory token {token}"));
        }
    }
    for (value, found) in SYMBOLIC_VALUES.into_iter().zip(features.symbolic_values) {
        if found {
            reasons.push(format!(
                "The {side} body holds the symbolic value {value} outside the native replay profile"
            ));
        }
    }
    for (flag, found) in POISON_FLAGS.into_iter().zip(features.poison_flags) {
        if found {
            reasons.push(format!(
                "The {side} body uses the poison flag {flag} outside the native replay profile"
            ));
        }
    }
    for (flag, found) in UNSUPPORTED_FLOAT_FLAGS
        .into_iter()
        .zip(features.unsupported_float_flags)
    {
        if found {
            reasons.push(format!(
                "The {side} body uses the {flag} flag outside the native replay profile"
            ));
        }
    }
    for (constraint, found) in VALUE_CONSTRAINTS
        .into_iter()
        .zip(features.value_constraints)
    {
        if found {
            reasons.push(format!(
                "The {side} body uses a {constraint} constraint outside the native replay profile"
            ));
        }
    }
    for (operation, found) in SHIFT_OPERATIONS.into_iter().zip(features.unbounded_shifts) {
        if found {
            reasons.push(format!(
                "The {side} {operation} shift amount is outside the constant-bound native replay profile"
            ));
        }
    }
    for (intrinsic, found) in SATURATING_SHIFT_INTRINSICS
        .into_iter()
        .zip(features.unbounded_saturating_shifts)
    {
        if found {
            reasons.push(format!(
                "The {side} {intrinsic} shift amount is outside the constant-bound native replay profile"
            ));
        }
    }
    for (operation, found) in DIVISION_OPERATIONS
        .into_iter()
        .zip(features.unsafe_divisors)
    {
        if found {
            reasons.push(format!(
                "The {side} {operation} divisor is outside the safe-constant native replay profile"
            ));
        }
    }
    for (intrinsic, found) in POISON_INTRINSICS
        .into_iter()
        .zip(features.unsafe_intrinsics)
    {
        if found {
            reasons.push(format!(
                "The {side} {intrinsic} call is outside the constant-false poison-flag native replay profile"
            ));
        }
    }
    for (intrinsic, found) in FLOAT_MIN_MAX_INTRINSICS
        .into_iter()
        .zip(features.unsafe_float_min_max)
    {
        if found {
            reasons.push(format!(
                "The {side} {intrinsic} operands are outside the constant non-NaN scalar native replay profile"
            ));
        }
    }
    for (intrinsic, found) in FLOAT_UNARY_INTRINSICS
        .into_iter()
        .zip(features.unsafe_float_unary)
    {
        if found {
            reasons.push(format!(
                "The {side} {intrinsic} operand is outside the constant non-NaN scalar native replay profile"
            ));
        }
    }
    for (intrinsic, found) in FLOAT_FINITE_INTRINSICS
        .into_iter()
        .zip(features.unsafe_float_finite)
    {
        if found {
            reasons.push(format!(
                "The {side} {intrinsic} operand is outside the finite-constant scalar native replay profile"
            ));
        }
    }
    if features.unsafe_fma {
        reasons.push(format!(
            "The {side} llvm.fma operands are outside the finite-constant scalar native replay profile"
        ));
    }
    if features.unsafe_pow {
        reasons.push(format!(
            "The {side} llvm.pow operands need finite scalar constants with a nonnegative base or an integer exponent for native replay"
        ));
    }
    for (intrinsic, found) in FLOAT_NONNEGATIVE_INTRINSICS
        .into_iter()
        .zip(features.unsafe_float_nonnegative)
    {
        if found {
            reasons.push(format!(
                "The {side} {intrinsic} operand is outside the nonnegative-constant scalar native replay profile"
            ));
        }
    }
    for (operation, found) in FLOAT_BINARY_OPERATIONS
        .into_iter()
        .zip(features.unsafe_float_binary)
    {
        if found {
            let divisor = if matches!(operation, "fdiv" | "frem") {
                " and a nonzero divisor"
            } else {
                ""
            };
            reasons.push(format!(
                "The {side} {operation} operands need finite scalar constants{divisor} for native replay"
            ));
        }
    }
    for (operation, found) in FLOAT_WIDTH_CONVERSIONS
        .into_iter()
        .zip(features.unsafe_float_width)
    {
        if found {
            reasons.push(format!(
                "The {side} {operation} operand is outside the constant non-NaN float/double native replay profile"
            ));
        }
    }
    for (operation, found) in VECTOR_INDEX_OPERATIONS
        .into_iter()
        .zip(features.unbounded_vector_indices)
    {
        if found {
            reasons.push(format!(
                "The {side} {operation} index is outside the constant-bound native replay profile"
            ));
        }
    }
    for (operation, found) in UNSUPPORTED_CONVERSIONS
        .into_iter()
        .zip(features.unsupported_conversions)
    {
        if found {
            reasons.push(format!(
                "The {side} {operation} conversion is outside the native replay profile"
            ));
        }
    }
    for name in features.externals {
        if name.as_ref() != module.entry && !name.starts_with("llvm.") {
            reasons.push(format!(
                "The {side} external {name} has no native replay model"
            ));
            continue;
        }
        if let Some(declaration) = declarations
            .function_declarations
            .iter()
            .find(|declaration| declaration.name == name)
        {
            let mut constrained = false;
            for (constraint, found) in VALUE_CONSTRAINTS
                .into_iter()
                .zip(declaration.value_constraints)
            {
                if found {
                    constrained = true;
                    reasons.push(format!(
                        "The {side} declaration of {name} uses a {constraint} constraint outside the native replay profile"
                    ));
                }
            }
            if constrained {
                continue;
            }
            match function_attribute_reason(
                side,
                declaration.attributes,
                &declarations.attribute_groups,
                Some(name.as_ref()),
            ) {
                Ok(Some(reason)) => {
                    reasons.push(reason);
                    continue;
                }
                Ok(None) => {}
                Err(error) => {
                    reasons.push(format!(
                        "The {side} declaration of {name} has unreadable function attributes: {error}"
                    ));
                    continue;
                }
            }
        }
        if UNSUPPORTED_INTRINSICS.iter().any(|intrinsic| {
            name.as_ref() == *intrinsic
                || name
                    .strip_prefix(*intrinsic)
                    .is_some_and(|suffix| suffix.starts_with('.'))
        }) {
            reasons.push(format!(
                "The {side} body uses {name} outside the native replay profile"
            ));
            continue;
        }
        if !request
            .permitted_externals
            .iter()
            .any(|allowed| allowed == name.as_ref())
        {
            reasons.push(format!("The {side} body calls the external {name}"));
        }
    }
    reasons
}

fn prefix_reason(side: &str, prefix: &str) -> Option<String> {
    let mut position = 0;
    loop {
        let word = match next_llvm_token(prefix, &mut position) {
            Ok(Some(LlvmToken::Word(word))) => word,
            Ok(None) => return None,
            _ => {
                return Some(format!(
                    "The {side} definition prefix is outside the ccc replay profile"
                ));
            }
        };
        match word {
            "ccc" | "external" | "dso_local" | "dso_preemptable" | "default" | "hidden"
            | "protected" => {}
            word if VALUE_ATTRIBUTES.contains(&word) => {}
            "cc" => match next_llvm_token(prefix, &mut position) {
                Ok(Some(LlvmToken::Word("0"))) => {}
                Ok(Some(LlvmToken::Word(value))) => {
                    return Some(format!(
                        "The {side} definition uses cc {value}, but this replay profile needs ccc"
                    ));
                }
                _ => {
                    return Some(format!(
                        "The {side} definition has no numeric calling convention after cc"
                    ));
                }
            },
            _ => {
                return Some(format!(
                    "The {side} definition prefix token {word} is outside the ccc replay profile"
                ));
            }
        }
    }
}

enum UnsupportedFunctionAttribute<'a> {
    Keyword(&'a str),
    String(&'a str),
}

impl UnsupportedFunctionAttribute<'_> {
    fn detail(&self, side: &str, declaration: Option<&str>) -> String {
        match (self, declaration) {
            (Self::Keyword(attribute), Some(name)) => format!(
                "The {side} declaration of {name} uses function attribute {attribute} outside the replay profile"
            ),
            (Self::String(attribute), Some(name)) => format!(
                "The {side} declaration of {name} uses function attribute string {attribute:?} outside the replay profile"
            ),
            (Self::Keyword(attribute), None) => {
                format!("The {side} function attribute {attribute} is outside the replay profile")
            }
            (Self::String(attribute), None) => format!(
                "The {side} function attribute string {attribute:?} is outside the replay profile"
            ),
        }
    }
}

struct AttributeGroup<'a> {
    id: u32,
    unsupported: Option<UnsupportedFunctionAttribute<'a>>,
}

fn attribute_group_id(text: &str, position: &mut usize) -> Result<u32> {
    let Some(LlvmToken::Word(id)) = next_llvm_token(text, position)? else {
        anyhow::bail!("An attribute group has no numeric identifier.");
    };
    id.parse()
        .context("An attribute group identifier is not a 32-bit unsigned integer.")
}

fn function_attribute_reason(
    side: &str,
    suffix: &str,
    groups: &[AttributeGroup<'_>],
    declaration: Option<&str>,
) -> Result<Option<String>> {
    let mut position = 0;
    while let Some(token) = next_llvm_token(suffix, &mut position)? {
        match token {
            LlvmToken::Word("align") => {
                ensure!(
                    matches!(
                        next_llvm_token(suffix, &mut position)?,
                        Some(LlvmToken::Word(value))
                            if value.bytes().all(|byte| byte.is_ascii_digit())
                    ),
                    "The function alignment is not a decimal integer."
                );
            }
            // Other header clauses follow the function attribute list.
            LlvmToken::Word(
                "section" | "partition" | "comdat" | "gc" | "prefix" | "prologue" | "personality",
            ) => return Ok(None),
            LlvmToken::Word(attribute) if FUNCTION_ATTRIBUTES.contains(&attribute) => {}
            LlvmToken::Word(attribute) => {
                return Ok(Some(
                    UnsupportedFunctionAttribute::Keyword(attribute).detail(side, declaration),
                ));
            }
            LlvmToken::Quoted(attribute) => {
                return Ok(Some(
                    UnsupportedFunctionAttribute::String(attribute).detail(side, declaration),
                ));
            }
            LlvmToken::Symbol(b'#') => {
                let id = attribute_group_id(suffix, &mut position)?;
                let index = groups
                    .binary_search_by_key(&id, |group| group.id)
                    .ok()
                    .with_context(|| format!("The function attribute group #{id} is absent."))?;
                if let Some(attribute) = &groups[index].unsupported {
                    return Ok(Some(attribute.detail(side, declaration)));
                }
            }
            LlvmToken::Symbol(b'{') => return Ok(None),
            LlvmToken::Metadata(_) => {}
            _ => anyhow::bail!("The function attribute list has unsupported syntax."),
        }
    }
    Ok(None)
}

fn read_attribute_group<'a>(text: &'a str, position: &mut usize) -> Result<AttributeGroup<'a>> {
    ensure!(
        matches!(
            next_llvm_token(text, position)?,
            Some(LlvmToken::Symbol(b'#'))
        ),
        "An attribute group has no identifier marker."
    );
    let id = attribute_group_id(text, position)?;
    ensure!(
        matches!(
            next_llvm_token(text, position)?,
            Some(LlvmToken::Symbol(b'='))
        ),
        "An attribute group has no equals sign."
    );
    ensure!(
        matches!(
            next_llvm_token(text, position)?,
            Some(LlvmToken::Symbol(b'{'))
        ),
        "An attribute group has no opening brace."
    );
    let mut unsupported = None;
    while let Some(token) = next_llvm_token(text, position)? {
        match token {
            LlvmToken::Symbol(b'}') => return Ok(AttributeGroup { id, unsupported }),
            LlvmToken::Word(attribute) if FUNCTION_ATTRIBUTES.contains(&attribute) => {}
            LlvmToken::Word(attribute) if unsupported.is_none() => {
                unsupported = Some(UnsupportedFunctionAttribute::Keyword(attribute));
            }
            LlvmToken::Quoted(attribute) if unsupported.is_none() => {
                unsupported = Some(UnsupportedFunctionAttribute::String(attribute));
            }
            LlvmToken::Symbol(b'{') => {
                anyhow::bail!("An attribute group has an unexpected opening brace.");
            }
            _ if unsupported.is_none() => {
                anyhow::bail!("An attribute group has unsupported syntax.");
            }
            _ => {}
        }
    }
    anyhow::bail!("An attribute group has no closing brace.")
}

struct ModuleSignature<'a> {
    entry: Cow<'a, str>,
    prefix: &'a str,
    suffix: &'a str,
    arguments: Vec<&'a str>,
    unsupported_parameter_attribute: Option<&'a str>,
    result: &'a str,
}

fn split_signature(definition: &str) -> Option<ModuleSignature<'_>> {
    let mut position = 0;
    if !matches!(
        next_llvm_token(definition, &mut position).ok()?,
        Some(LlvmToken::Word("define"))
    ) {
        return None;
    }
    let prefix_start = position;
    let mut result = None;
    let (entry, prefix, result) = loop {
        let token_start = position;
        match next_llvm_token(definition, &mut position).ok()? {
            Some(LlvmToken::Word(word)) => result = Some((word, token_start)),
            Some(LlvmToken::Global(spelling)) => {
                let (result, result_start) = result?;
                break (
                    decoded_llvm_string(spelling).ok()?,
                    &definition[prefix_start..result_start],
                    result,
                );
            }
            _ => return None,
        }
    };
    if !matches!(
        next_llvm_token(definition, &mut position).ok()?,
        Some(LlvmToken::Symbol(b'('))
    ) {
        return None;
    }
    let mut arguments = Vec::new();
    let mut unsupported_parameter_attribute = None;
    let mut expecting_type = true;
    let mut has_name = false;
    loop {
        match next_llvm_token(definition, &mut position).ok()? {
            Some(LlvmToken::Word(argument_type)) if expecting_type => {
                arguments.push(argument_type);
                expecting_type = false;
            }
            Some(LlvmToken::Word(attribute)) if !has_name => {
                if !VALUE_ATTRIBUTES.contains(&attribute) {
                    unsupported_parameter_attribute.get_or_insert(attribute);
                }
            }
            Some(LlvmToken::Symbol(b'%')) if !expecting_type && !has_name => {
                has_name = true;
            }
            Some(LlvmToken::Symbol(b',')) if !expecting_type => {
                expecting_type = true;
                has_name = false;
            }
            Some(LlvmToken::Symbol(b')')) if !expecting_type || arguments.is_empty() => break,
            _ => return None,
        }
    }
    Some(ModuleSignature {
        entry,
        prefix,
        suffix: &definition[position..],
        arguments,
        unsupported_parameter_attribute,
        result,
    })
}

#[derive(Default)]
struct ExternalDeclaration<'a> {
    name: Option<&'a str>,
    parentheses: usize,
    attributes_start: Option<usize>,
    value_constraints: [bool; VALUE_CONSTRAINTS.len()],
}

struct FunctionDeclaration<'a> {
    name: Cow<'a, str>,
    value_constraints: [bool; VALUE_CONSTRAINTS.len()],
    attributes: &'a str,
}

impl<'a> ExternalDeclaration<'a> {
    fn finish(self, text: &'a str, end: usize) -> Result<Option<FunctionDeclaration<'a>>> {
        let Some(start) = self.attributes_start else {
            return Ok(None);
        };
        let attributes = &text[start..end];
        if attributes.trim().is_empty() && !self.value_constraints.iter().any(|&found| found) {
            return Ok(None);
        }
        let Some(name) = self.name else {
            return Ok(None);
        };
        Ok(Some(FunctionDeclaration {
            name: decoded_llvm_string(name)?,
            value_constraints: self.value_constraints,
            attributes,
        }))
    }
}

struct ModuleDeclarations<'a> {
    triple: Cow<'a, str>,
    data_layout: Cow<'a, str>,
    definition_count: usize,
    has_assembly: bool,
    definition: &'a str,
    body: &'a str,
    function_declarations: Vec<FunctionDeclaration<'a>>,
    attribute_groups: Vec<AttributeGroup<'a>>,
}

fn module_declarations(text: &str) -> Result<ModuleDeclarations<'_>> {
    let mut position = 0;
    let mut groups = 0_usize;
    let mut triple = None;
    let mut data_layout = None;
    let mut definition_count = 0;
    let mut has_assembly = false;
    let mut definition = "";
    let mut in_definition = false;
    let mut body_start = None;
    let mut body = None;
    let mut has_terminator = false;
    let mut declaration = None::<ExternalDeclaration<'_>>;
    let mut function_declarations = Vec::new();
    let mut attribute_groups = Vec::new();
    loop {
        let token_start = position;
        let token = next_llvm_token(text, &mut position)?;
        if groups == 0
            && declaration
                .as_ref()
                .is_some_and(|current| current.attributes_start.is_some())
            && (matches!(
                token.as_ref(),
                None | Some(LlvmToken::Word(
                    "declare"
                        | "define"
                        | "attributes"
                        | "target"
                        | "source_filename"
                        | "uselistorder"
                        | "uselistorder_bb"
                        | "module"
                )) | Some(LlvmToken::Global(_) | LlvmToken::Metadata(_) | LlvmToken::Symbol(b'%'))
            ) || matches!(token.as_ref(), Some(LlvmToken::Word(name)) if name.starts_with('$')))
            && let Some(current) = declaration.take()
            && let Some(parsed) = current.finish(text, token_start)?
        {
            function_declarations.push(parsed);
        }
        let Some(token) = token else {
            break;
        };
        match token {
            LlvmToken::Symbol(b'{') => {
                if groups == 0 && in_definition && body_start.is_none() {
                    body_start = Some(position);
                }
                groups += 1;
            }
            LlvmToken::Symbol(b'}') => {
                groups = groups
                    .checked_sub(1)
                    .context("A closing brace has no opening brace")?;
                if groups == 0 && in_definition && has_terminator {
                    if let Some(start) = body_start.take() {
                        body = Some(&text[start..position - 1]);
                    }
                    in_definition = false;
                }
            }
            LlvmToken::Word("asm") => has_assembly = true,
            LlvmToken::Word("attributes") if groups == 0 && !in_definition => {
                attribute_groups.push(read_attribute_group(text, &mut position)?);
            }
            LlvmToken::Word("declare") if groups == 0 && !in_definition => {
                declaration = Some(ExternalDeclaration::default());
            }
            LlvmToken::Global(name) => {
                if let Some(declaration) = &mut declaration {
                    declaration.name.get_or_insert(name);
                }
            }
            LlvmToken::Symbol(b'(') => {
                if let Some(declaration) = &mut declaration
                    && declaration.attributes_start.is_none()
                {
                    declaration.parentheses += 1;
                }
            }
            LlvmToken::Symbol(b')') => {
                if let Some(current) = &mut declaration
                    && current.attributes_start.is_none()
                {
                    current.parentheses = current
                        .parentheses
                        .checked_sub(1)
                        .context("A declaration closing parenthesis has no opening parenthesis")?;
                    if current.parentheses == 0 && current.name.is_some() {
                        current.attributes_start = Some(position);
                    }
                }
            }
            LlvmToken::Word("define") if groups == 0 => {
                definition_count += 1;
                declaration = None;
                definition = &text[position - "define".len()..];
                in_definition = true;
                body_start = None;
                has_terminator = false;
            }
            // Aggregate prefix data can precede the function body.
            LlvmToken::Word(
                "ret" | "br" | "switch" | "indirectbr" | "invoke" | "callbr" | "resume"
                | "catchswitch" | "catchret" | "cleanupret" | "unreachable",
            ) if in_definition => has_terminator = true,
            LlvmToken::Word("target") if groups == 0 => {
                let (setting, slot) = match next_llvm_token(text, &mut position)? {
                    Some(LlvmToken::Word("triple")) => ("triple", &mut triple),
                    Some(LlvmToken::Word("datalayout")) => ("datalayout", &mut data_layout),
                    _ => continue,
                };
                ensure!(slot.is_none(), "The target {setting} declaration repeats");
                ensure!(
                    matches!(
                        next_llvm_token(text, &mut position)?,
                        Some(LlvmToken::Symbol(b'='))
                    ),
                    "The target {setting} declaration has no equals sign"
                );
                let Some(LlvmToken::Quoted(value)) = next_llvm_token(text, &mut position)? else {
                    anyhow::bail!("The target {setting} declaration has no quoted value");
                };
                *slot = Some(
                    decoded_llvm_string(value)
                        .with_context(|| format!("The target {setting} string is unreadable"))?,
                );
            }
            LlvmToken::Word(word) => {
                if let Some(declaration) = &mut declaration
                    && declaration.attributes_start.is_none()
                    && let Some(index) = VALUE_CONSTRAINTS
                        .iter()
                        .position(|constraint| *constraint == word)
                {
                    declaration.value_constraints[index] = true;
                }
            }
            _ => {}
        }
    }
    ensure!(groups == 0, "An opening brace has no closing brace");
    attribute_groups.sort_unstable_by_key(|group| group.id);
    for pair in attribute_groups.windows(2) {
        ensure!(
            pair[0].id != pair[1].id,
            "The attribute group #{} repeats.",
            pair[0].id
        );
    }
    Ok(ModuleDeclarations {
        triple: triple.context("The target triple is absent")?,
        data_layout: data_layout.context("The data layout is absent")?,
        definition_count,
        has_assembly,
        definition,
        body: body.unwrap_or_else(|| body_start.map_or("", |start| &text[start..])),
        function_declarations,
        attribute_groups,
    })
}

fn intrinsic_memory_index(name: &str) -> Option<usize> {
    let intrinsic = name.strip_prefix("llvm.")?;
    let operation = intrinsic
        .strip_prefix("masked.")
        .or_else(|| intrinsic.strip_prefix("vp."))
        .or_else(|| intrinsic.strip_prefix("experimental.vp.strided."))
        .unwrap_or(intrinsic)
        .split('.')
        .next()?;
    MEMORY_TOKENS.iter().position(|token| *token == operation)
}

fn skip_llvm_argument(body: &str, position: &mut usize, mut depth: usize) -> Result<bool> {
    loop {
        match next_llvm_token(body, position)? {
            Some(LlvmToken::Symbol(b',')) if depth == 0 => return Ok(true),
            Some(LlvmToken::Symbol(b'(' | b'[' | b'{' | b'<')) => depth += 1,
            Some(LlvmToken::Symbol(b')' | b']' | b'}' | b'>')) => {
                if depth == 0 {
                    return Ok(false);
                }
                depth -= 1;
            }
            None => return Ok(false),
            _ => {}
        }
    }
}

fn intrinsic_has_false_poison_flag(body: &str, mut position: usize) -> Result<bool> {
    if !matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Symbol(b'('))
    ) {
        return Ok(false);
    }
    if !skip_llvm_argument(body, &mut position, 0)? {
        return Ok(false);
    }
    if !matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Word("i1"))
    ) {
        return Ok(false);
    }
    let mut token = next_llvm_token(body, &mut position)?;
    while let Some(LlvmToken::Word(attribute)) = token {
        if !VALUE_ATTRIBUTES.contains(&attribute) {
            break;
        }
        token = next_llvm_token(body, &mut position)?;
    }
    if !matches!(token, Some(LlvmToken::Word("false" | "0"))) {
        return Ok(false);
    }
    Ok(matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Symbol(b')'))
    ))
}

fn intrinsic_has_float_constants(
    body: &str,
    mut position: usize,
    separators: &[u8],
    mut accept: impl FnMut(&str, f64) -> bool,
) -> Result<bool> {
    if !matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Symbol(b'('))
    ) {
        return Ok(false);
    }
    let mut operand_type = None;
    for &separator in separators {
        let Some(LlvmToken::Word(float)) = next_llvm_token(body, &mut position)? else {
            return Ok(false);
        };
        if !matches!(float, "float" | "double")
            || operand_type.is_some_and(|previous| previous != float)
        {
            return Ok(false);
        }
        operand_type = Some(float);
        let mut token = next_llvm_token(body, &mut position)?;
        while let Some(LlvmToken::Word(attribute)) = token {
            if !VALUE_ATTRIBUTES.contains(&attribute) {
                break;
            }
            token = next_llvm_token(body, &mut position)?;
        }
        let Some(LlvmToken::Word(value)) = token else {
            return Ok(false);
        };
        let value = float_literal_value(body, &mut position, value);
        if !value.is_some_and(|value| accept(float, value))
            || !matches!(
                next_llvm_token(body, &mut position)?,
                Some(LlvmToken::Symbol(found)) if found == separator
            )
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn float_literal_value(body: &str, position: &mut usize, value: &str) -> Option<f64> {
    let start = *position - value.len();
    if (value.ends_with('e') || value.ends_with('E'))
        && body.as_bytes().get(*position) == Some(&b'+')
    {
        *position += 1;
        while body
            .as_bytes()
            .get(*position)
            .is_some_and(u8::is_ascii_digit)
        {
            *position += 1;
        }
    }
    let value = &body[start..*position];
    if let Some(hex) = value.strip_prefix("0x") {
        u64::from_str_radix(hex, 16).ok().map(f64::from_bits)
    } else {
        value.parse::<f64>().ok()
    }
}

fn float_width_conversion_has_safe_constant(
    body: &str,
    mut position: usize,
    narrowing: bool,
) -> Result<bool> {
    let (source_type, target_type) = if narrowing {
        ("double", "float")
    } else {
        ("float", "double")
    };
    if !matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Word(found)) if found == source_type
    ) {
        return Ok(false);
    }
    let Some(LlvmToken::Word(value)) = next_llvm_token(body, &mut position)? else {
        return Ok(false);
    };
    if !float_literal_value(body, &mut position, value).is_some_and(|value| !value.is_nan()) {
        return Ok(false);
    }
    Ok(matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Word("to"))
    ) && matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Word(found)) if found == target_type
    ))
}

fn float_binary_has_safe_constants(
    body: &str,
    mut position: usize,
    nonzero_divisor: bool,
) -> Result<bool> {
    let Some(LlvmToken::Word(float)) = next_llvm_token(body, &mut position)? else {
        return Ok(false);
    };
    if !matches!(float, "float" | "double") {
        return Ok(false);
    }
    let Some(LlvmToken::Word(first)) = next_llvm_token(body, &mut position)? else {
        return Ok(false);
    };
    let Some(first) = float_literal_value(body, &mut position, first) else {
        return Ok(false);
    };
    if !matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Symbol(b','))
    ) {
        return Ok(false);
    }
    let Some(LlvmToken::Word(second)) = next_llvm_token(body, &mut position)? else {
        return Ok(false);
    };
    let Some(second) = float_literal_value(body, &mut position, second) else {
        return Ok(false);
    };
    Ok(if float == "float" {
        let first = first as f32;
        let second = second as f32;
        first.is_finite() && second.is_finite() && (!nonzero_divisor || second != 0.0)
    } else {
        first.is_finite() && second.is_finite() && (!nonzero_divisor || second != 0.0)
    })
}

fn vector_index_has_constant_bound(
    body: &str,
    mut position: usize,
    insertion: bool,
) -> Result<bool> {
    if !matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Symbol(b'<'))
    ) {
        return Ok(false);
    }
    let Some(LlvmToken::Word(lanes)) = next_llvm_token(body, &mut position)? else {
        return Ok(false);
    };
    let Some(lanes) = lanes.parse::<u64>().ok().filter(|lanes| *lanes != 0) else {
        return Ok(false);
    };
    if !matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Word("x"))
    ) || !skip_llvm_argument(body, &mut position, 1)?
        || (insertion && !skip_llvm_argument(body, &mut position, 0)?)
    {
        return Ok(false);
    }
    let Some(LlvmToken::Word(integer)) = next_llvm_token(body, &mut position)? else {
        return Ok(false);
    };
    let Some(width) = integer
        .strip_prefix('i')
        .and_then(|width| width.parse::<u32>().ok())
        .filter(|width| *width != 0)
    else {
        return Ok(false);
    };
    let Some(LlvmToken::Word(index)) = next_llvm_token(body, &mut position)? else {
        return Ok(false);
    };
    let index = match index {
        "false" if width == 1 => Some(0),
        "true" if width == 1 => Some(1),
        index => index.parse::<u64>().ok(),
    };
    Ok(index.is_some_and(|index| index < lanes && (width >= 64 || index < (1_u64 << width))))
}

fn scalar_binary_operand(body: &str, mut position: usize) -> Result<Option<(u32, &str)>> {
    let mut token = next_llvm_token(body, &mut position)?;
    while let Some(LlvmToken::Word(flag)) = token {
        if !POISON_FLAGS.contains(&flag) {
            break;
        }
        token = next_llvm_token(body, &mut position)?;
    }
    let Some(LlvmToken::Word(integer)) = token else {
        return Ok(None);
    };
    if !INTEGER_TYPES.contains(&integer) {
        return Ok(None);
    }
    let width = integer[1..].parse::<u32>()?;
    next_llvm_token(body, &mut position)?;
    if !matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Symbol(b','))
    ) {
        return Ok(None);
    }
    let Some(LlvmToken::Word(value)) = next_llvm_token(body, &mut position)? else {
        return Ok(None);
    };
    Ok(Some((width, value)))
}

fn shift_amount_is_in_range(width: u32, amount: &str) -> bool {
    let amount = match amount {
        "false" => Some(0),
        "true" => Some(1),
        amount => amount.parse::<u32>().ok(),
    };
    amount.is_some_and(|amount| amount < width)
}

fn shift_has_constant_bound(body: &str, position: usize) -> Result<bool> {
    Ok(scalar_binary_operand(body, position)?
        .is_some_and(|(width, amount)| shift_amount_is_in_range(width, amount)))
}

fn intrinsic_shift_has_constant_bound(body: &str, mut position: usize) -> Result<bool> {
    if !matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Symbol(b'('))
    ) {
        return Ok(false);
    }
    let Some(LlvmToken::Word(integer)) = next_llvm_token(body, &mut position)? else {
        return Ok(false);
    };
    if !INTEGER_TYPES.contains(&integer) {
        return Ok(false);
    }
    let width = integer[1..].parse::<u32>()?;
    if !skip_llvm_argument(body, &mut position, 0)? {
        return Ok(false);
    }
    if !matches!(
        next_llvm_token(body, &mut position)?,
        Some(LlvmToken::Word(second)) if second == integer
    ) {
        return Ok(false);
    }
    let mut token = next_llvm_token(body, &mut position)?;
    while let Some(LlvmToken::Word(attribute)) = token {
        if !VALUE_ATTRIBUTES.contains(&attribute) {
            break;
        }
        token = next_llvm_token(body, &mut position)?;
    }
    let Some(LlvmToken::Word(amount)) = token else {
        return Ok(false);
    };
    Ok(shift_amount_is_in_range(width, amount)
        && matches!(
            next_llvm_token(body, &mut position)?,
            Some(LlvmToken::Symbol(b')'))
        ))
}

fn division_has_safe_divisor(body: &str, position: usize, signed: bool) -> Result<bool> {
    let Some((width, divisor)) = scalar_binary_operand(body, position)? else {
        return Ok(false);
    };
    let mask = u128::MAX >> (128 - width);
    let bits = match divisor {
        "false" => Some(0),
        "true" => Some(1),
        literal => {
            if let Some(magnitude) = literal.strip_prefix('-') {
                magnitude
                    .parse::<u128>()
                    .ok()
                    .filter(|value| *value <= 1_u128 << (width - 1))
                    .map(|value| value.wrapping_neg() & mask)
            } else {
                literal.parse::<u128>().ok().filter(|value| *value <= mask)
            }
        }
    };
    Ok(bits.is_some_and(|bits| bits != 0 && (!signed || bits != mask)))
}

#[derive(Default)]
struct BodyFeatures<'a> {
    loops: [bool; LOOP_TOKENS.len()],
    memory: [bool; MEMORY_TOKENS.len()],
    symbolic_values: [bool; SYMBOLIC_VALUES.len()],
    poison_flags: [bool; POISON_FLAGS.len()],
    unsupported_float_flags: [bool; UNSUPPORTED_FLOAT_FLAGS.len()],
    value_constraints: [bool; VALUE_CONSTRAINTS.len()],
    unbounded_shifts: [bool; SHIFT_OPERATIONS.len()],
    unbounded_saturating_shifts: [bool; SATURATING_SHIFT_INTRINSICS.len()],
    unsafe_divisors: [bool; DIVISION_OPERATIONS.len()],
    unsafe_intrinsics: [bool; POISON_INTRINSICS.len()],
    unsafe_float_min_max: [bool; FLOAT_MIN_MAX_INTRINSICS.len()],
    unsafe_float_unary: [bool; FLOAT_UNARY_INTRINSICS.len()],
    unsafe_float_finite: [bool; FLOAT_FINITE_INTRINSICS.len()],
    unsafe_fma: bool,
    unsafe_pow: bool,
    unsafe_float_nonnegative: [bool; FLOAT_NONNEGATIVE_INTRINSICS.len()],
    unsafe_float_binary: [bool; FLOAT_BINARY_OPERATIONS.len()],
    unsafe_float_width: [bool; FLOAT_WIDTH_CONVERSIONS.len()],
    unbounded_vector_indices: [bool; VECTOR_INDEX_OPERATIONS.len()],
    unsupported_conversions: [bool; UNSUPPORTED_CONVERSIONS.len()],
    externals: Vec<Cow<'a, str>>,
}

fn scan_body(body: &str) -> Result<BodyFeatures<'_>> {
    let mut features = BodyFeatures::default();
    let mut position = 0;
    while let Some(token) = next_llvm_token(body, &mut position)? {
        match token {
            LlvmToken::Metadata(constraint) => {
                if let Some(index) = VALUE_CONSTRAINTS
                    .iter()
                    .position(|value| *value == constraint)
                {
                    features.value_constraints[index] = true;
                }
            }
            LlvmToken::Global(spelling) => {
                let name = decoded_llvm_string(spelling)?;
                ensure!(
                    !name.is_empty(),
                    "The name near byte {position} is empty"
                );
                if let Some(index) = intrinsic_memory_index(&name) {
                    features.memory[index] = true;
                }
                if let Some(index) = POISON_INTRINSICS.iter().position(|intrinsic| {
                    name.strip_prefix(*intrinsic)
                        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('.'))
                }) {
                    features.unsafe_intrinsics[index] = features.unsafe_intrinsics[index]
                        || !intrinsic_has_false_poison_flag(body, position)?;
                }
                if let Some(index) = SATURATING_SHIFT_INTRINSICS.iter().position(|intrinsic| {
                    name.strip_prefix(*intrinsic)
                        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('.'))
                }) {
                    features.unbounded_saturating_shifts[index] = features
                        .unbounded_saturating_shifts[index]
                        || !intrinsic_shift_has_constant_bound(body, position)?;
                }
                if let Some(index) = FLOAT_MIN_MAX_INTRINSICS.iter().position(|intrinsic| {
                    name.strip_prefix(*intrinsic)
                        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('.'))
                }) {
                    features.unsafe_float_min_max[index] = features.unsafe_float_min_max[index]
                        || !intrinsic_has_float_constants(body, position, b",)", |_, value| {
                            !value.is_nan()
                        })?;
                }
                if let Some(index) = FLOAT_UNARY_INTRINSICS.iter().position(|intrinsic| {
                    name.strip_prefix(*intrinsic)
                        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('.'))
                }) {
                    features.unsafe_float_unary[index] = features.unsafe_float_unary[index]
                        || !intrinsic_has_float_constants(body, position, b")", |_, value| {
                            !value.is_nan()
                        })?;
                }
                if let Some(index) = FLOAT_FINITE_INTRINSICS.iter().position(|intrinsic| {
                    name.strip_prefix(*intrinsic)
                        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('.'))
                }) {
                    features.unsafe_float_finite[index] = features.unsafe_float_finite[index]
                        || !intrinsic_has_float_constants(body, position, b")", |float, value| {
                            value.is_finite() && (float == "double" || (value as f32).is_finite())
                        })?;
                }
                if name
                    .strip_prefix("llvm.fma")
                    .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('.'))
                {
                    features.unsafe_fma = features.unsafe_fma
                        || !intrinsic_has_float_constants(
                            body,
                            position,
                            b",,)",
                            |float, value| {
                                value.is_finite()
                                    && (float == "double" || (value as f32).is_finite())
                            },
                        )?;
                }
                if name
                    .strip_prefix("llvm.pow")
                    .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('.'))
                {
                    let mut base = None;
                    features.unsafe_pow = features.unsafe_pow
                        || !intrinsic_has_float_constants(
                            body,
                            position,
                            b",)",
                            |float, value| {
                                let value = if float == "float" {
                                    f64::from(value as f32)
                                } else {
                                    value
                                };
                                if !value.is_finite() {
                                    return false;
                                }
                                match base {
                                    None => {
                                        base = Some(value);
                                        true
                                    }
                                    Some(base) => base >= 0.0 || value.fract() == 0.0,
                                }
                            },
                        )?;
                }
                if let Some(index) = FLOAT_NONNEGATIVE_INTRINSICS.iter().position(|intrinsic| {
                    name.strip_prefix(*intrinsic)
                        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('.'))
                }) {
                    features.unsafe_float_nonnegative[index] = features.unsafe_float_nonnegative
                        [index]
                        || !intrinsic_has_float_constants(body, position, b")", |float, value| {
                            if float == "float" {
                                (value as f32) >= 0.0
                            } else {
                                value >= 0.0
                            }
                        })?;
                }
                if !features.externals.contains(&name) {
                    features.externals.push(name);
                }
            }
            LlvmToken::Word(word) => {
                if let Some(index) = VALUE_CONSTRAINTS
                    .iter()
                    .position(|constraint| *constraint == word)
                {
                    features.value_constraints[index] = true;
                    let arguments = position;
                    if matches!(
                        next_llvm_token(body, &mut position)?,
                        Some(LlvmToken::Symbol(b'('))
                    ) {
                        while skip_llvm_argument(body, &mut position, 0)? {}
                    } else {
                        position = arguments;
                    }
                } else if let Some(index) = LOOP_TOKENS.iter().position(|token| *token == word) {
                    features.loops[index] = true;
                } else if let Some(index) = MEMORY_TOKENS.iter().position(|token| *token == word) {
                    features.memory[index] = true;
                } else if let Some(index) = SYMBOLIC_VALUES.iter().position(|value| *value == word)
                {
                    features.symbolic_values[index] = true;
                } else if let Some(index) = POISON_FLAGS.iter().position(|flag| *flag == word) {
                    features.poison_flags[index] = true;
                } else if let Some(index) = UNSUPPORTED_FLOAT_FLAGS
                    .iter()
                    .position(|flag| *flag == word)
                {
                    features.unsupported_float_flags[index] = true;
                } else if let Some(index) = SHIFT_OPERATIONS
                    .iter()
                    .position(|operation| *operation == word)
                {
                    features.unbounded_shifts[index] |= !shift_has_constant_bound(body, position)?;
                } else if let Some(index) = DIVISION_OPERATIONS
                    .iter()
                    .position(|operation| *operation == word)
                {
                    features.unsafe_divisors[index] |=
                        !division_has_safe_divisor(body, position, word.starts_with('s'))?;
                } else if let Some(index) = FLOAT_BINARY_OPERATIONS
                    .iter()
                    .position(|operation| *operation == word)
                {
                    features.unsafe_float_binary[index] = features.unsafe_float_binary[index]
                        || !float_binary_has_safe_constants(
                            body,
                            position,
                            matches!(word, "fdiv" | "frem"),
                        )?;
                } else if let Some(index) = FLOAT_WIDTH_CONVERSIONS
                    .iter()
                    .position(|operation| *operation == word)
                {
                    features.unsafe_float_width[index] = features.unsafe_float_width[index]
                        || !float_width_conversion_has_safe_constant(
                            body,
                            position,
                            word == "fptrunc",
                        )?;
                } else if let Some(index) = VECTOR_INDEX_OPERATIONS
                    .iter()
                    .position(|operation| *operation == word)
                {
                    features.unbounded_vector_indices[index] = features.unbounded_vector_indices
                        [index]
                        || !vector_index_has_constant_bound(
                            body,
                            position,
                            word == "insertelement",
                        )?;
                } else if let Some(index) = UNSUPPORTED_CONVERSIONS
                    .iter()
                    .position(|operation| *operation == word)
                {
                    features.unsupported_conversions[index] = true;
                }
            }
            _ => {}
        }
    }
    Ok(features)
}

enum LlvmToken<'a> {
    Word(&'a str),
    Global(&'a str),
    Metadata(&'a str),
    Quoted(&'a str),
    Symbol(u8),
}

fn next_llvm_token<'a>(text: &'a str, position: &mut usize) -> Result<Option<LlvmToken<'a>>> {
    let bytes = text.as_bytes();
    while *position < bytes.len() {
        let byte = bytes[*position];
        match byte {
            b';' => {
                *position += 1;
                while *position < bytes.len() && !matches!(bytes[*position], b'\r' | b'\n') {
                    *position += 1;
                }
            }
            b'/' if bytes.get(*position + 1) == Some(&b'*') => {
                let start = *position + 2;
                let end = text[start..]
                    .find("*/")
                    .context("A block comment has no closing marker.")?;
                *position = start + end + 2;
            }
            byte if byte.is_ascii_whitespace() => *position += 1,
            b'"' => {
                let start = *position + 1;
                let end = quoted_end(text, *position)?;
                *position = end + 1;
                return Ok(Some(LlvmToken::Quoted(&text[start..end])));
            }
            b'%' | b'!' => {
                *position += 1;
                let start = *position;
                if bytes.get(*position) == Some(&b'"') {
                    *position = quoted_end(text, *position)? + 1;
                } else {
                    while *position < bytes.len() && name_byte(bytes[*position]) {
                        *position += 1;
                    }
                    if byte == b'!' && *position > start {
                        return Ok(Some(LlvmToken::Metadata(&text[start..*position])));
                    }
                }
                return Ok(Some(LlvmToken::Symbol(byte)));
            }
            b'@' => {
                *position += 1;
                let name = if bytes.get(*position) == Some(&b'"') {
                    let start = *position + 1;
                    let end = quoted_end(text, *position)?;
                    *position = end + 1;
                    &text[start..end]
                } else {
                    let start = *position;
                    while *position < bytes.len() && name_byte(bytes[*position]) {
                        *position += 1;
                    }
                    &text[start..*position]
                };
                return Ok(Some(LlvmToken::Global(name)));
            }
            byte if name_byte(byte) => {
                let start = *position;
                *position += 1;
                while *position < bytes.len() && name_byte(bytes[*position]) {
                    *position += 1;
                }
                if bytes.get(*position) == Some(&b':') {
                    *position += 1;
                    return Ok(Some(LlvmToken::Symbol(b':')));
                }
                return Ok(Some(LlvmToken::Word(&text[start..*position])));
            }
            _ => {
                *position += 1;
                return Ok(Some(LlvmToken::Symbol(byte)));
            }
        }
    }
    Ok(None)
}

fn name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$' | b'-')
}

fn quoted_end(text: &str, start: usize) -> Result<usize> {
    text[start + 1..]
        .find('"')
        .map(|offset| start + 1 + offset)
        .context("A quoted LLVM name or string has no closing quote")
}

fn decoded_llvm_string(spelling: &str) -> Result<Cow<'_, str>> {
    if !spelling.contains('\\') {
        return Ok(Cow::Borrowed(spelling));
    }
    let bytes = spelling.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut position = 0;
    while position < bytes.len() {
        if bytes[position] == b'\\' {
            let digit = |offset| {
                bytes
                    .get(offset)
                    .and_then(|byte| char::from(*byte).to_digit(16))
                    .context("An LLVM string escape needs two hexadecimal digits")
            };
            decoded.push(((digit(position + 1)? << 4) | digit(position + 2)?) as u8);
            position += 3;
        } else {
            decoded.push(bytes[position]);
            position += 1;
        }
    }
    Ok(Cow::Owned(
        String::from_utf8(decoded).context("The decoded LLVM string is not UTF-8")?,
    ))
}

/// A changed binding names the changed part.
#[test]
fn a_changed_binding_names_the_changed_part() {
    assert_eq!(
        binding_difference_detail(true, false),
        "The retained request differs from its recorded binding"
    );
    assert_eq!(
        binding_difference_detail(false, true),
        "The retained modules differ from their recorded binding"
    );
    assert_eq!(
        binding_difference_detail(true, true),
        "The retained modules and request differ from their recorded binding"
    );
    assert_eq!(
        binding_difference_detail(false, false),
        "The retained binding differs from its recorded digest"
    );
}

/// A replayed report names its retained bundle.
#[test]
fn a_replayed_report_names_its_bundle() {
    let report = Report {
        schema: SCHEMA,
        kind: KIND,
        profile: PROFILE,
        outcome: Outcome::Unverified,
        detail: String::new(),
        binding_sha256: String::new(),
        obligation: String::new(),
        reasons: Vec::new(),
        modules: Vec::new(),
        replay: None,
        replay_of: Some(std::path::PathBuf::from("/tmp/retained")),
        checker: None,
        checker_replay: None,
        trust_boundary: "",
    };
    let value = serde_json::to_value(&report).unwrap();
    assert_eq!(value["replay_of"], "/tmp/retained");
    let fresh = Report {
        replay_of: None,
        checker: None,
        checker_replay: None,
        ..report
    };
    let value = serde_json::to_value(&fresh).unwrap();
    assert!(value.get("replay_of").is_none());
}

/// The request alone, so a replay can name what changed.
fn request_sha256(request: &Request) -> String {
    let mut canonical = serde_json::to_value(request).unwrap_or_default();
    if let Value::Object(map) = &mut canonical {
        map.remove("schema");
    }
    sha256(
        serde_json::to_string(&canonical)
            .unwrap_or_default()
            .as_bytes(),
    )
}

/// The two modules alone, so a replay can name what changed.
fn modules_sha256(source: &[u8], target: &[u8]) -> String {
    sha256(format!("{}:{}", sha256(source), sha256(target)).as_bytes())
}

/// A changed binding names the changed part.
fn binding_difference_detail(request_differs: bool, modules_differ: bool) -> &'static str {
    match (request_differs, modules_differ) {
        (true, false) => "The retained request differs from its recorded binding",
        (false, true) => "The retained modules differ from their recorded binding",
        (true, true) => "The retained modules and request differ from their recorded binding",
        (false, false) => "The retained binding differs from its recorded digest",
    }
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

    #[test]
    fn scalar_signature_types_do_not_depend_on_parameter_names_or_attributes() {
        for line in [
            "define i64 @scale_add(i64 %a, i64 %b) {",
            "define i64 @scale_add(i64, i64) {",
            "define noundef i64 @scale_add(i64 noundef %a, i64 %b) nounwind {",
        ] {
            let signature = split_signature(line).unwrap();
            assert_eq!(signature.entry, "scale_add");
            assert_eq!(signature.arguments, ["i64", "i64"]);
            assert_eq!(signature.result, "i64");
        }
    }

    #[test]
    fn constant_shift_bounds_follow_integer_widths() {
        for integer in INTEGER_TYPES {
            let width = integer[1..].parse::<u32>().unwrap();
            let first = format!("{integer} %a, 0");
            assert!(shift_has_constant_bound(&first, 0).unwrap(), "{first}");
            if width > 1 {
                let last = format!("{integer} %a, {}", width - 1);
                assert!(shift_has_constant_bound(&last, 0).unwrap(), "{last}");
            }
            for amount in [width.to_string(), "-1".to_owned(), "%b".to_owned()] {
                let body = format!("{integer} %a, {amount}");
                assert!(!shift_has_constant_bound(&body, 0).unwrap(), "{body}");
            }
        }
        assert!(shift_has_constant_bound("i1 true, false", 0).unwrap());
        assert!(!shift_has_constant_bound("i1 false, true", 0).unwrap());
    }

    #[test]
    fn constant_divisors_exclude_zero_and_signed_overflow() {
        for (integer, all_ones, outside, minimum) in [
            ("i1", "1", "2", "-1"),
            ("i8", "255", "256", "-128"),
            ("i16", "65535", "65536", "-32768"),
            ("i32", "4294967295", "4294967296", "-2147483648"),
            (
                "i64",
                "18446744073709551615",
                "18446744073709551616",
                "-9223372036854775808",
            ),
            (
                "i128",
                "340282366920938463463374607431768211455",
                "340282366920938463463374607431768211456",
                "-170141183460469231731687303715884105728",
            ),
        ] {
            for divisor in ["0", "%b", outside] {
                let body = format!("{integer} %a, {divisor}");
                assert!(
                    !division_has_safe_divisor(&body, 0, false).unwrap(),
                    "{body}"
                );
                assert!(
                    !division_has_safe_divisor(&body, 0, true).unwrap(),
                    "{body}"
                );
            }
            for divisor in ["-1", all_ones] {
                let body = format!("{integer} %a, {divisor}");
                assert!(
                    division_has_safe_divisor(&body, 0, false).unwrap(),
                    "{body}"
                );
                assert!(
                    !division_has_safe_divisor(&body, 0, true).unwrap(),
                    "{body}"
                );
            }
            for divisor in ["1", minimum] {
                let body = format!("{integer} %a, {divisor}");
                assert!(
                    division_has_safe_divisor(&body, 0, false).unwrap(),
                    "{body}"
                );
                assert_eq!(
                    division_has_safe_divisor(&body, 0, true).unwrap(),
                    integer != "i1",
                    "{body}"
                );
            }
        }
        assert!(division_has_safe_divisor("i1 false, true", 0, false).unwrap());
        assert!(!division_has_safe_divisor("i1 false, true", 0, true).unwrap());
        assert!(!division_has_safe_divisor("i1 true, false", 0, false).unwrap());
        assert!(!division_has_safe_divisor("i8 %a, -129", 0, false).unwrap());
        assert!(!division_has_safe_divisor("<2 x i64> %a, <i64 1, i64 1>", 0, false).unwrap());
    }

    #[test]
    fn unsafe_divisors_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for operation in ["udiv", "sdiv", "urem", "srem"] {
            for (kind, divisor) in [
                ("zero", "0"),
                ("variable", "%b"),
                ("out-of-range", "18446744073709551616"),
                ("minus-one", "-1"),
                ("minus-one-bits", "18446744073709551615"),
            ] {
                if operation.starts_with('u') && kind.starts_with("minus-one") {
                    continue;
                }
                let divided = format!(
                    "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  %value = {operation} i64 %a, {divisor}\n  ret i64 %value\n}}\n"
                );
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = "source-to-target".to_owned();
                        request.poison_policy = policy.to_owned();
                        let name = format!("{operation}-{kind}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &divided } else { &template },
                            )
                            .unwrap();
                        }
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unbounded_shifts_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for operation in ["shl", "lshr", "ashr"] {
            for (kind, amount) in [("variable", "%b"), ("width", "64"), ("negative", "-1")] {
                let shifted = format!(
                    "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  %value = {operation} i64 %a, {amount}\n  ret i64 %value\n}}\n"
                );
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = "source-to-target".to_owned();
                        request.poison_policy = policy.to_owned();
                        let name = format!("{operation}-{kind}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &shifted } else { &template },
                            )
                            .unwrap();
                        }
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unbounded_saturating_shifts_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for intrinsic in [
            "llvm.sshl.sat.i64",
            "llvm.sshl.sat",
            "llvm.ushl.sat.i64",
            "llvm.ushl.sat",
        ] {
            for (kind, amount) in [
                ("width", "64"),
                ("variable", "%b"),
                ("negative", "-1"),
                ("later-safe", "64"),
            ] {
                let later_call = if kind == "later-safe" {
                    format!("  %safe = call i64 @{intrinsic}(i64 %a, i64 0)\n")
                } else {
                    String::new()
                };
                let shifted = format!(
                    "{preamble}declare i64 @{intrinsic}(i64, i64)\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call i64 @{intrinsic}(i64 1, i64 {amount})\n{later_call}  ret i64 %value\n}}\n"
                );
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = if side == "source" {
                            "source-to-target"
                        } else {
                            "target-to-source"
                        }
                        .to_owned();
                        request.poison_policy = policy.to_owned();
                        request.permitted_externals = vec![intrinsic.to_owned()];
                        let name = format!("{intrinsic}-{kind}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &shifted } else { &template },
                            )
                            .unwrap();
                        }
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn bounded_saturating_shifts_preserve_integer_results() {
        if tools::locate(None, "clang").is_err() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (symbol, signed) in [("llvm.sshl.sat.i64", true), ("llvm.ushl.sat.i64", false)] {
            for (kind, literal, amount) in [
                ("zero", "0", 0),
                ("last", "63", 63),
                ("attribute", "noundef 63", 63),
            ] {
                let name = format!("{symbol}-{kind}");
                let case_root = directory.path().join(&name);
                fs::create_dir(&case_root).unwrap();
                let source = format!(
                    "{preamble}declare i64 @{symbol}(i64, i64)\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call i64 @{symbol}(i64 %a, i64 {literal})\n  ret i64 %value\n}}\n"
                );
                fs::write(case_root.join("source.ll"), &source).unwrap();
                fs::write(case_root.join("target.ll"), &source).unwrap();
                let mut request = request();
                request.permitted_externals = vec![symbol.to_owned()];
                let request_path = case_root.join("request.json");
                fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                let out = case_root.join("out");
                assert!(
                    !run(Options {
                        common: CommonOptions {
                            out: out.clone(),
                            toolchain: crate::PINNED_RUST.to_owned(),
                            timeout_ms: 30_000,
                            max_storage_mib: 64,
                            min_free_mib: 0,
                            check_lifecycle: false,
                        },
                        request: Some(request_path),
                        replay: None,
            alive_tv: None,
                    })
                    .unwrap()
                );
                let report: Value =
                    serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                let observed = report["replay"]["samples"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|sample| {
                        (
                            [
                                sample["input"][0].as_u64().unwrap(),
                                sample["input"][1].as_u64().unwrap(),
                            ],
                            sample["source"].as_str().unwrap().parse::<u64>().unwrap(),
                            sample["target"].as_str().unwrap().parse::<u64>().unwrap(),
                        )
                    })
                    .collect::<Vec<_>>();
                let expected = boundary_pairs()
                    .into_iter()
                    .map(|input| {
                        let result = if signed {
                            ((input[0] as i64 as i128) << amount)
                                .clamp(i128::from(i64::MIN), i128::from(i64::MAX))
                                as u64
                        } else {
                            (u128::from(input[0]) << amount).min(u128::from(u64::MAX)) as u64
                        };
                        (input, result, result)
                    })
                    .collect::<Vec<_>>();
                assert_eq!(observed, expected, "{name}");
            }
        }
    }

    #[test]
    fn pointer_conversions_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (kind, body) in [
            ("null", "%value = ptrtoint ptr null to i64\nret i64 %value"),
            (
                "function",
                "%value = ptrtoint ptr @scale_add to i64\nret i64 %value",
            ),
            (
                "constant-expression",
                "ret i64 ptrtoint (ptr @scale_add to i64)",
            ),
            (
                "round-trip",
                "%pointer = inttoptr i64 %a to ptr\n%value = ptrtoint ptr %pointer to i64\nret i64 %value",
            ),
            (
                "vector",
                "%addresses = ptrtoint <2 x ptr> <ptr @scale_add, ptr null> to <2 x i64>\n%value = extractelement <2 x i64> %addresses, i32 0\nret i64 %value",
            ),
            (
                "truncated",
                "%bits = ptrtoint ptr @scale_add to i32\n%value = zext i32 %bits to i64\nret i64 %value",
            ),
        ] {
            let converted =
                format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n{body}\n}}\n");
            for policy in ["exclude", "preserve-symbolic"] {
                for side in ["source", "target"] {
                    let name = format!("{kind}-{policy}-{side}");
                    let case_root = directory.path().join(&name);
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &converted } else { &template },
                        )
                        .unwrap();
                    }
                    let mut request = request();
                    request.poison_policy = policy.to_owned();
                    request.permitted_externals = vec!["scale_add".to_owned()];
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    if policy == "preserve-symbolic" {
                        assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                        assert_eq!(
                            report["replay"]["outcome"], "symbolic",
                            "{name}: {report}"
                        );
                    } else {
                        assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                        assert!(report.get("replay").is_none(), "{name}: {report}");
                    }
                }
            }
        }
    }

    #[test]
    fn floating_width_conversions_refuse_nan_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (operation, source_type, target_type, input, returned, preferred) in [
            (
                "fptrunc",
                "double",
                "float",
                "%input = bitcast i64 %a to double",
                "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
                0x7FC00000u64,
            ),
            (
                "fpext",
                "float",
                "double",
                "%low = trunc i64 %a to i32\n  %input = bitcast i32 %low to float",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
                0x7FF8000000000000u64,
            ),
        ] {
            let plain = format!(
                "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 {preferred}\n}}\n"
            );
            for (kind, operand) in [
                ("quiet-nan", "0x7FF8000540000000"),
                ("signaling-nan", "0x7FF0000040000000"),
                ("variable", "%input"),
            ] {
                let selected = format!(
                    "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  {input}\n  %value = {operation} {source_type} {operand} to {target_type}\n  {returned}\n}}\n"
                );
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = if side == "source" {
                            "source-to-target"
                        } else {
                            "target-to-source"
                        }
                        .to_owned();
                        request.poison_policy = policy.to_owned();
                        let name = format!("{operation}-{kind}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &selected } else { &plain },
                            )
                            .unwrap();
                        }
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn floating_conversions_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for operation in ["fptosi", "fptoui"] {
            for floating in ["float", "double"] {
                for shape in ["scalar", "vector"] {
                    let conversion = if shape == "scalar" {
                        format!("%value = {operation} {floating} %floating to i64")
                    } else {
                        format!(
                            "%vector = insertelement <2 x {floating}> zeroinitializer, {floating} %floating, i32 0\n\
                             %converted = {operation} <2 x {floating}> %vector to <2 x i64>\n\
                             %value = extractelement <2 x i64> %converted, i32 0"
                        )
                    };
                    let flagged = format!(
                        "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n\
                         %floating = uitofp i64 %a to {floating}\n{conversion}\nret i64 %value\n}}\n"
                    );
                    let reference = if operation == "fptosi" {
                        "%valid = icmp ult i64 %a, 9223372036854775808\n\
                         %value = select i1 %valid, i64 %a, i64 42\nret i64 %value"
                    } else {
                        "%invalid = icmp eq i64 %a, -1\n\
                         %value = select i1 %invalid, i64 42, i64 %a\nret i64 %value"
                    };
                    let plain = format!(
                        "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n{reference}\n}}\n"
                    );
                    for policy in ["exclude", "preserve-symbolic"] {
                        for side in ["source", "target"] {
                            let name = format!("{operation}-{floating}-{shape}-{policy}-{side}");
                            let case_root = directory.path().join(&name);
                            fs::create_dir(&case_root).unwrap();
                            for role in ["source", "target"] {
                                fs::write(
                                    case_root.join(format!("{role}.ll")),
                                    if role == side { &flagged } else { &plain },
                                )
                                .unwrap();
                            }
                            let mut request = request();
                            request.relation = "refinement".to_owned();
                            request.direction = "source-to-target".to_owned();
                            request.poison_policy = policy.to_owned();
                            let request_path = case_root.join("request.json");
                            fs::write(&request_path, serde_json::to_vec(&request).unwrap())
                                .unwrap();
                            let out = case_root.join("out");
                            assert!(
                                !run(Options {
                                    common: CommonOptions {
                                        out: out.clone(),
                                        toolchain: crate::PINNED_RUST.to_owned(),
                                        timeout_ms: 30_000,
                                        max_storage_mib: 64,
                                        min_free_mib: 0,
                                        check_lifecycle: false,
                                    },
                                    request: Some(request_path),
                                    replay: None,
            alive_tv: None,
                                })
                                .unwrap()
                            );
                            let report: Value =
                                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                    .unwrap();
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn constant_vector_indices_follow_lane_and_index_widths() {
        for (operation, body, expected) in [
            ("extractelement", "<2 x i64> <i64 7, i64 9>, i64 0", true),
            ("extractelement", "<2 x i64> <i64 7, i64 9>, i64 1", true),
            ("extractelement", "<2 x i64> <i64 7, i64 9>, i64 2", false),
            ("extractelement", "<2 x i64> %vector, i64 %index", false),
            ("extractelement", "<2 x i64> %vector, i64 -1", false),
            ("extractelement", "<256 x i64> %vector, i8 255", true),
            ("extractelement", "<257 x i64> %vector, i8 256", false),
            ("extractelement", "<257 x i64> %vector, i9 256", true),
            ("extractelement", "<2 x i64> %vector, i256 1", true),
            ("extractelement", "<1 x i64> %vector, i1 false", true),
            ("extractelement", "<1 x i64> %vector, i1 true", false),
            (
                "extractelement",
                "<2 x i64> %\"vector,index)\", i64 1",
                true,
            ),
            (
                "extractelement",
                "<2 x i64> bitcast (i128 0 to <2 x i64>), i64 1",
                true,
            ),
            (
                "extractelement",
                "<2 x i64> %vector,\n; index\n i64 1",
                true,
            ),
            ("extractelement", "<vscale x 2 x i64> %vector, i64 0", false),
            ("extractelement", "<0 x i64> %vector, i64 0", false),
            ("extractelement", "<2 x i64> %vector, i0 0", false),
            ("extractelement", "<2 x i64> %vector, i64", false),
            ("insertelement", "<2 x i64> %vector, i64 7, i64 1", true),
            (
                "insertelement",
                "<2 x i64> %vector, i64 7, i64 %index",
                false,
            ),
            ("insertelement", "<2 x i64> %vector, i64 %a, i1 false", true),
            ("insertelement", "<2 x i64> %vector, i64 %a, i1 true", true),
            ("insertelement", "<2 x i64> %vector, i64 %a, i64 2", false),
            ("insertelement", "<2 x i64> %vector, i64 %a", false),
        ] {
            assert_eq!(
                vector_index_has_constant_bound(body, 0, operation == "insertelement").unwrap(),
                expected,
                "{operation}: {body}"
            );
        }
    }

    #[test]
    fn bounded_vector_indices_preserve_integer_results() {
        if tools::locate(None, "clang").is_err() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for operation in ["extractelement", "insertelement"] {
            for (integer, literal, index) in [
                ("i64", "0", 0),
                ("i64", "1", 1),
                ("i1", "false", 0),
                ("i1", "true", 1),
            ] {
                let name = format!("{operation}-{integer}-{literal}");
                let case_root = directory.path().join(&name);
                fs::create_dir(&case_root).unwrap();
                let instruction = if operation == "extractelement" {
                    format!(
                        "%value = extractelement <2 x i64> <i64 7, i64 9>, {integer} {literal}\nret i64 %value"
                    )
                } else {
                    format!(
                        "%vector = insertelement <2 x i64> <i64 7, i64 9>, i64 %a, {integer} {literal}\n\
                         %value = extractelement <2 x i64> %vector, i64 0\nret i64 %value"
                    )
                };
                let source = format!(
                    "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n{instruction}\n}}\n"
                );
                fs::write(case_root.join("source.ll"), &source).unwrap();
                fs::write(case_root.join("target.ll"), &source).unwrap();
                let request_path = case_root.join("request.json");
                fs::write(&request_path, serde_json::to_vec(&request()).unwrap()).unwrap();
                let out = case_root.join("out");
                assert!(
                    !run(Options {
                        common: CommonOptions {
                            out: out.clone(),
                            toolchain: crate::PINNED_RUST.to_owned(),
                            timeout_ms: 30_000,
                            max_storage_mib: 64,
                            min_free_mib: 0,
                            check_lifecycle: false,
                        },
                        request: Some(request_path),
                        replay: None,
            alive_tv: None,
                    })
                    .unwrap()
                );
                let report: Value =
                    serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                let observed = report["replay"]["samples"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|sample| {
                        (
                            [
                                sample["input"][0].as_u64().unwrap(),
                                sample["input"][1].as_u64().unwrap(),
                            ],
                            sample["source"].as_str().unwrap().parse::<u64>().unwrap(),
                            sample["target"].as_str().unwrap().parse::<u64>().unwrap(),
                        )
                    })
                    .collect::<Vec<_>>();
                let expected = boundary_pairs()
                    .into_iter()
                    .map(|input| {
                        let result = if operation == "extractelement" {
                            [7, 9][index]
                        } else if index == 0 {
                            input[0]
                        } else {
                            7
                        };
                        (input, result, result)
                    })
                    .collect::<Vec<_>>();
                assert_eq!(observed, expected, "{name}");
            }
        }
    }

    #[test]
    fn unbounded_vector_indices_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for operation in ["extractelement", "insertelement"] {
            for (kind, index) in [("variable", "%b"), ("length", "2"), ("negative", "-1")] {
                let instruction = if operation == "extractelement" {
                    format!(
                        "%value = extractelement <2 x i64> <i64 7, i64 9>, i64 {index}\nret i64 %value"
                    )
                } else {
                    format!(
                        "%vector = insertelement <2 x i64> <i64 7, i64 9>, i64 %a, i64 {index}\n\
                         %value = extractelement <2 x i64> %vector, i64 0\nret i64 %value"
                    )
                };
                let reference = if kind != "variable" {
                    "ret i64 42"
                } else if operation == "extractelement" {
                    "%first = icmp eq i64 %b, 0\n%second = icmp eq i64 %b, 1\n\
                     %choice = select i1 %second, i64 9, i64 42\n\
                     %value = select i1 %first, i64 7, i64 %choice\nret i64 %value"
                } else {
                    "%first = icmp eq i64 %b, 0\n%second = icmp eq i64 %b, 1\n\
                     %choice = select i1 %second, i64 7, i64 42\n\
                     %value = select i1 %first, i64 %a, i64 %choice\nret i64 %value"
                };
                let flagged = format!(
                    "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n{instruction}\n}}\n"
                );
                let plain = format!(
                    "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n{reference}\n}}\n"
                );
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let name = format!("{operation}-{kind}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &flagged } else { &plain },
                            )
                            .unwrap();
                        }
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = "source-to-target".to_owned();
                        request.poison_policy = policy.to_owned();
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn intrinsic_poison_flags_use_the_second_argument() {
        for (arguments, expected) in [
            ("(i64 %a, i1 false)", true),
            ("(i64 %a, i1 0)", true),
            ("(i64 %a, i1 noundef false)", true),
            ("(<2 x i64> <i64 0, i64 1>, i1 false)", true),
            ("(i64 %\"comma,paren)\", i1 false)", true),
            ("(i64 %a,\n; flag\n i1 false)", true),
            ("(i64 %a, i1 true)", false),
            ("(i64 %a, i1 1)", false),
            ("(i64 %a, i1 %flag)", false),
            ("(i1 false, i1 true)", false),
            ("(i1 false)", false),
            ("(i64 %a, i32 0)", false),
            ("(i64 %a, i1 falsehood)", false),
            ("(i64 %a, i1 false, i1 false)", false),
            ("(i64 %a, i1 false", false),
            ("(i64 %a", false),
            ("i64 %a, i1 false)", false),
        ] {
            assert_eq!(
                intrinsic_has_false_poison_flag(arguments, 0).unwrap(),
                expected,
                "{arguments}"
            );
        }
    }

    #[test]
    fn false_intrinsic_flags_preserve_integer_results() {
        if tools::locate(None, "clang").is_err() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for operation in ["abs", "ctlz", "cttz"] {
            let symbol = format!("llvm.{operation}.i64");
            for flag in ["false", "0"] {
                let name = format!("{operation}-{flag}");
                let case_root = directory.path().join(&name);
                fs::create_dir(&case_root).unwrap();
                let source = format!(
                    "{preamble}declare i64 @{symbol}(i64, i1 immarg)\n\
                     define i64 @scale_add(i64 %a, i64 %b) {{\n\
                     %value = call i64 @{symbol}(i64 %a, i1 {flag})\n\
                     ret i64 %value\n}}\n"
                );
                fs::write(case_root.join("source.ll"), &source).unwrap();
                fs::write(case_root.join("target.ll"), &source).unwrap();
                let mut request = request();
                request.permitted_externals = vec![symbol.clone()];
                let request_path = case_root.join("request.json");
                fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                let out = case_root.join("out");
                assert!(
                    !run(Options {
                        common: CommonOptions {
                            out: out.clone(),
                            toolchain: crate::PINNED_RUST.to_owned(),
                            timeout_ms: 30_000,
                            max_storage_mib: 64,
                            min_free_mib: 0,
                            check_lifecycle: false,
                        },
                        request: Some(request_path),
                        replay: None,
            alive_tv: None,
                    })
                    .unwrap()
                );
                let report: Value =
                    serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                let observed = report["replay"]["samples"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|sample| {
                        (
                            [
                                sample["input"][0].as_u64().unwrap(),
                                sample["input"][1].as_u64().unwrap(),
                            ],
                            sample["source"].as_str().unwrap().parse::<u64>().unwrap(),
                            sample["target"].as_str().unwrap().parse::<u64>().unwrap(),
                        )
                    })
                    .collect::<Vec<_>>();
                let expected = boundary_pairs()
                    .into_iter()
                    .map(|input| {
                        let result = match operation {
                            "abs" => (input[0] as i64).wrapping_abs() as u64,
                            "ctlz" => u64::from(input[0].leading_zeros()),
                            "cttz" => u64::from(input[0].trailing_zeros()),
                            _ => unreachable!(),
                        };
                        (input, result, result)
                    })
                    .collect::<Vec<_>>();
                assert_eq!(observed, expected, "{name}");
            }
        }
    }

    #[test]
    fn poison_intrinsics_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (operation, suffix) in [
            ("abs", ".i64"),
            ("abs", ""),
            ("ctlz", ".i64"),
            ("ctlz", ""),
            ("cttz", ".i64"),
            ("cttz", ""),
        ] {
            let symbol = format!("llvm.{operation}{suffix}");
            let escaped = format!(
                "\"llvm.\\{:02X}{}{suffix}\"",
                operation.as_bytes()[0],
                &operation[1..]
            );
            for (spelling, callee) in [("plain", symbol.as_str()), ("escaped", escaped.as_str())] {
                for flag in ["true", "1"] {
                    let flagged = format!(
                        "{preamble}declare i64 @{callee}(i64, i1 immarg)\n\
                         define i64 @scale_add(i64 %a, i64 %b) {{\n\
                         %value = call i64 @{callee}(i64 %a, i1 {flag})\n\
                         ret i64 %value\n}}\n"
                    );
                    let plain = flagged.replace(&format!("i1 {flag}"), "i1 false");
                    for policy in ["exclude", "preserve-symbolic"] {
                        for side in ["source", "target"] {
                            let name = format!("{symbol}-{spelling}-{flag}-{policy}-{side}");
                            let case_root = directory.path().join(&name);
                            fs::create_dir(&case_root).unwrap();
                            for role in ["source", "target"] {
                                fs::write(
                                    case_root.join(format!("{role}.ll")),
                                    if role == side { &flagged } else { &plain },
                                )
                                .unwrap();
                            }
                            let mut request = request();
                            request.relation = "refinement".to_owned();
                            request.direction = "source-to-target".to_owned();
                            request.poison_policy = policy.to_owned();
                            request.permitted_externals = vec![symbol.clone()];
                            let request_path = case_root.join("request.json");
                            fs::write(&request_path, serde_json::to_vec(&request).unwrap())
                                .unwrap();
                            let out = case_root.join("out");
                            assert!(
                                !run(Options {
                                    common: CommonOptions {
                                        out: out.clone(),
                                        toolchain: crate::PINNED_RUST.to_owned(),
                                        timeout_ms: 30_000,
                                        max_storage_mib: 64,
                                        min_free_mib: 0,
                                        check_lifecycle: false,
                                    },
                                    request: Some(request_path),
                                    replay: None,
            alive_tv: None,
                                })
                                .unwrap()
                            );
                            let report: Value =
                                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                    .unwrap();
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn poison_flags_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (flag, instruction, result) in [
            ("nuw", "add nuw i64 %a, %b", "value"),
            ("nsw", "add nsw i64 %a, %b", "value"),
            ("exact", "lshr exact i64 %a, 1", "value"),
            ("disjoint", "or disjoint i64 %a, %b", "value"),
            (
                "nneg",
                "trunc i64 %a to i8\n  %extended = zext nneg i8 %value to i64",
                "extended",
            ),
            (
                "samesign",
                "icmp samesign ult i64 %a, %b\n  %extended = zext i1 %value to i64",
                "extended",
            ),
            (
                "nnan",
                "fadd nnan double 0x7FF8000000000000, 0.0\n  %bits = bitcast double %value to i64",
                "bits",
            ),
            (
                "ninf",
                "fadd ninf double 0x7FF0000000000000, 0.0\n  %bits = bitcast double %value to i64",
                "bits",
            ),
            (
                "fast",
                "fadd fast double 0x7FF8000000000000, 0.0\n  %bits = bitcast double %value to i64",
                "bits",
            ),
        ] {
            let flagged = format!(
                "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  %value = {instruction}\n  ret i64 %{result}\n}}\n"
            );
            let plain = flagged.replace(&format!("{flag} "), "");
            for policy in ["exclude", "preserve-symbolic"] {
                for side in ["source", "target"] {
                    let mut request = request();
                    request.relation = "refinement".to_owned();
                    request.direction = "source-to-target".to_owned();
                    request.poison_policy = policy.to_owned();
                    let name = format!("{flag}-{policy}-{side}");
                    let case_root = directory.path().join(&name);
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &flagged } else { &plain },
                        )
                        .unwrap();
                    }
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    if policy == "preserve-symbolic" {
                        assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                        assert_eq!(
                            report["replay"]["outcome"], "symbolic",
                            "{name}: {report}"
                        );
                    } else {
                        assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                        assert!(report.get("replay").is_none(), "{name}: {report}");
                    }
                }
            }
        }
    }

    #[test]
    fn fpclass_constraints_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain =
            format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 42\n}}\n");
        for kind in [
            "call-return",
            "call-argument",
            "declaration-return",
            "declaration-argument",
        ] {
            for (spelling, callee) in [
                ("plain", "llvm.fabs.f64"),
                ("escaped", "\"llvm.f\\61bs.f64\""),
            ] {
                let declaration_return = if kind == "declaration-return" {
                    "nofpclass(nan) "
                } else {
                    ""
                };
                let declaration_argument = if kind == "declaration-argument" {
                    " nofpclass(nan)"
                } else {
                    ""
                };
                let call_return = if kind == "call-return" {
                    "nofpclass(nan) "
                } else {
                    ""
                };
                let call_argument = if kind == "call-argument" {
                    " nofpclass(nan)"
                } else {
                    ""
                };
                let declaration = format!(
                    "declare {declaration_return}double @{callee}(double{declaration_argument})\n"
                );
                let body = format!(
                    "define i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call {call_return}double @{callee}(double{call_argument} 0x7FF8000000000000)\n  %bits = bitcast double %value to i64\n  ret i64 %bits\n}}\n"
                );
                for after_body in [false, true] {
                    let constrained = if after_body {
                        format!("{preamble}{body}{declaration}")
                    } else {
                        format!("{preamble}{declaration}{body}")
                    };
                    for policy in ["exclude", "preserve-symbolic"] {
                        for side in ["source", "target"] {
                            let mut request = request();
                            request.relation = "refinement".to_owned();
                            request.direction = if side == "source" {
                                "source-to-target"
                            } else {
                                "target-to-source"
                            }
                            .to_owned();
                            request.poison_policy = policy.to_owned();
                            request.permitted_externals = vec!["llvm.fabs.f64".to_owned()];
                            let name = format!("{kind}-{spelling}-{after_body}-{policy}-{side}");
                            let case_root = directory.path().join(&name);
                            fs::create_dir(&case_root).unwrap();
                            for role in ["source", "target"] {
                                fs::write(
                                    case_root.join(format!("{role}.ll")),
                                    if role == side { &constrained } else { &plain },
                                )
                                .unwrap();
                            }
                            let request_path = case_root.join("request.json");
                            fs::write(&request_path, serde_json::to_vec(&request).unwrap())
                                .unwrap();
                            let out = case_root.join("out");
                            assert!(
                                !run(Options {
                                    common: CommonOptions {
                                        out: out.clone(),
                                        toolchain: crate::PINNED_RUST.to_owned(),
                                        timeout_ms: 30_000,
                                        max_storage_mib: 64,
                                        min_free_mib: 0,
                                        check_lifecycle: false,
                                    },
                                    request: Some(request_path),
                                    replay: None,
            alive_tv: None,
                                })
                                .unwrap()
                            );
                            let report: Value =
                                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                    .unwrap();
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn referenced_declaration_ranges_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain = format!(
            "{preamble}declare i64 @llvm.ctpop.i64(i64)\n\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call i64 @llvm.ctpop.i64(i64 %a)\n  %zero = icmp eq i64 %a, 0\n  %result = select i1 %zero, i64 42, i64 %value\n  ret i64 %result\n}}\n"
        );
        for (kind, callee, declaration) in [
            (
                "return",
                "llvm.ctpop.i64",
                "declare range(i64 1, 65) i64 @llvm.ctpop.i64(i64)\n",
            ),
            (
                "argument",
                "llvm.ctpop.i64",
                "declare i64 @llvm.ctpop.i64(i64 range(i64 1, -1))\n",
            ),
            (
                "escaped-return",
                "\"llvm.ct\\70op.i64\"",
                "declare\nrange(i64 1, 65) i64 @\"llvm.ct\\70op.i64\"(\ni64\n)\n",
            ),
            (
                "escaped-argument",
                "\"llvm.ct\\70op.i64\"",
                "declare i64 @\"llvm.ct\\70op.i64\"(\ni64 range(\ni64 1, -1\n)\n)\n",
            ),
        ] {
            let body = format!(
                "define i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call i64 @{callee}(i64 %a)\n  ret i64 %value\n}}\n"
            );
            for after_body in [false, true] {
                let constrained = if after_body {
                    format!("{preamble}{body}{declaration}")
                } else {
                    format!("{preamble}{declaration}{body}")
                };
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = if side == "source" {
                            "source-to-target"
                        } else {
                            "target-to-source"
                        }
                        .to_owned();
                        request.poison_policy = policy.to_owned();
                        request.permitted_externals = vec!["llvm.ctpop.i64".to_owned()];
                        let name = format!("{kind}-{after_body}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &constrained } else { &plain },
                            )
                            .unwrap();
                        }
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn range_constraints_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain = format!(
            "{preamble}declare i64 @llvm.ctpop.i64(i64)\n\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call i64 @llvm.ctpop.i64(i64 %a)\n  %zero = icmp eq i64 %a, 0\n  %result = select i1 %zero, i64 42, i64 %value\n  ret i64 %result\n}}\n"
        );
        for (kind, instruction, metadata) in [
            (
                "metadata-id",
                "%value = call i64 @llvm.ctpop.i64(i64 %a), !range !0",
                "!0 = !{i64 1, i64 65}\n",
            ),
            (
                "metadata-inline",
                "%value = call i64 @llvm.ctpop.i64(i64 %a), !range !{i64 1, i64 65}",
                "",
            ),
            (
                "return-attribute",
                "%value = call range(i64 1, 65) i64 @llvm.ctpop.i64(i64 %a)",
                "",
            ),
            (
                "argument-attribute",
                "%value = call i64 @llvm.ctpop.i64(i64 range(i64 1, -1) %a)",
                "",
            ),
        ] {
            let constrained = format!(
                "{preamble}declare i64 @llvm.ctpop.i64(i64)\n\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  {instruction}\n  ret i64 %value\n}}\n{metadata}"
            );
            for policy in ["exclude", "preserve-symbolic"] {
                for side in ["source", "target"] {
                    let mut request = request();
                    request.relation = "refinement".to_owned();
                    request.direction = if side == "source" {
                        "source-to-target"
                    } else {
                        "target-to-source"
                    }
                    .to_owned();
                    request.poison_policy = policy.to_owned();
                    request.permitted_externals = vec!["llvm.ctpop.i64".to_owned()];
                    let name = format!("{kind}-{policy}-{side}");
                    let case_root = directory.path().join(&name);
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &constrained } else { &plain },
                        )
                        .unwrap();
                    }
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    if policy == "preserve-symbolic" {
                        assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                        assert_eq!(
                            report["replay"]["outcome"], "symbolic",
                            "{name}: {report}"
                        );
                    } else {
                        assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                        assert!(report.get("replay").is_none(), "{name}: {report}");
                    }
                }
            }
        }
    }

    #[test]
    fn floating_contraction_refuses_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (kind, callee) in [
            ("fmuladd", "llvm.fmuladd.f64"),
            ("escaped-fmuladd", r#""llvm.fmul\61dd.f64""#),
            ("contract", ""),
        ] {
            let (selected, result) = if callee.is_empty() {
                (
                    format!(
                        "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  %product = fmul contract double 0x3FF0000000000001, 0x3FEFFFFFFFFFFFFE\n  %value = fadd contract double %product, -1.0\n  %bits = bitcast double %value to i64\n  ret i64 %bits\n}}\n"
                    ),
                    "13362180094408261632",
                )
            } else {
                (
                    format!(
                        "{preamble}declare double @{callee}(double, double, double)\n\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call double @{callee}(double 0x3FF0000000000001, double 0x3FEFFFFFFFFFFFFE, double -1.0)\n  %bits = bitcast double %value to i64\n  ret i64 %bits\n}}\n"
                    ),
                    "0",
                )
            };
            let plain = format!(
                "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 {result}\n}}\n"
            );
            for policy in ["exclude", "preserve-symbolic"] {
                for side in ["source", "target"] {
                    let mut request = request();
                    request.relation = "refinement".to_owned();
                    request.direction = if side == "source" {
                        "source-to-target"
                    } else {
                        "target-to-source"
                    }
                    .to_owned();
                    request.poison_policy = policy.to_owned();
                    if !callee.is_empty() {
                        request.permitted_externals = vec!["llvm.fmuladd.f64".to_owned()];
                    }
                    let name = format!("{kind}-{policy}-{side}");
                    let case_root = directory.path().join(&name);
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &selected } else { &plain },
                        )
                        .unwrap();
                    }
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    if policy == "preserve-symbolic" {
                        assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                        assert_eq!(
                            report["replay"]["outcome"], "symbolic",
                            "{name}: {report}"
                        );
                    } else {
                        assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                        assert!(report.get("replay").is_none(), "{name}: {report}");
                    }
                }
            }
        }
    }

    #[test]
    fn floating_min_max_constant_operands_exclude_nan() {
        for (arguments, expected) in [
            ("(double 0.0, double -0.0)", true),
            ("(float 1.0, float -2.0)", true),
            ("(double 1.0e+00, double 2.0e+00)", true),
            ("(float 1.0E+00, float 2.0E+00)", true),
            ("(double 1.0e-01, double 2.0e-01)", true),
            ("(double noundef 1.0, double noundef 2.0)", true),
            ("(/* NaN */ double 1.0, double 2.0)", true),
            (
                "(double 0x7FF0000000000000, double 0xFFF0000000000000)",
                true,
            ),
            ("(float 0x3FF0000000000000, float 0x4000000000000000)", true),
            ("(double 0x7FF8000000000001, double 1.0)", false),
            ("(double 1.0, double 0xFFF8000000000001)", false),
            ("(double 0x7FF0000000000001, double 1.0)", false),
            ("(float 0x7FF8000020000000, float 1.0)", false),
            ("(double %value, double 1.0)", false),
            ("(double 1.0, double %value)", false),
            ("(float 1.0, double 2.0)", false),
            ("(i64 1, i64 2)", false),
            (
                "(<2 x double> zeroinitializer, <2 x double> zeroinitializer)",
                false,
            ),
            ("(double 1.0)", false),
            ("(double 1.0e+, double 2.0)", false),
            ("(double 1.0, double 2.0, double 3.0)", false),
        ] {
            assert_eq!(
                intrinsic_has_float_constants(arguments, 0, b",)", |_, value| !value.is_nan())
                    .unwrap(),
                expected,
                "{arguments}"
            );
        }
    }

    #[test]
    fn floating_min_max_nan_operands_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain = format!(
            "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 9221120237041090560\n}}\n"
        );
        for symbol in [
            "llvm.minnum",
            "llvm.minnum.f64",
            "llvm.maxnum",
            "llvm.maxnum.f64",
            "llvm.minimum",
            "llvm.minimum.f64",
            "llvm.maximum",
            "llvm.maximum.f64",
            "llvm.minimumnum",
            "llvm.minimumnum.f64",
            "llvm.maximumnum",
            "llvm.maximumnum.f64",
        ] {
            for (kind, arguments) in [
                (
                    "nan",
                    "double 0x7FF8000000000001, double 0x7FF8000000000002",
                ),
                ("variable", "double %input, double 1.0"),
            ] {
                let selected = format!(
                    "{preamble}declare double @{symbol}(double, double)\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %input = bitcast i64 %a to double\n  %value = call double @{symbol}({arguments})\n  %bits = bitcast double %value to i64\n  ret i64 %bits\n}}\n"
                );
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = if side == "source" {
                            "source-to-target"
                        } else {
                            "target-to-source"
                        }
                        .to_owned();
                        request.poison_policy = policy.to_owned();
                        request.permitted_externals = vec![symbol.to_owned()];
                        let name = format!("{symbol}-{kind}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &selected } else { &plain },
                            )
                            .unwrap();
                        }
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn floating_fma_non_finite_operands_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (float, suffix, nan, input, returned, preferred) in [
            (
                "double",
                "f64",
                "0x7FF8000000000001",
                "%input = bitcast i64 %a to double",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
                0x7FF8000000000000_u64,
            ),
            (
                "float",
                "f32",
                "0x7FF8000020000000",
                "%low = trunc i64 %a to i32\n  %input = bitcast i32 %low to float",
                "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
                0x7FC00000,
            ),
        ] {
            for intrinsic in [format!("llvm.fma.{suffix}"), "llvm.fma".to_owned()] {
                let plain = format!(
                    "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 {preferred}\n}}\n"
                );
                for (kind, operands) in [
                    ("nan-first", [nan, "1.0", "0.0"]),
                    ("nan-second", ["1.0", nan, "0.0"]),
                    ("nan-third", ["1.0", "1.0", nan]),
                    ("infinity", ["0.0", "0x7FF0000000000000", "1.0"]),
                    ("variable-first", ["%input", "1.0", "0.0"]),
                    ("variable-second", ["1.0", "%input", "0.0"]),
                    ("variable-third", ["1.0", "1.0", "%input"]),
                ] {
                    let arguments = operands.map(|value| format!("{float} {value}")).join(", ");
                    let selected = format!(
                        "{preamble}declare {float} @{intrinsic}({float}, {float}, {float})\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  {input}\n  %value = call {float} @{intrinsic}({arguments})\n  %later = call {float} @{intrinsic}({float} 1.0, {float} 1.0, {float} 0.0)\n  {returned}\n}}\n"
                    );
                    for policy in ["exclude", "preserve-symbolic"] {
                        for side in ["source", "target"] {
                            let mut request = request();
                            request.relation = "refinement".to_owned();
                            request.direction = if side == "source" {
                                "source-to-target"
                            } else {
                                "target-to-source"
                            }
                            .to_owned();
                            request.poison_policy = policy.to_owned();
                            request.permitted_externals = vec![intrinsic.clone()];
                            let name = format!("{intrinsic}-{suffix}-{kind}-{policy}-{side}");
                            let case_root = directory.path().join(&name);
                            fs::create_dir(&case_root).unwrap();
                            for role in ["source", "target"] {
                                fs::write(
                                    case_root.join(format!("{role}.ll")),
                                    if role == side { &selected } else { &plain },
                                )
                                .unwrap();
                            }
                            let request_path = case_root.join("request.json");
                            fs::write(&request_path, serde_json::to_vec(&request).unwrap())
                                .unwrap();
                            let out = case_root.join("out");
                            assert!(
                                !run(Options {
                                    common: CommonOptions {
                                        out: out.clone(),
                                        toolchain: crate::PINNED_RUST.to_owned(),
                                        timeout_ms: 30_000,
                                        max_storage_mib: 64,
                                        min_free_mib: 0,
                                        check_lifecycle: false,
                                    },
                                    request: Some(request_path),
                                    replay: None,
            alive_tv: None,
                                })
                                .unwrap()
                            );
                            let report: Value =
                                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                    .unwrap();
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn floating_power_unsafe_operands_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (float, suffix, nan, signaling, input, returned, preferred) in [
            (
                "double",
                "f64",
                "0x7FF8000000000001",
                "0x7FF0000000000001",
                "%input = bitcast i64 %a to double",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
                0x7FF8000000000000_u64,
            ),
            (
                "float",
                "f32",
                "0x7FF8000020000000",
                "0x7FF0000020000000",
                "%low = trunc i64 %a to i32\n  %input = bitcast i32 %low to float",
                "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
                0x7FC00000,
            ),
        ] {
            for symbol in [format!("llvm.pow.{suffix}"), "llvm.pow".to_owned()] {
                let plain = format!(
                    "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 {preferred}\n}}\n"
                );
                for (kind, operands) in [
                    ("nan-base", [nan, "2.0"]),
                    ("nan-exponent", ["2.0", nan]),
                    ("signaling-base", [signaling, "2.0"]),
                    ("signaling-exponent", ["2.0", signaling]),
                    ("infinite-base", ["0x7FF0000000000000", "2.0"]),
                    ("infinite-exponent", ["2.0", "0x7FF0000000000000"]),
                    ("negative-infinite-base", ["0xFFF0000000000000", "2.0"]),
                    ("negative-infinite-exponent", ["2.0", "0xFFF0000000000000"]),
                    ("variable-base", ["%input", "2.0"]),
                    ("variable-exponent", ["2.0", "%input"]),
                    ("negative-fraction", ["-1.0", "0.5"]),
                    ("negative-fraction-exponent", ["-1.0", "-0.5"]),
                ] {
                    let arguments = operands.map(|value| format!("{float} {value}")).join(", ");
                    let selected = format!(
                        "{preamble}declare {float} @{symbol}({float}, {float})\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  {input}\n  %value = call {float} @{symbol}({arguments})\n  %later = call {float} @{symbol}({float} 2.0, {float} 3.0)\n  {returned}\n}}\n"
                    );
                    for policy in ["exclude", "preserve-symbolic"] {
                        for side in ["source", "target"] {
                            let mut request = request();
                            request.relation = "refinement".to_owned();
                            request.direction = if side == "source" {
                                "source-to-target"
                            } else {
                                "target-to-source"
                            }
                            .to_owned();
                            request.poison_policy = policy.to_owned();
                            request.permitted_externals = vec![symbol.clone()];
                            let name = format!("{symbol}-{suffix}-{kind}-{policy}-{side}");
                            let case_root = directory.path().join(&name);
                            fs::create_dir(&case_root).unwrap();
                            for role in ["source", "target"] {
                                fs::write(
                                    case_root.join(format!("{role}.ll")),
                                    if role == side { &selected } else { &plain },
                                )
                                .unwrap();
                            }
                            let request_path = case_root.join("request.json");
                            fs::write(&request_path, serde_json::to_vec(&request).unwrap())
                                .unwrap();
                            let out = case_root.join("out");
                            assert!(
                                !run(Options {
                                    common: CommonOptions {
                                        out: out.clone(),
                                        toolchain: crate::PINNED_RUST.to_owned(),
                                        timeout_ms: 30_000,
                                        max_storage_mib: 64,
                                        min_free_mib: 0,
                                        check_lifecycle: false,
                                    },
                                    request: Some(request_path),
                                    replay: None,
            alive_tv: None,
                                })
                                .unwrap()
                            );
                            let report: Value =
                                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                    .unwrap();
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn integer_power_results_do_not_refute_llvm_rounding_or_nan_choices() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (float, suffix, nan, finite, returned, preferred, alternate) in [
            (
                "double",
                "f64",
                "0x7FF800000000002A",
                "0x3FF199999999999A",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
                0x7FF8000000000000_u64,
                4609272539387080058_u64,
            ),
            (
                "float",
                "f32",
                "0x7FF8000540000000",
                "0x3FF3333340000000",
                "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
                0x7FC00000,
                1074050525,
            ),
        ] {
            for symbol in [format!("llvm.powi.{suffix}.i32"), "llvm.powi".to_owned()] {
                for (kind, base, exponent, target) in [
                    ("nan", nan, 3, preferred),
                    ("rounding", finite, 4, alternate),
                ] {
                    let selected = format!(
                        "{preamble}declare {float} @{symbol}({float}, i32)\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call {float} @{symbol}({float} {base}, i32 {exponent})\n  {returned}\n}}\n"
                    );
                    let plain = format!(
                        "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 {target}\n}}\n"
                    );
                    for policy in ["exclude", "preserve-symbolic"] {
                        for side in ["source", "target"] {
                            let mut request = request();
                            request.relation = "refinement".to_owned();
                            request.direction = if side == "source" {
                                "source-to-target"
                            } else {
                                "target-to-source"
                            }
                            .to_owned();
                            request.poison_policy = policy.to_owned();
                            request.permitted_externals = vec![symbol.clone()];
                            let name = format!("{symbol}-{suffix}-{kind}-{policy}-{side}");
                            let case_root = directory.path().join(&name);
                            fs::create_dir(&case_root).unwrap();
                            for role in ["source", "target"] {
                                fs::write(
                                    case_root.join(format!("{role}.ll")),
                                    if role == side { &selected } else { &plain },
                                )
                                .unwrap();
                            }
                            let request_path = case_root.join("request.json");
                            fs::write(&request_path, serde_json::to_vec(&request).unwrap())
                                .unwrap();
                            let out = case_root.join("out");
                            assert!(
                                !run(Options {
                                    common: CommonOptions {
                                        out: out.clone(),
                                        toolchain: crate::PINNED_RUST.to_owned(),
                                        timeout_ms: 30_000,
                                        max_storage_mib: 64,
                                        min_free_mib: 0,
                                        check_lifecycle: false,
                                    },
                                    request: Some(request_path),
                                    replay: None,
            alive_tv: None,
                                })
                                .unwrap()
                            );
                            let report: Value =
                                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                    .unwrap();
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn floating_trig_non_finite_operands_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (float, suffix, nan, signaling, input, returned, preferred) in [
            (
                "double",
                "f64",
                "0x7FF8000000000001",
                "0x7FF0000000000001",
                "%input = bitcast i64 %a to double",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
                0x7FF8000000000000_u64,
            ),
            (
                "float",
                "f32",
                "0x7FF8000020000000",
                "0x7FF0000020000000",
                "%low = trunc i64 %a to i32\n  %input = bitcast i32 %low to float",
                "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
                0x7FC00000,
            ),
        ] {
            for intrinsic in ["llvm.sin", "llvm.cos"] {
                for symbol in [format!("{intrinsic}.{suffix}"), intrinsic.to_owned()] {
                    let plain = format!(
                        "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 {preferred}\n}}\n"
                    );
                    for (kind, operand) in [
                        ("quiet-nan", nan),
                        ("signaling-nan", signaling),
                        ("infinity", "0x7FF0000000000000"),
                        ("negative-infinity", "0xFFF0000000000000"),
                        ("variable", "%input"),
                    ] {
                        let selected = format!(
                            "{preamble}declare {float} @{symbol}({float})\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  {input}\n  %value = call {float} @{symbol}({float} {operand})\n  %later = call {float} @{symbol}({float} 0.0)\n  {returned}\n}}\n"
                        );
                        for policy in ["exclude", "preserve-symbolic"] {
                            for side in ["source", "target"] {
                                let mut request = request();
                                request.relation = "refinement".to_owned();
                                request.direction = if side == "source" {
                                    "source-to-target"
                                } else {
                                    "target-to-source"
                                }
                                .to_owned();
                                request.poison_policy = policy.to_owned();
                                request.permitted_externals = vec![symbol.clone()];
                                let name = format!("{symbol}-{suffix}-{kind}-{policy}-{side}");
                                let case_root = directory.path().join(&name);
                                fs::create_dir(&case_root).unwrap();
                                for role in ["source", "target"] {
                                    fs::write(
                                        case_root.join(format!("{role}.ll")),
                                        if role == side { &selected } else { &plain },
                                    )
                                    .unwrap();
                                }
                                let request_path = case_root.join("request.json");
                                fs::write(&request_path, serde_json::to_vec(&request).unwrap())
                                    .unwrap();
                                let out = case_root.join("out");
                                assert!(
                                    !run(Options {
                                        common: CommonOptions {
                                            out: out.clone(),
                                            toolchain: crate::PINNED_RUST.to_owned(),
                                            timeout_ms: 30_000,
                                            max_storage_mib: 64,
                                            min_free_mib: 0,
                                            check_lifecycle: false,
                                        },
                                        request: Some(request_path),
                                        replay: None,
            alive_tv: None,
                                    })
                                    .unwrap()
                                );
                                let report: Value = serde_json::from_slice(
                                    &fs::read(out.join("report.json")).unwrap(),
                                )
                                .unwrap();
                                if policy == "preserve-symbolic" {
                                    assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                    assert_eq!(
                                        report["replay"]["outcome"], "symbolic",
                                        "{name}: {report}"
                                    );
                                } else {
                                    assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                    assert!(report.get("replay").is_none(), "{name}: {report}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn floating_unary_nan_operands_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for intrinsic in [
            "llvm.floor",
            "llvm.ceil",
            "llvm.trunc",
            "llvm.round",
            "llvm.roundeven",
            "llvm.rint",
            "llvm.nearbyint",
            "llvm.canonicalize",
            "llvm.exp",
            "llvm.exp2",
        ] {
            for (float, suffix, nan, signaling, input, returned, preferred) in [
                (
                    "double",
                    "f64",
                    "0x7FF800000000002A",
                    "0x7FF000000000002A",
                    "%input = bitcast i64 %a to double",
                    "%bits = bitcast double %value to i64\n  ret i64 %bits",
                    0x7FF8000000000000u64,
                ),
                (
                    "float",
                    "f32",
                    "0x7FF8000540000000",
                    "0x7FF0000540000000",
                    "%low = trunc i64 %a to i32\n  %input = bitcast i32 %low to float",
                    "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
                    0x7FC00000u64,
                ),
            ] {
                for symbol in [format!("{intrinsic}.{suffix}"), intrinsic.to_owned()] {
                    let plain_bits = if intrinsic == "llvm.canonicalize" {
                        if suffix == "f64" {
                            0xFFF800000000002A
                        } else {
                            0xFFC0002A
                        }
                    } else {
                        preferred
                    };
                    let plain = format!(
                        "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 {plain_bits}\n}}\n"
                    );
                    for (kind, operand) in [
                        ("quiet-nan", nan),
                        ("signaling-nan", signaling),
                        ("variable", "%input"),
                        ("later-safe", nan),
                    ] {
                        let later_call = if kind == "later-safe" {
                            format!("  %safe = call {float} @{symbol}({float} 0.0)\n")
                        } else {
                            String::new()
                        };
                        let selected = format!(
                            "{preamble}declare {float} @{symbol}({float})\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  {input}\n  %value = call {float} @{symbol}({float} {operand})\n{later_call}  {returned}\n}}\n"
                        );
                        for policy in ["exclude", "preserve-symbolic"] {
                            for side in ["source", "target"] {
                                let mut request = request();
                                request.relation = "refinement".to_owned();
                                request.direction = if side == "source" {
                                    "source-to-target"
                                } else {
                                    "target-to-source"
                                }
                                .to_owned();
                                request.poison_policy = policy.to_owned();
                                request.permitted_externals = vec![symbol.clone()];
                                let name = format!("{symbol}-{suffix}-{kind}-{policy}-{side}");
                                let case_root = directory.path().join(&name);
                                fs::create_dir(&case_root).unwrap();
                                for role in ["source", "target"] {
                                    fs::write(
                                        case_root.join(format!("{role}.ll")),
                                        if role == side { &selected } else { &plain },
                                    )
                                    .unwrap();
                                }
                                let request_path = case_root.join("request.json");
                                fs::write(&request_path, serde_json::to_vec(&request).unwrap())
                                    .unwrap();
                                let out = case_root.join("out");
                                assert!(
                                    !run(Options {
                                        common: CommonOptions {
                                            out: out.clone(),
                                            toolchain: crate::PINNED_RUST.to_owned(),
                                            timeout_ms: 30_000,
                                            max_storage_mib: 64,
                                            min_free_mib: 0,
                                            check_lifecycle: false,
                                        },
                                        request: Some(request_path),
                                        replay: None,
            alive_tv: None,
                                    })
                                    .unwrap()
                                );
                                let report: Value = serde_json::from_slice(
                                    &fs::read(out.join("report.json")).unwrap(),
                                )
                                .unwrap();
                                if policy == "preserve-symbolic" {
                                    assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                    assert_eq!(
                                        report["replay"]["outcome"], "symbolic",
                                        "{name}: {report}"
                                    );
                                } else {
                                    assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                    assert!(report.get("replay").is_none(), "{name}: {report}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn floating_nonnegative_intrinsics_refuse_unsafe_operands_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (float, width, symbol, nan, input, returned, preferred) in [
            (
                "double",
                "64",
                "llvm.sqrt.f64",
                "0x7FF800000000002A",
                "%input = bitcast i64 %a to double",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
                0x7FF8000000000000u64,
            ),
            (
                "float",
                "32",
                "llvm.sqrt.f32",
                "0x7FF8000540000000",
                "%low = trunc i64 %a to i32\n  %input = bitcast i32 %low to float",
                "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
                0x7FC00000u64,
            ),
            (
                "double",
                "64",
                "llvm.sqrt",
                "0x7FF800000000002A",
                "%input = bitcast i64 %a to double",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
                0x7FF8000000000000u64,
            ),
            (
                "double",
                "64",
                "llvm.log.f64",
                "0x7FF800000000002A",
                "%input = bitcast i64 %a to double",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
                0x7FF8000000000000u64,
            ),
            (
                "float",
                "32",
                "llvm.log.f32",
                "0x7FF8000540000000",
                "%low = trunc i64 %a to i32\n  %input = bitcast i32 %low to float",
                "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
                0x7FC00000u64,
            ),
            (
                "double",
                "64",
                "llvm.log2.f64",
                "0x7FF800000000002A",
                "%input = bitcast i64 %a to double",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
                0x7FF8000000000000u64,
            ),
            (
                "float",
                "32",
                "llvm.log2.f32",
                "0x7FF8000540000000",
                "%low = trunc i64 %a to i32\n  %input = bitcast i32 %low to float",
                "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
                0x7FC00000u64,
            ),
            (
                "double",
                "64",
                "llvm.log10.f64",
                "0x7FF800000000002A",
                "%input = bitcast i64 %a to double",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
                0x7FF8000000000000u64,
            ),
            (
                "float",
                "32",
                "llvm.log10.f32",
                "0x7FF8000540000000",
                "%low = trunc i64 %a to i32\n  %input = bitcast i32 %low to float",
                "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
                0x7FC00000u64,
            ),
        ] {
            let plain = format!(
                "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 {preferred}\n}}\n"
            );
            for (kind, operand) in [
                ("nan", nan),
                ("negative", "-1.0"),
                ("negative-infinity", "0xFFF0000000000000"),
                ("variable", "%input"),
                ("later-safe", nan),
            ] {
                let later_call = if kind == "later-safe" {
                    format!("  %safe = call {float} @{symbol}({float} 1.0)\n")
                } else {
                    String::new()
                };
                let selected = format!(
                    "{preamble}declare {float} @{symbol}({float})\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  {input}\n  %value = call {float} @{symbol}({float} {operand})\n{later_call}  {returned}\n}}\n"
                );
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = if side == "source" {
                            "source-to-target"
                        } else {
                            "target-to-source"
                        }
                        .to_owned();
                        request.poison_policy = policy.to_owned();
                        request.permitted_externals = vec![symbol.to_owned()];
                        let name = format!("{symbol}-{width}-{kind}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &selected } else { &plain },
                            )
                            .unwrap();
                        }
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn floating_sqrt_preserves_signed_zero_and_infinity() {
        if tools::locate(None, "clang").is_err() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (float, width, returned, zero, infinity) in [
            (
                "double",
                "64",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
                0x8000000000000000u64,
                0x7FF0000000000000u64,
            ),
            (
                "float",
                "32",
                "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
                0x80000000u64,
                0x7F800000u64,
            ),
        ] {
            for (kind, operand, expected) in [
                ("negative-zero", "-0.0", zero),
                ("infinity", "0x7FF0000000000000", infinity),
            ] {
                let name = format!("{width}-{kind}");
                let case_root = directory.path().join(&name);
                fs::create_dir(&case_root).unwrap();
                fs::write(
                    case_root.join("source.ll"),
                    format!(
                        "{preamble}declare {float} @llvm.sqrt.f{width}({float})\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call {float} @llvm.sqrt.f{width}({float} {operand})\n  {returned}\n}}\n"
                    ),
                )
                .unwrap();
                fs::write(
                    case_root.join("target.ll"),
                    format!(
                        "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 {expected}\n}}\n"
                    ),
                )
                .unwrap();
                let mut request = request();
                request.permitted_externals = vec![format!("llvm.sqrt.f{width}")];
                let request_path = case_root.join("request.json");
                fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                let out = case_root.join("out");
                run(Options {
                    common: CommonOptions {
                        out: out.clone(),
                        toolchain: crate::PINNED_RUST.to_owned(),
                        timeout_ms: 30_000,
                        max_storage_mib: 64,
                        min_free_mib: 0,
                        check_lifecycle: false,
                    },
                    request: Some(request_path),
                    replay: None,
            alive_tv: None,
                })
                .unwrap();
                let report: Value =
                    serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
                assert_eq!(report["replay"]["outcome"], "agreement", "{name}: {report}");
                assert_eq!(
                    report["replay"]["samples"][0]["source"],
                    expected.to_string(),
                    "{name}: {report}"
                );
            }
        }
    }

    #[test]
    fn floating_binary_nan_results_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain =
            format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 0\n}}\n");
        for (float, width, nan, input, returned) in [
            (
                "double",
                "64",
                "0x7FF8000000000001",
                "%input = bitcast i64 %a to double",
                "%bits = bitcast double %value to i64\n  ret i64 %bits",
            ),
            (
                "float",
                "32",
                "0x7FF8000020000000",
                "%low = trunc i64 %a to i32\n  %input = bitcast i32 %low to float",
                "%bits = bitcast float %value to i32\n  %wide = zext i32 %bits to i64\n  ret i64 %wide",
            ),
        ] {
            for operation in ["fadd", "fsub", "fmul", "fdiv", "frem"] {
                for (kind, first, second) in [
                    ("nan-first", nan, "1.0"),
                    ("nan-second", "1.0", nan),
                    ("variable-first", "%input", "1.0"),
                    ("variable-second", "1.0", "%input"),
                    ("infinity", "0x7FF0000000000000", "1.0"),
                    ("positive-zero-divisor", "0.0", "0.0"),
                    ("negative-zero-divisor", "0.0", "-0.0"),
                ] {
                    if kind.ends_with("zero-divisor") && !matches!(operation, "fdiv" | "frem") {
                        continue;
                    }
                    let selected = format!(
                        "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  {input}\n  %value = {operation} {float} {first}, {second}\n  %later = {operation} {float} 1.0, 1.0\n  {returned}\n}}\n"
                    );
                    for policy in ["exclude", "preserve-symbolic"] {
                        for side in ["source", "target"] {
                            let mut request = request();
                            request.relation = "refinement".to_owned();
                            request.direction = if side == "source" {
                                "source-to-target"
                            } else {
                                "target-to-source"
                            }
                            .to_owned();
                            request.poison_policy = policy.to_owned();
                            let name = format!("{operation}-{width}-{kind}-{policy}-{side}");
                            let case_root = directory.path().join(&name);
                            fs::create_dir(&case_root).unwrap();
                            for role in ["source", "target"] {
                                fs::write(
                                    case_root.join(format!("{role}.ll")),
                                    if role == side { &selected } else { &plain },
                                )
                                .unwrap();
                            }
                            let request_path = case_root.join("request.json");
                            fs::write(&request_path, serde_json::to_vec(&request).unwrap())
                                .unwrap();
                            let out = case_root.join("out");
                            assert!(
                                !run(Options {
                                    common: CommonOptions {
                                        out: out.clone(),
                                        toolchain: crate::PINNED_RUST.to_owned(),
                                        timeout_ms: 30_000,
                                        max_storage_mib: 64,
                                        min_free_mib: 0,
                                        check_lifecycle: false,
                                    },
                                    request: Some(request_path),
                                    replay: None,
            alive_tv: None,
                                })
                                .unwrap()
                            );
                            let report: Value =
                                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                    .unwrap();
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unsupported_float_flags_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain =
            format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 0\n}}\n");
        let reciprocal = format!(
            "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 4610184818551597738\n}}\n"
        );
        for (kind, declaration, instruction, other) in [
            (
                "arithmetic",
                "",
                "%value = fadd nsz double -0.0, -0.0",
                &plain,
            ),
            (
                "intrinsic",
                "declare double @llvm.minnum.f64(double, double)\n",
                "%value = call nsz double @llvm.minnum.f64(double 0.0, double -0.0)",
                &plain,
            ),
            (
                "reassoc",
                "",
                "%first = fadd reassoc double 36028797018963968.0, -36028797018963968.0\n  %value = fadd reassoc double %first, 1.0",
                &plain,
            ),
            (
                "arcp",
                "",
                "%value = fdiv arcp double 5.0, 3.0",
                &reciprocal,
            ),
            (
                "afn",
                "declare double @llvm.sqrt.f64(double)\n",
                "%value = call afn double @llvm.sqrt.f64(double 2.0)",
                &plain,
            ),
        ] {
            let selected = format!(
                "{preamble}{declaration}\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  {instruction}\n  %bits = bitcast double %value to i64\n  ret i64 %bits\n}}\n"
            );
            for policy in ["exclude", "preserve-symbolic"] {
                for side in ["source", "target"] {
                    let mut request = request();
                    request.relation = "refinement".to_owned();
                    request.direction = if side == "source" {
                        "source-to-target"
                    } else {
                        "target-to-source"
                    }
                    .to_owned();
                    request.poison_policy = policy.to_owned();
                    if !declaration.is_empty() {
                        request.permitted_externals =
                            vec!["llvm.minnum.f64".to_owned(), "llvm.sqrt.f64".to_owned()];
                    }
                    let name = format!("{kind}-{policy}-{side}");
                    let case_root = directory.path().join(&name);
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &selected } else { other },
                        )
                        .unwrap();
                    }
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    if policy == "preserve-symbolic" {
                        assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                        assert_eq!(
                            report["replay"]["outcome"], "symbolic",
                            "{name}: {report}"
                        );
                    } else {
                        assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                        assert!(report.get("replay").is_none(), "{name}: {report}");
                    }
                }
            }
        }
    }

    #[test]
    fn integer_rounding_intrinsics_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain =
            format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 42\n}}\n");
        for intrinsic in ["llvm.lround", "llvm.llround", "llvm.lrint", "llvm.llrint"] {
            let symbol = format!("{intrinsic}.i64.f64");
            for (spelling, callee) in [
                ("plain", symbol.clone()),
                (
                    "escaped",
                    format!("\"{}\"", symbol.replacen('r', r"\72", 1)),
                ),
            ] {
                let rounded = format!(
                    "{preamble}declare i64 @{callee}(double)\n\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call i64 @{callee}(double 0x43F0000000000000)\n  ret i64 %value\n}}\n"
                );
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = if side == "source" {
                            "source-to-target"
                        } else {
                            "target-to-source"
                        }
                        .to_owned();
                        request.poison_policy = policy.to_owned();
                        request.permitted_externals = vec![symbol.clone()];
                        let name = format!("{intrinsic}-{spelling}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &rounded } else { &plain },
                            )
                            .unwrap();
                        }
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fixed_point_multiplications_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (intrinsic, left, right, scale, target) in [
            ("llvm.smul.fix.i64", "9223372036854775807", "2", "0", "42"),
            ("llvm.umul.fix.i64", "18446744073709551615", "2", "0", "42"),
            ("llvm.smul.fix.i64", "7", "1", "1", "4"),
            ("llvm.umul.fix.i64", "7", "1", "1", "4"),
            ("llvm.smul.fix.sat.i64", "7", "1", "1", "4"),
            ("llvm.umul.fix.sat.i64", "7", "1", "1", "4"),
        ] {
            let plain = format!(
                "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 {target}\n}}\n"
            );
            for (spelling, callee) in [
                ("plain", intrinsic.to_owned()),
                (
                    "escaped",
                    format!("\"{}\"", intrinsic.replacen("fix", r"f\69x", 1)),
                ),
            ] {
                let multiplied = format!(
                    "{preamble}declare i64 @{callee}(i64, i64, i32 immarg)\n\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call i64 @{callee}(i64 {left}, i64 {right}, i32 {scale})\n  ret i64 %value\n}}\n"
                );
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = if side == "source" {
                            "source-to-target"
                        } else {
                            "target-to-source"
                        }
                        .to_owned();
                        request.poison_policy = policy.to_owned();
                        request.permitted_externals = vec![intrinsic.to_owned()];
                        let name = format!("{intrinsic}-{scale}-{spelling}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &multiplied } else { &plain },
                            )
                            .unwrap();
                        }
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fixed_point_divisions_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain =
            format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 42\n}}\n");
        for intrinsic in [
            "llvm.sdiv.fix.i64",
            "llvm.udiv.fix.i64",
            "llvm.sdiv.fix.sat.i64",
            "llvm.udiv.fix.sat.i64",
        ] {
            for (spelling, callee) in [
                ("plain", intrinsic.to_owned()),
                (
                    "escaped",
                    format!("\"{}\"", intrinsic.replacen("fix", r"f\69x", 1)),
                ),
            ] {
                let divided = format!(
                    "{preamble}declare i64 @{callee}(i64, i64, i32 immarg)\n\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call i64 @{callee}(i64 7, i64 0, i32 0)\n  ret i64 %value\n}}\n"
                );
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = if side == "source" {
                            "source-to-target"
                        } else {
                            "target-to-source"
                        }
                        .to_owned();
                        request.poison_policy = policy.to_owned();
                        request.permitted_externals = vec![intrinsic.to_owned()];
                        let name = format!("{intrinsic}-{spelling}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &divided } else { &plain },
                            )
                            .unwrap();
                        }
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn counter_intrinsics_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (index, (intrinsic, symbol)) in [
            ("llvm.readcyclecounter", "llvm.readcyclecounter"),
            ("llvm.readcyclecounter", r#""llvm.\72eadcyclecounter""#),
            ("llvm.readsteadycounter", "llvm.readsteadycounter"),
            ("llvm.readsteadycounter", r#""llvm.\72eadsteadycounter""#),
        ]
        .into_iter()
        .enumerate()
        {
            let counted = format!(
                "{preamble}declare i64 @{symbol}()\n\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call i64 @{symbol}()\n  ret i64 %value\n}}\n"
            );
            for policy in ["exclude", "preserve-symbolic"] {
                for side in ["source", "target"] {
                    let mut request = request();
                    request.poison_policy = policy.to_owned();
                    request.permitted_externals = vec![intrinsic.to_owned()];
                    let name = format!("{index}-{policy}-{side}");
                    let case_root = directory.path().join(&name);
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &counted } else { &template },
                        )
                        .unwrap();
                    }
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    if policy == "preserve-symbolic" {
                        assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                        assert_eq!(
                            report["replay"]["outcome"], "symbolic",
                            "{name}: {report}"
                        );
                    } else {
                        assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                        assert!(report.get("replay").is_none(), "{name}: {report}");
                    }
                }
            }
        }
    }

    #[test]
    fn register_intrinsics_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (index, (intrinsic, symbol, write)) in [
            ("llvm.read_register.i64", "llvm.read_register.i64", false),
            (
                "llvm.read_register.i64",
                r#""llvm.\72ead_register.i64""#,
                false,
            ),
            (
                "llvm.read_volatile_register.i64",
                "llvm.read_volatile_register.i64",
                false,
            ),
            (
                "llvm.read_volatile_register.i64",
                r#""llvm.\72ead_volatile_register.i64""#,
                false,
            ),
            ("llvm.write_register.i64", "llvm.write_register.i64", true),
            (
                "llvm.write_register.i64",
                r#""llvm.\77rite_register.i64""#,
                true,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let (result, parameters, body) = if write {
                (
                    "void",
                    "metadata, i64",
                    format!("call void @{symbol}(metadata !0, i64 %a)\n  ret i64 0"),
                )
            } else {
                (
                    "i64",
                    "metadata",
                    format!("%value = call i64 @{symbol}(metadata !0)\n  ret i64 %value"),
                )
            };
            let registered = format!(
                "{preamble}declare {result} @{symbol}({parameters})\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  {body}\n}}\n!0 = !{{!\"sp\"}}\n"
            );
            for policy in ["exclude", "preserve-symbolic"] {
                for side in ["source", "target"] {
                    let mut request = request();
                    request.poison_policy = policy.to_owned();
                    request.permitted_externals = vec![intrinsic.to_owned()];
                    let name = format!("{index}-{policy}-{side}");
                    let case_root = directory.path().join(&name);
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &registered } else { &template },
                        )
                        .unwrap();
                    }
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    if policy == "preserve-symbolic" {
                        assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                        assert_eq!(
                            report["replay"]["outcome"], "symbolic",
                            "{name}: {report}"
                        );
                    } else {
                        assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                        assert!(report.get("replay").is_none(), "{name}: {report}");
                    }
                }
            }
        }
    }

    #[test]
    fn unmodeled_external_symbols_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (index, (name, callee, cast)) in [
            ("getpid", "getpid", false),
            ("getpid", r#""\67etpid""#, false),
            ("getpid", "getpid", true),
            ("getppid", "getppid", false),
            ("llvmish", "llvmish", false),
        ]
        .into_iter()
        .enumerate()
        {
            let operand = if cast {
                format!("bitcast (ptr @{callee} to ptr)")
            } else {
                format!("@{callee}")
            };
            let external = format!(
                "{preamble}declare i32 @{callee}()\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %pid = call i32 {operand}()\n  %value = zext i32 %pid to i64\n  ret i64 %value\n}}\n"
            );
            for policy in ["exclude", "preserve-symbolic"] {
                for side in ["source", "target"] {
                    let case_root = directory.path().join(format!("{index}-{policy}-{side}"));
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &external } else { &template },
                        )
                        .unwrap();
                    }
                    let mut request = request();
                    request.poison_policy = policy.to_owned();
                    request.permitted_externals = vec![name.to_owned()];
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    if policy == "preserve-symbolic" {
                        assert_eq!(
                            report["outcome"], "unverified",
                            "{index}-{side}: {report}"
                        );
                        assert_eq!(
                            report["replay"]["outcome"], "symbolic",
                            "{index}-{side}: {report}"
                        );
                    } else {
                        assert_eq!(
                            report["outcome"], "unsupported",
                            "{index}-{side}: {report}"
                        );
                        assert!(
                            report.get("replay").is_none(),
                            "{index}-{side}: {report}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn widenable_conditions_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain =
            format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 0\n}}\n");
        let intrinsic = "llvm.experimental.widenable.condition";
        for (spelling, symbol) in [
            ("plain", intrinsic),
            ("quoted", r#""llvm.experimental.widenable.condition""#),
            ("escaped", r#""llvm.experimental.\77idenable.condition""#),
        ] {
            let choice = format!(
                "{preamble}declare i1 @{symbol}()\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %choice = call i1 @{symbol}()\n  %value = zext i1 %choice to i64\n  ret i64 %value\n}}\n"
            );
            for policy in ["exclude", "preserve-symbolic"] {
                for side in ["source", "target"] {
                    let name = format!("{spelling}-{policy}-{side}");
                    let case_root = directory.path().join(&name);
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &choice } else { &plain },
                        )
                        .unwrap();
                    }
                    let mut request = request();
                    request.relation = "refinement".to_owned();
                    request.direction = if side == "source" {
                        "source-to-target"
                    } else {
                        "target-to-source"
                    }
                    .to_owned();
                    request.poison_policy = policy.to_owned();
                    request.permitted_externals = vec![intrinsic.to_owned()];
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    if policy == "preserve-symbolic" {
                        assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                        assert_eq!(
                            report["replay"]["outcome"], "symbolic",
                            "{name}: {report}"
                        );
                    } else {
                        assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                        assert!(report.get("replay").is_none(), "{name}: {report}");
                    }
                }
            }
        }
    }

    #[test]
    fn runtime_check_policies_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain =
            format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 0\n}}\n");
        for (intrinsic, parameters, arguments) in [
            (
                "llvm.allow.runtime.check",
                "metadata",
                "metadata !\"my_check\"",
            ),
            ("llvm.allow.ubsan.check", "i8 immarg", "i8 5"),
        ] {
            let quoted = format!("\"{intrinsic}\"");
            let escaped = format!("\"{}\"", intrinsic.replace("allow", r"\61llow"));
            for (spelling, symbol) in [
                ("plain", intrinsic),
                ("quoted", quoted.as_str()),
                ("escaped", escaped.as_str()),
            ] {
                let choice = format!(
                    "{preamble}declare i1 @{symbol}({parameters})\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %choice = call i1 @{symbol}({arguments})\n  %value = zext i1 %choice to i64\n  ret i64 %value\n}}\n"
                );
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let name = format!("{intrinsic}-{spelling}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &choice } else { &plain },
                            )
                            .unwrap();
                        }
                        let mut request = request();
                        request.relation = "refinement".to_owned();
                        request.direction = if side == "source" {
                            "source-to-target"
                        } else {
                            "target-to-source"
                        }
                        .to_owned();
                        request.poison_policy = policy.to_owned();
                        request.permitted_externals = vec![intrinsic.to_owned()];
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            if policy == "preserve-symbolic" {
                                assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                                assert_eq!(
                                    report["replay"]["outcome"], "symbolic",
                                    "{name}: {report}"
                                );
                            } else {
                                assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                                assert!(report.get("replay").is_none(), "{name}: {report}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn llvm_assume_refuses_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain =
            format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 %a\n}}\n");
        for (spelling, symbol) in [("plain", "llvm.assume"), ("escaped", r#""llvm.\61ssume""#)] {
            let assumed = format!(
                "{preamble}declare void @{symbol}(i1)\n\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %condition = icmp ult i64 %a, 9223372036854775808\n  call void @{symbol}(i1 %condition)\n  ret i64 %a\n}}\n"
            );
            for policy in ["exclude", "preserve-symbolic"] {
                for side in ["source", "target"] {
                    let mut request = request();
                    request.relation = "refinement".to_owned();
                    request.direction = "source-to-target".to_owned();
                    request.poison_policy = policy.to_owned();
                    request.permitted_externals = vec!["llvm.assume".to_owned()];
                    let name = format!("{spelling}-{policy}-{side}");
                    let case_root = directory.path().join(&name);
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &assumed } else { &plain },
                        )
                        .unwrap();
                    }
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    if policy == "preserve-symbolic" {
                        assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                        assert_eq!(
                            report["replay"]["outcome"], "symbolic",
                            "{name}: {report}"
                        );
                    } else {
                        assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                        assert!(report.get("replay").is_none(), "{name}: {report}");
                    }
                }
            }
        }
    }

    #[test]
    fn symbolic_values_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for value in ["poison", "undef"] {
            for frozen in [false, true] {
                let body = if frozen {
                    format!("%frozen = freeze i64 {value}\n  ret i64 %frozen")
                } else {
                    format!("ret i64 {value}")
                };
                let symbolic =
                    format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  {body}\n}}\n");
                for policy in ["exclude", "preserve-symbolic"] {
                    let mut request = request();
                    request.relation = "refinement".to_owned();
                    request.direction = "source-to-target".to_owned();
                    request.poison_policy = policy.to_owned();
                    for side in ["source", "target"] {
                        let name = format!("{value}-{frozen}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &symbolic } else { &template },
                            )
                            .unwrap();
                        }
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        if policy == "preserve-symbolic" {
                            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
                            assert_eq!(
                                report["replay"]["outcome"], "symbolic",
                                "{name}: {report}"
                            );
                        } else {
                            assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                            assert!(report.get("replay").is_none());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn assembly_refuses_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let (preamble, function) = template.split_once("define ").unwrap();
        for (name, declarations, instruction, externals) in [
            (
                "inline-memory",
                "",
                r#"call void asm sideeffect "str xzr, [sp, #-16]!\0Aadd sp, sp, #16", "~{memory}"()"#,
                Vec::new(),
            ),
            (
                "inline-value",
                "",
                r#"%ignored = call i64 asm sideeffect "mov $0, $1", "=r,r"(i64 %a)"#,
                Vec::new(),
            ),
            (
                "module-memory",
                "module asm \".text\\0A.p2align 2\\0A.globl _compiler_lab_asm_helper\\0A_compiler_lab_asm_helper:\\0Astr xzr, [sp, #-16]!\\0Aadd sp, sp, #16\\0Aret\"\ndeclare void @compiler_lab_asm_helper()\n",
                "call void @compiler_lab_asm_helper()",
                vec!["compiler_lab_asm_helper".to_owned()],
            ),
            (
                "module-directive",
                "module asm \".p2align 2\"\n",
                "",
                Vec::new(),
            ),
        ] {
            let function = function.replacen("{\n", &format!("{{\n  {instruction}\n"), 1);
            let assembly = format!("{preamble}{declarations}\ndefine {function}");
            let mut request = request();
            request.permitted_externals = externals;
            for side in ["source", "target"] {
                let case_root = directory.path().join(format!("{name}-{side}"));
                fs::create_dir(&case_root).unwrap();
                for role in ["source", "target"] {
                    fs::write(
                        case_root.join(format!("{role}.ll")),
                        if role == side { &assembly } else { &template },
                    )
                    .unwrap();
                }
                let request_path = case_root.join("request.json");
                fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                let out = case_root.join("out");
                assert!(
                    !run(Options {
                        common: CommonOptions {
                            out: out.clone(),
                            toolchain: crate::PINNED_RUST.to_owned(),
                            timeout_ms: 30_000,
                            max_storage_mib: 64,
                            min_free_mib: 0,
                            check_lifecycle: false,
                        },
                        request: Some(request_path),
                        replay: None,
            alive_tv: None,
                    })
                    .unwrap()
                );
                let report: Value =
                    serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
                assert_eq!(report["outcome"], "unsupported", "{name}-{side}: {report}");
                assert!(report.get("replay").is_none());
            }
        }
    }

    #[test]
    fn referenced_declaration_attributes_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain =
            format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 0\n}}\n");
        for (spelling, callee) in [
            ("plain", "llvm.bswap.i64"),
            ("escaped", "\"llvm.b\\73wap.i64\""),
        ] {
            let body = format!(
                "define i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call i64 @{callee}(i64 42)\n  ret i64 %value\n}}\n"
            );
            for style in ["direct", "group-before", "group-after"] {
                let attributes = if style == "direct" { "noreturn" } else { "#7" };
                let declaration = format!("declare i64 @{callee}(i64) {attributes}\n");
                for after_body in [false, true] {
                    let module = if after_body {
                        format!("{body}{declaration}")
                    } else {
                        format!("{declaration}{body}")
                    };
                    let selected = match style {
                        "group-before" => {
                            format!("{preamble}attributes #7 = {{ noreturn }}\n{module}")
                        }
                        "group-after" => {
                            format!("{preamble}{module}attributes #7 = {{ noreturn }}\n")
                        }
                        _ => format!("{preamble}{module}"),
                    };
                    for policy in ["exclude", "preserve-symbolic"] {
                        for side in ["source", "target"] {
                            let mut request = request();
                            request.relation = "refinement".to_owned();
                            request.direction = if side == "source" {
                                "source-to-target"
                            } else {
                                "target-to-source"
                            }
                            .to_owned();
                            request.poison_policy = policy.to_owned();
                            request.permitted_externals = vec!["llvm.bswap.i64".to_owned()];
                            let name = format!("{spelling}-{style}-{after_body}-{policy}-{side}");
                            let case_root = directory.path().join(&name);
                            fs::create_dir(&case_root).unwrap();
                            for role in ["source", "target"] {
                                fs::write(
                                    case_root.join(format!("{role}.ll")),
                                    if role == side { &selected } else { &plain },
                                )
                                .unwrap();
                            }
                            let request_path = case_root.join("request.json");
                            fs::write(&request_path, serde_json::to_vec(&request).unwrap())
                                .unwrap();
                            let out = case_root.join("out");
                            assert!(
                                !run(Options {
                                    common: CommonOptions {
                                        out: out.clone(),
                                        toolchain: crate::PINNED_RUST.to_owned(),
                                        timeout_ms: 30_000,
                                        max_storage_mib: 64,
                                        min_free_mib: 0,
                                        check_lifecycle: false,
                                    },
                                    request: Some(request_path),
                                    replay: None,
            alive_tv: None,
                                })
                                .unwrap()
                            );
                            let report: Value =
                                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                    .unwrap();
                            assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                            assert!(report.get("replay").is_none(), "{name}: {report}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unsupported_entry_attributes_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let plain =
            format!("{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 0\n}}\n");
        for (style, suffix) in [
            ("direct", "noreturn"),
            ("aligned-before", "noreturn align 16"),
            ("aligned-after", "align 16 noreturn"),
            ("prefix", "noreturn prefix {i64} {i64 0}"),
            ("group-before", "#7"),
            ("group-after", "#7"),
            ("group-prefix", "#7 prefix {i64} {i64 0}"),
            ("group-aligned", "align 16 #7"),
        ] {
            let definition =
                format!("define i64 @scale_add(i64 %a, i64 %b) {suffix} {{\n  ret i64 42\n}}\n");
            let selected = match style {
                "group-before" => {
                    format!("{preamble}attributes #7 = {{ noreturn }}\n{definition}")
                }
                "group-after" | "group-prefix" | "group-aligned" => {
                    format!("{preamble}{definition}attributes #7 = {{ noreturn }}\n")
                }
                _ => format!("{preamble}{definition}"),
            };
            for policy in ["exclude", "preserve-symbolic"] {
                for side in ["source", "target"] {
                    let mut request = request();
                    request.relation = "refinement".to_owned();
                    request.direction = if side == "source" {
                        "source-to-target"
                    } else {
                        "target-to-source"
                    }
                    .to_owned();
                    request.poison_policy = policy.to_owned();
                    let name = format!("{style}-{policy}-{side}");
                    let case_root = directory.path().join(&name);
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &selected } else { &plain },
                        )
                        .unwrap();
                    }
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                    assert!(report.get("replay").is_none(), "{name}: {report}");
                }
            }
        }
    }

    #[test]
    fn unsupported_parameter_attributes_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        for (name, parameter, attribute) in [
            ("first-inreg", "i64 %a", "inreg"),
            ("second-inreg", "i64 %b", "inreg"),
            ("returned", "i64 %a", "returned"),
        ] {
            let unsupported = template.replacen(
                parameter,
                &parameter.replace("i64 ", &format!("i64 {attribute} ")),
                1,
            );
            for side in ["source", "target"] {
                let case_root = directory.path().join(format!("{name}-{side}"));
                fs::create_dir(&case_root).unwrap();
                for role in ["source", "target"] {
                    fs::write(
                        case_root.join(format!("{role}.ll")),
                        if role == side {
                            &unsupported
                        } else {
                            &template
                        },
                    )
                    .unwrap();
                }
                let request_path = case_root.join("request.json");
                fs::write(&request_path, serde_json::to_vec(&request()).unwrap()).unwrap();
                let out = case_root.join("out");
                assert!(
                    !run(Options {
                        common: CommonOptions {
                            out: out.clone(),
                            toolchain: crate::PINNED_RUST.to_owned(),
                            timeout_ms: 30_000,
                            max_storage_mib: 64,
                            min_free_mib: 0,
                            check_lifecycle: false,
                        },
                        request: Some(request_path),
                        replay: None,
            alive_tv: None,
                    })
                    .unwrap()
                );
                let report: Value =
                    serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
                assert_eq!(report["outcome"], "unsupported", "{name}-{side}: {report}");
                assert!(report.get("replay").is_none());
            }
        }
    }

    #[test]
    fn parameter_attributes_preserve_integer_results() {
        if tools::locate(None, "clang").is_err() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        for (name, source) in [
            ("noundef", template.replacen("i64 %a", "i64 noundef %a", 1)),
            ("signext", template.replacen("i64 %a", "i64 signext %a", 1)),
            ("zeroext", template.replacen("i64 %a", "i64 zeroext %a", 1)),
            ("compact", template.replacen("i64 %a", "i64 noundef%a", 1)),
            ("local-name", template.replace("%a", "%inreg")),
            (
                "quoted-name",
                template.replace("%a", "%\"value inreg name\""),
            ),
        ] {
            let case_root = directory.path().join(name);
            fs::create_dir(&case_root).unwrap();
            fs::write(case_root.join("source.ll"), &source).unwrap();
            fs::write(case_root.join("target.ll"), &source).unwrap();
            let request_path = case_root.join("request.json");
            fs::write(&request_path, serde_json::to_vec(&request()).unwrap()).unwrap();
            let out = case_root.join("out");
            assert!(
                !run(Options {
                    common: CommonOptions {
                        out: out.clone(),
                        toolchain: crate::PINNED_RUST.to_owned(),
                        timeout_ms: 30_000,
                        max_storage_mib: 64,
                        min_free_mib: 0,
                        check_lifecycle: false,
                    },
                    request: Some(request_path),
                    replay: None,
            alive_tv: None,
                })
                .unwrap()
            );
            let report: Value =
                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
            let observed = report["replay"]["samples"]
                .as_array()
                .unwrap()
                .iter()
                .map(|sample| {
                    (
                        [
                            sample["input"][0].as_u64().unwrap(),
                            sample["input"][1].as_u64().unwrap(),
                        ],
                        sample["source"].as_str().unwrap().parse::<u64>().unwrap(),
                        sample["target"].as_str().unwrap().parse::<u64>().unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            let expected = boundary_pairs()
                .into_iter()
                .map(|input| {
                    let result = input[0].wrapping_add(input[1]).wrapping_mul(4);
                    (input, result, result)
                })
                .collect::<Vec<_>>();
            assert_eq!(observed, expected, "{name}");
        }
    }

    #[test]
    fn unmatched_definition_entries_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let request = request();
        for (name, spelling) in [
            ("quoted-other", r#""scale_sub""#),
            ("escaped-other", r#""scale\5Fsub""#),
            ("malformed-escape", r#""scale_\+1dd""#),
            ("non-utf8-escape", r#""scale_\FFdd""#),
        ] {
            let definition = template.replace("@scale_add(", &format!("@{spelling}("));
            for side in ["source", "target"] {
                let case_root = directory.path().join(format!("{name}-{side}"));
                fs::create_dir(&case_root).unwrap();
                for role in ["source", "target"] {
                    fs::write(
                        case_root.join(format!("{role}.ll")),
                        if role == side { &definition } else { &template },
                    )
                    .unwrap();
                }
                let request_path = case_root.join("request.json");
                fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                let out = case_root.join("out");
                assert!(
                    !run(Options {
                        common: CommonOptions {
                            out: out.clone(),
                            toolchain: crate::PINNED_RUST.to_owned(),
                            timeout_ms: 30_000,
                            max_storage_mib: 64,
                            min_free_mib: 0,
                            check_lifecycle: false,
                        },
                        request: Some(request_path),
                        replay: None,
            alive_tv: None,
                    })
                    .unwrap()
                );
                let report: Value =
                    serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
                assert_eq!(report["outcome"], "unsupported", "{name}-{side}: {report}");
                assert!(report.get("replay").is_none());
            }
        }
    }

    #[test]
    fn mismatched_scalar_signatures_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (name, arguments, result, target_only) in [
            ("no-arguments", "", "i64", false),
            ("three-arguments", "i64 %a, i64 %b, i64 %c", "i64", false),
            ("trailing-comma", "i64 %a, i64 %b,", "i64", false),
            ("i32-arguments", "i32 %a, i32 %b", "i32", false),
            ("i32-result", "i64 %a, i64 %b", "i32", false),
            ("one-argument", "i64 %a", "i64", false),
            ("variadic", "i64 %a, i64 %b, ...", "i64", false),
            ("target-only", "i32 %a, i32 %b", "i32", true),
        ] {
            let case_root = directory.path().join(name);
            fs::create_dir(&case_root).unwrap();
            let mismatch = format!(
                "{preamble}define {result} @scale_add({arguments}) {{\n  ret {result} 0\n}}\n"
            );
            fs::write(
                case_root.join("source.ll"),
                if target_only { &template } else { &mismatch },
            )
            .unwrap();
            fs::write(case_root.join("target.ll"), &mismatch).unwrap();
            let request_path = case_root.join("request.json");
            fs::write(&request_path, serde_json::to_vec(&request()).unwrap()).unwrap();
            let out = case_root.join("out");
            assert!(
                !run(Options {
                    common: CommonOptions {
                        out: out.clone(),
                        toolchain: crate::PINNED_RUST.to_owned(),
                        timeout_ms: 30_000,
                        max_storage_mib: 64,
                        min_free_mib: 0,
                        check_lifecycle: false,
                    },
                    request: Some(request_path),
                    replay: None,
            alive_tv: None,
                })
                .unwrap()
            );
            let report: Value =
                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
            assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
            assert!(report.get("replay").is_none());
        }
    }

    #[test]
    fn variadic_memory_operations_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let values = ["i64 4"; 16].join(", ");
        for (name, canonical, arguments, parameters) in [
            ("va_arg", None, "", ""),
            ("va_start", Some("llvm.va_start.p0"), "ptr", "ptr @cursor"),
            (
                "va_copy",
                Some("llvm.va_copy.p0.p0"),
                "ptr, ptr",
                "ptr @copy, ptr @cursor",
            ),
            ("va_end", Some("llvm.va_end.p0"), "ptr", "ptr @cursor"),
        ] {
            let spellings = if let Some(canonical) = canonical {
                vec![
                    ("plain", canonical.to_owned()),
                    ("quoted", format!("\"{canonical}\"")),
                    (
                        "escaped",
                        format!("\"{}\"", canonical.replacen('.', r"\2e", 1)),
                    ),
                ]
            } else {
                vec![("instruction", String::new())]
            };
            for (spelling_name, spelling) in spellings {
                let (declaration, body) = if canonical.is_some() {
                    (
                        format!("declare void @{spelling}({arguments})\n"),
                        format!("call void @{spelling}({parameters})\n  ret i64 0"),
                    )
                } else {
                    (
                        String::new(),
                        "%value = va_arg ptr @cursor, i64\n  ret i64 %value".to_owned(),
                    )
                };
                let memory = format!(
                    "{preamble}@data = private constant [16 x i64] [{values}], align 8\n@cursor = internal global ptr @data, align 8\n@copy = internal global ptr null, align 8\n{declaration}define i64 @scale_add(i64 %a, i64 %b) {{\n  {body}\n}}\n"
                );
                let mut request = request();
                request.permitted_externals = vec!["cursor".to_owned(), "copy".to_owned()];
                if let Some(canonical) = canonical {
                    request.permitted_externals.push(canonical.to_owned());
                }
                for side in ["source", "target"] {
                    let case_root = directory
                        .path()
                        .join(format!("{name}-{spelling_name}-{side}"));
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &memory } else { &template },
                        )
                        .unwrap();
                    }
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    assert_eq!(
                        report["outcome"], "unsupported",
                        "{name}-{spelling_name}-{side}: {report}"
                    );
                    assert!(report.get("replay").is_none());
                }
            }
        }
    }

    #[test]
    fn atomic_memory_operations_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let (preamble, function) = template.split_once("define ").unwrap();
        for (name, instruction) in [
            (
                "atomicrmw",
                "%previous = atomicrmw add ptr @cell, i64 %a seq_cst, align 8",
            ),
            (
                "cmpxchg",
                "%exchanged = cmpxchg ptr @cell, i64 1, i64 %a seq_cst seq_cst, align 8",
            ),
            ("fence", "fence seq_cst"),
        ] {
            let memory = format!(
                "{preamble}@cell = internal global i64 1, align 8\n\ndefine {}",
                function.replacen("  %sum =", &format!("  {instruction}\n  %sum ="), 1)
            );
            let mut request = request();
            request.permitted_externals = vec!["cell".to_owned()];
            for side in ["source", "target"] {
                let case_root = directory.path().join(format!("{name}-{side}"));
                fs::create_dir(&case_root).unwrap();
                for role in ["source", "target"] {
                    fs::write(
                        case_root.join(format!("{role}.ll")),
                        if role == side { &memory } else { &template },
                    )
                    .unwrap();
                }
                let request_path = case_root.join("request.json");
                fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                let out = case_root.join("out");
                assert!(
                    !run(Options {
                        common: CommonOptions {
                            out: out.clone(),
                            toolchain: crate::PINNED_RUST.to_owned(),
                            timeout_ms: 30_000,
                            max_storage_mib: 64,
                            min_free_mib: 0,
                            check_lifecycle: false,
                        },
                        request: Some(request_path),
                        replay: None,
            alive_tv: None,
                    })
                    .unwrap()
                );
                let report: Value =
                    serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
                assert_eq!(report["outcome"], "unsupported", "{name}-{side}: {report}");
                assert!(report.get("replay").is_none());
            }
        }
    }

    #[test]
    fn vector_memory_intrinsics_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (canonical, result, arguments, parameters) in [
            (
                "llvm.masked.load.v2i64.p0",
                "<2 x i64>",
                "ptr, i32, <2 x i1>, <2 x i64>",
                "ptr @data, i32 8, <2 x i1> <i1 true, i1 true>, <2 x i64> zeroinitializer",
            ),
            (
                "llvm.masked.store.v2i64.p0",
                "void",
                "<2 x i64>, ptr, i32, <2 x i1>",
                "<2 x i64> <i64 4, i64 8>, ptr @data, i32 8, <2 x i1> <i1 true, i1 true>",
            ),
            (
                "llvm.masked.gather.v2i64.v2p0",
                "<2 x i64>",
                "<2 x ptr>, i32, <2 x i1>, <2 x i64>",
                "<2 x ptr> <ptr @first, ptr @second>, i32 8, <2 x i1> <i1 true, i1 true>, <2 x i64> zeroinitializer",
            ),
            (
                "llvm.masked.scatter.v2i64.v2p0",
                "void",
                "<2 x i64>, <2 x ptr>, i32, <2 x i1>",
                "<2 x i64> <i64 4, i64 8>, <2 x ptr> <ptr @first, ptr @second>, i32 8, <2 x i1> <i1 true, i1 true>",
            ),
            (
                "llvm.masked.expandload.v2i64",
                "<2 x i64>",
                "ptr, <2 x i1>, <2 x i64>",
                "ptr @data, <2 x i1> <i1 true, i1 true>, <2 x i64> zeroinitializer",
            ),
            (
                "llvm.masked.compressstore.v2i64",
                "void",
                "<2 x i64>, ptr, <2 x i1>",
                "<2 x i64> <i64 4, i64 8>, ptr @data, <2 x i1> <i1 true, i1 true>",
            ),
            (
                "llvm.vp.load.v2i64.p0",
                "<2 x i64>",
                "ptr, <2 x i1>, i32",
                "ptr @data, <2 x i1> <i1 true, i1 true>, i32 2",
            ),
            (
                "llvm.vp.store.v2i64.p0",
                "void",
                "<2 x i64>, ptr, <2 x i1>, i32",
                "<2 x i64> <i64 4, i64 8>, ptr @data, <2 x i1> <i1 true, i1 true>, i32 2",
            ),
            (
                "llvm.vp.gather.v2i64.v2p0",
                "<2 x i64>",
                "<2 x ptr>, <2 x i1>, i32",
                "<2 x ptr> <ptr @first, ptr @second>, <2 x i1> <i1 true, i1 true>, i32 2",
            ),
            (
                "llvm.vp.scatter.v2i64.v2p0",
                "void",
                "<2 x i64>, <2 x ptr>, <2 x i1>, i32",
                "<2 x i64> <i64 4, i64 8>, <2 x ptr> <ptr @first, ptr @second>, <2 x i1> <i1 true, i1 true>, i32 2",
            ),
            (
                "llvm.experimental.vp.strided.load.v2i64.p0.i64",
                "<2 x i64>",
                "ptr, i64, <2 x i1>, i32",
                "ptr @data, i64 8, <2 x i1> <i1 true, i1 true>, i32 2",
            ),
            (
                "llvm.experimental.vp.strided.store.v2i64.p0.i64",
                "void",
                "<2 x i64>, ptr, i64, <2 x i1>, i32",
                "<2 x i64> <i64 4, i64 8>, ptr @data, i64 8, <2 x i1> <i1 true, i1 true>, i32 2",
            ),
        ] {
            for (spelling_name, spelling) in [
                ("plain", canonical.to_owned()),
                ("quoted", format!("\"{canonical}\"")),
                (
                    "escaped",
                    format!("\"{}\"", canonical.replacen('.', r"\2e", 1)),
                ),
            ] {
                let memory = format!(
                    "{preamble}@data = internal global <2 x i64> <i64 4, i64 8>\n@first = internal global i64 4\n@second = internal global i64 8\ndeclare {result} @{spelling}({arguments})\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  call {result} @{spelling}({parameters})\n  ret i64 0\n}}\n"
                );
                let mut request = request();
                request.permitted_externals = vec![
                    canonical.to_owned(),
                    "data".to_owned(),
                    "first".to_owned(),
                    "second".to_owned(),
                ];
                for side in ["source", "target"] {
                    let case_root = directory
                        .path()
                        .join(format!("{canonical}-{spelling_name}-{side}"));
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &memory } else { &template },
                        )
                        .unwrap();
                    }
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    assert_eq!(
                        report["outcome"], "unsupported",
                        "{canonical}-{spelling_name}-{side}: {report}"
                    );
                    assert!(report.get("replay").is_none());
                }
            }
        }
    }

    #[test]
    fn stack_state_intrinsics_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let (preamble, function) = template.split_once("define ").unwrap();
        for (operation, result, arguments, parameters, assignment) in [
            ("stacksave", "ptr", "", "", "%saved = "),
            ("stackrestore", "void", "ptr", "ptr null", ""),
        ] {
            let canonical = format!("llvm.{operation}.p0");
            for (spelling, callee) in [
                ("plain", canonical.clone()),
                ("quoted", format!("\"{canonical}\"")),
                (
                    "escaped",
                    format!("\"{}\"", canonical.replace("stack", r"\73tack")),
                ),
            ] {
                let function = function.replacen(
                    "{\n",
                    &format!("{{\n  {assignment}call {result} @{callee}({parameters})\n"),
                    1,
                );
                let stack =
                    format!("{preamble}declare {result} @{callee}({arguments})\ndefine {function}");
                for policy in ["exclude", "preserve-symbolic"] {
                    for side in ["source", "target"] {
                        let name = format!("{operation}-{spelling}-{policy}-{side}");
                        let case_root = directory.path().join(&name);
                        fs::create_dir(&case_root).unwrap();
                        for role in ["source", "target"] {
                            fs::write(
                                case_root.join(format!("{role}.ll")),
                                if role == side { &stack } else { &template },
                            )
                            .unwrap();
                        }
                        let mut request = request();
                        request.poison_policy = policy.to_owned();
                        request.permitted_externals = vec![canonical.clone()];
                        let request_path = case_root.join("request.json");
                        fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                        let out = case_root.join("out");
                        assert!(
                            !run(Options {
                                common: CommonOptions {
                                    out: out.clone(),
                                    toolchain: crate::PINNED_RUST.to_owned(),
                                    timeout_ms: 30_000,
                                    max_storage_mib: 64,
                                    min_free_mib: 0,
                                    check_lifecycle: false,
                                },
                                request: Some(request_path),
                                replay: None,
            alive_tv: None,
                            })
                            .unwrap()
                        );
                        let report: Value =
                            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                                .unwrap();
                        assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
                        assert!(report.get("replay").is_none(), "{name}: {report}");
                    }
                }
            }
        }
    }

    #[test]
    fn memory_intrinsics_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let (preamble, function) = template.split_once("define ").unwrap();
        for (name, spelling, canonical, arguments, parameters) in [
            (
                "memset",
                "llvm.memset.p0.i64",
                "llvm.memset.p0.i64",
                "ptr, i8, i64, i1 immarg",
                "ptr @destination, i8 0, i64 8, i1 true",
            ),
            (
                "memcpy",
                "llvm.memcpy.p0.p0.i64",
                "llvm.memcpy.p0.p0.i64",
                "ptr, ptr, i64, i1 immarg",
                "ptr @destination, ptr @origin, i64 8, i1 true",
            ),
            (
                "memmove",
                "llvm.memmove.p0.p0.i64",
                "llvm.memmove.p0.p0.i64",
                "ptr, ptr, i64, i1 immarg",
                "ptr @destination, ptr @origin, i64 8, i1 true",
            ),
            (
                "memcpy-inline",
                "llvm.memcpy.inline.p0.p0.i64",
                "llvm.memcpy.inline.p0.p0.i64",
                "ptr, ptr, i64 immarg, i1 immarg",
                "ptr @destination, ptr @origin, i64 8, i1 true",
            ),
            (
                "quoted-memset",
                r#""llvm.memset.p0.i64""#,
                "llvm.memset.p0.i64",
                "ptr, i8, i64, i1 immarg",
                "ptr @destination, i8 0, i64 8, i1 true",
            ),
            (
                "escaped-memset",
                r#""llvm.mem\73et.p0.i64""#,
                "llvm.memset.p0.i64",
                "ptr, i8, i64, i1 immarg",
                "ptr @destination, i8 0, i64 8, i1 true",
            ),
        ] {
            let function = function.replacen(
                "  %sum =",
                &format!("  call void @{spelling}({parameters})\n  %sum ="),
                1,
            );
            let memory = format!(
                "{preamble}@destination = internal global i64 1, align 8\n@origin = private constant i64 7, align 8\ndeclare void @{spelling}({arguments})\n\ndefine {function}"
            );
            let mut request = request();
            request.permitted_externals = vec![
                "destination".to_owned(),
                "origin".to_owned(),
                canonical.to_owned(),
            ];
            for (header, memory) in [
                ("plain", memory.clone()),
                (
                    "prefix",
                    memory.replacen(") {", ") prefix {i64} {i64 0} {", 1),
                ),
            ] {
                for side in ["source", "target"] {
                    let case_root = directory.path().join(format!("{name}-{header}-{side}"));
                    fs::create_dir(&case_root).unwrap();
                    for role in ["source", "target"] {
                        fs::write(
                            case_root.join(format!("{role}.ll")),
                            if role == side { &memory } else { &template },
                        )
                        .unwrap();
                    }
                    let request_path = case_root.join("request.json");
                    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                    let out = case_root.join("out");
                    assert!(
                        !run(Options {
                            common: CommonOptions {
                                out: out.clone(),
                                toolchain: crate::PINNED_RUST.to_owned(),
                                timeout_ms: 30_000,
                                max_storage_mib: 64,
                                min_free_mib: 0,
                                check_lifecycle: false,
                            },
                            request: Some(request_path),
                            replay: None,
            alive_tv: None,
                        })
                        .unwrap()
                    );
                    let report: Value =
                        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap())
                            .unwrap();
                    assert_eq!(
                        report["outcome"], "unsupported",
                        "{name}-{header}-{side}: {report}"
                    );
                    assert!(report.get("replay").is_none());
                }
            }
        }
    }

    #[test]
    fn token_boundaries_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (name, body) in [
            (
                "inline-memory",
                "%p = alloca i64 store i64 %a, ptr %p %v = load i64, ptr %p ret i64 %v }",
            ),
            ("first-line-allocation", "%p = alloca i64\n  ret i64 %a\n}"),
            (
                "first-line-branch",
                "br label %done\ndone:\n  ret i64 %a\n}",
            ),
            (
                "first-line-external",
                "%ignored = call i32 @abs(i32 0)\n  ret i64 %a\n}",
            ),
            (
                "tab-memory",
                "%p=alloca\ti64\n  store\ti64 %a, ptr %p\n  %v=load\ti64, ptr %p\n  ret i64 %v\n}",
            ),
            (
                "newline-memory",
                "%p=alloca\ni64\n  store\ni64 %a, ptr %p\n  %v=load\ni64, ptr %p\n  ret i64 %v\n}",
            ),
            (
                "aggregate-memory",
                "%p=alloca{i64}\n  store{i64}{i64 7},ptr %p\n  %x=load{i64},ptr %p\n  %v=extractvalue{i64} %x,0\n  ret i64 %v\n}",
            ),
            ("tab-branch", "br\tlabel %done\ndone:\n  ret i64 %a\n}"),
            ("label-memory", "entry:alloca i64\n  ret i64 0\n}"),
            (
                "named-type-memory",
                "%p=alloca%T\n  store%T{i64 7},ptr %p\n  %x=load%T,ptr %p\n  %v=extractvalue%T %x,0\n  ret i64 %v\n}",
            ),
            (
                "quoted-result-memory",
                "\n  %\"value; label\" = alloca i64\n  ret i64 %a\n}",
            ),
            (
                "comment-before-memory",
                "\n; @not_an_external\r  %p = alloca i64\n  ret i64 %a\n}",
            ),
            (
                "quoted-external",
                "\n  %ignored = call i32 @\"abs\"(i32 0)\n  ret i64 %a\n}",
            ),
            (
                "escaped-external",
                "\n  %ignored = call i32 @\"a\\62s\"(i32 0)\n  ret i64 %a\n}",
            ),
            (
                "malformed-external-escape",
                "\n  %ignored = call i32 @\"a\\Q0s\"(i32 0)\n  ret i64 %a\n}",
            ),
            (
                "non-utf8-external-name",
                "\n  %ignored = call i32 @\"a\\FFs\"(i32 0)\n  ret i64 %a\n}",
            ),
            (
                "comment-before-external",
                "\n; @not_an_external\r  %ignored = call i32 @\"abs\"(i32 0)\n  ret i64 %a\n}",
            ),
        ] {
            for (side, target_only) in [("source", false), ("target", true)] {
                let case_root = directory.path().join(format!("{name}-{side}"));
                fs::create_dir(&case_root).unwrap();
                let unsupported = format!(
                    "{preamble}%T=type{{i64}}\ndeclare i32 @abs(i32)\n\ndefine i64 @scale_add(i64 %a, i64 %b) {{ {body}\n"
                );
                fs::write(
                    case_root.join("source.ll"),
                    if target_only { &template } else { &unsupported },
                )
                .unwrap();
                fs::write(
                    case_root.join("target.ll"),
                    if target_only { &unsupported } else { &template },
                )
                .unwrap();
                let request_path = case_root.join("request.json");
                fs::write(&request_path, serde_json::to_vec(&request()).unwrap()).unwrap();
                let out = case_root.join("out");
                assert!(
                    !run(Options {
                        common: CommonOptions {
                            out: out.clone(),
                            toolchain: crate::PINNED_RUST.to_owned(),
                            timeout_ms: 30_000,
                            max_storage_mib: 64,
                            min_free_mib: 0,
                            check_lifecycle: false,
                        },
                        request: Some(request_path),
                        replay: None,
            alive_tv: None,
                    })
                    .unwrap()
                );
                let report: Value =
                    serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
                assert_eq!(report["outcome"], "unsupported", "{name}-{side}: {report}");
                assert!(report.get("replay").is_none());
            }
        }
    }

    #[test]
    fn extra_definitions_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let helper = |separator: &str| {
            format!(
                "{template}\ndefine{separator}i64 @helper(i64 %a, i64 %b) {{\n  %sum = add i64 %a, %b\n  %scaled = shl i64 %sum, 2\n  ret i64 %scaled\n}}\n"
            )
        };
        let memory = format!(
            "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  %value = call i64 @helper(i64 %a, i64 %b)\n  ret i64 %value\n}}\ndefine\ti64 @helper(i64 %a, i64 %b) {{\n  %p = alloca i64\n  store i64 %a, ptr %p\n  %value = load i64, ptr %p\n  %sum = add i64 %value, %b\n  %scaled = shl i64 %sum, 2\n  ret i64 %scaled\n}}\n"
        );
        for (name, module, allowed) in [
            ("tabbed-helper", helper("\t"), Vec::new()),
            ("newline-helper", helper("\n"), Vec::new()),
            ("memory-helper", memory, vec!["helper".to_owned()]),
        ] {
            let mut request = request();
            request.permitted_externals = allowed;
            for (side, target_only) in [("source", false), ("target", true)] {
                let case_root = directory.path().join(format!("{name}-{side}"));
                fs::create_dir(&case_root).unwrap();
                fs::write(
                    case_root.join("source.ll"),
                    if target_only { &template } else { &module },
                )
                .unwrap();
                fs::write(
                    case_root.join("target.ll"),
                    if target_only { &module } else { &template },
                )
                .unwrap();
                let request_path = case_root.join("request.json");
                fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                let out = case_root.join("out");
                assert!(
                    !run(Options {
                        common: CommonOptions {
                            out: out.clone(),
                            toolchain: crate::PINNED_RUST.to_owned(),
                            timeout_ms: 30_000,
                            max_storage_mib: 64,
                            min_free_mib: 0,
                            check_lifecycle: false,
                        },
                        request: Some(request_path),
                        replay: None,
            alive_tv: None,
                    })
                    .unwrap()
                );
                let report: Value =
                    serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
                assert_eq!(report["outcome"], "unsupported", "{name}-{side}: {report}");
                assert!(report.get("replay").is_none());
                assert!(report["reasons"].as_array().unwrap().iter().any(|reason| {
                    let reason = reason.as_str().unwrap();
                    reason.contains(side) && reason.contains("2 function definitions")
                }));
            }
        }
    }

    #[test]
    fn misleading_target_declarations_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let request = request();
        let triple_line = format!("target triple = \"{}\"", request.source_module.triple);
        let layout_line = format!(
            "target datalayout = \"{}\"",
            request.source_module.data_layout
        );
        let other_triple = "target triple = \"x86_64-unknown-linux-gnu\"";
        let other_layout = layout_line.replace("i64:64", "i64:32");
        for (name, module, field) in [
            (
                "comment-triple",
                format!(
                    "; {triple_line}\n{}",
                    template.replace(&triple_line, other_triple)
                ),
                "triple",
            ),
            (
                "comment-layout",
                format!(
                    "; {layout_line}\n{}",
                    template.replace(&layout_line, &other_layout)
                ),
                "layout",
            ),
            (
                "duplicate-triple",
                template.replace(&triple_line, &format!("{triple_line}\n{other_triple}")),
                "triple",
            ),
            (
                "duplicate-layout",
                template.replace(&layout_line, &format!("{layout_line}\n{other_layout}")),
                "layout",
            ),
            (
                "escaped-wrong-triple",
                template.replace("aarch64", r"\78\38\36_64"),
                "triple",
            ),
            (
                "escaped-wrong-layout",
                template.replace("i64:64", r"i64:\33\32"),
                "layout",
            ),
            (
                "malformed-triple-escape",
                template.replace("aarch64", r"aarch\+1"),
                "triple",
            ),
            (
                "non-utf8-layout-escape",
                template.replace("e-m:e", r"\FF-m:e"),
                "layout",
            ),
        ] {
            for (side, target_only) in [("source", false), ("target", true)] {
                let case_root = directory.path().join(format!("{name}-{side}"));
                fs::create_dir(&case_root).unwrap();
                fs::write(
                    case_root.join("source.ll"),
                    if target_only { &template } else { &module },
                )
                .unwrap();
                fs::write(
                    case_root.join("target.ll"),
                    if target_only { &module } else { &template },
                )
                .unwrap();
                let request_path = case_root.join("request.json");
                fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
                let out = case_root.join("out");
                assert!(
                    !run(Options {
                        common: CommonOptions {
                            out: out.clone(),
                            toolchain: crate::PINNED_RUST.to_owned(),
                            timeout_ms: 30_000,
                            max_storage_mib: 64,
                            min_free_mib: 0,
                            check_lifecycle: false,
                        },
                        request: Some(request_path),
                        replay: None,
            alive_tv: None,
                    })
                    .unwrap()
                );
                let report: Value =
                    serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
                assert_eq!(report["outcome"], "unsupported", "{name}-{side}: {report}");
                assert!(report.get("replay").is_none());
                assert!(report["reasons"].as_array().unwrap().iter().any(|reason| {
                    let reason = reason.as_str().unwrap();
                    reason.contains(side) && reason.contains(field)
                }));
            }
        }
    }

    #[test]
    fn external_names_preserve_integer_results() {
        if tools::locate(None, "clang").is_err() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let integer_body = "define i64 @scale_add(i64 %a, i64 %b) {\n  %swapped = call i64 @llvm.bswap.i64(i64 %a)\n  %restored = call i64 @llvm.bswap.i64(i64 %swapped)\n  %sum = add i64 %restored, %b\n  %scaled = shl i64 %sum, 2\n  ret i64 %scaled\n}\n";
        let named = format!(
            "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\nphi:\n  %load = add i64 %a, %b\n  %br = shl i64 %load, 2\n  %store = or i64 %br, 0\n; @not_an_external\n  %\"value @not_an_external\" = or i64 %store, 0\n  ret i64 %\"value @not_an_external\"\n}}\n"
        );
        let comments = format!(
            "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n; load store alloca getelementptr memset memcpy memmove\n; br switch phi indirectbr invoke callbr\n  %sum = add i64 %a, %b\n  %scaled = shl i64 %sum, 2\n  ret i64 %scaled\n}}\n"
        );
        let quoted = format!(
            "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n\"block load store\":\n  %\"value; load store alloca br phi\" = add i64 %a, %b\n  %scaled = shl i64 %\"value; load store alloca br phi\", 2\n  ret i64 %scaled\n}}\n"
        );
        let commented_targets = template
            .lines()
            .map(|line| {
                if line.starts_with("target ") {
                    format!("{line} ; retained target\n")
                } else {
                    format!("{line}\n")
                }
            })
            .collect::<String>();
        let tabbed_targets = template
            .replace("target triple =", "target\ttriple\t=")
            .replace("target datalayout =", "target\tdatalayout\t=");
        let quoted_filename =
            format!("source_filename = \"target triple target datalayout\"\n{template}");
        let same_line_targets = template.replacen("\ntarget triple", " target triple", 1);
        let external = |spelling: &str| {
            format!(
                "{preamble}declare i32 @{spelling}(i32)\n\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %ignored = call i32 @{spelling}(i32 0)\n  %sum = add i64 %a, %b\n  %scaled = shl i64 %sum, 2\n  ret i64 %scaled\n}}\n"
            )
        };
        for (name, source, allowed) in [
            (
                "retained-entry-reference",
                template.replace(
                    "ret i64 %scaled",
                    "%nonnull = icmp ne ptr @scale_add, null\n  %value = select i1 %nonnull, i64 %scaled, i64 99\n  ret i64 %value",
                ),
                vec!["scale_add".to_owned()],
            ),
            (
                "unused-host-declarations",
                format!(
                    "{preamble}declare i32 @getpid()\ndefine {}\ndeclare i32 @\"getppid\"()\n",
                    template.split_once("define ").unwrap().1
                ),
                Vec::new(),
            ),
            (
                "variadic-names-and-comments",
                template.replace("%sum", "%va_arg").replacen(
                    "{\n",
                    "{\nva_copy:\n; va_arg @llvm.va_start.p0 @llvm.va_copy.p0.p0 @llvm.va_end.p0\n",
                    1,
                ),
                Vec::new(),
            ),
            (
                "unused-variadic-declarations",
                format!(
                    "{template}\ndeclare void @llvm.va_start.p0(ptr)\ndeclare void @llvm.va_copy.p0.p0(ptr, ptr)\ndeclare void @llvm.va_end.p0(ptr)\n"
                ),
                Vec::new(),
            ),
            (
                "vp-integer-add",
                format!(
                    "{preamble}declare <2 x i64> @llvm.vp.add.v2i64(<2 x i64>, <2 x i64>, <2 x i1>, i32)\ndefine i64 @scale_add(i64 %a, i64 %b) {{\n  %sum = add i64 %a, %b\n  %vector = insertelement <2 x i64> zeroinitializer, i64 %sum, i32 0\n  %doubled = call <2 x i64> @llvm.vp.add.v2i64(<2 x i64> %vector, <2 x i64> %vector, <2 x i1> <i1 true, i1 true>, i32 2)\n  %word = extractelement <2 x i64> %doubled, i32 0\n  %scaled = shl i64 %word, 1\n  ret i64 %scaled\n}}\n"
                ),
                vec!["llvm.vp.add.v2i64".to_owned()],
            ),
            (
                "unused-vector-memory-declaration",
                format!(
                    "{template}\ndeclare <2 x i64> @llvm.masked.load.v2i64.p0(ptr, i32, <2 x i1>, <2 x i64>)\n"
                ),
                Vec::new(),
            ),
            (
                "tab-definition",
                template.replacen("define ", "define\t", 1),
                Vec::new(),
            ),
            (
                "newline-definition",
                template.replacen("define ", "define\n  ", 1),
                Vec::new(),
            ),
            (
                "multiline-parameters",
                template.replace("(i64 %a, i64 %b)", "(\n  i64 %a,\n  i64 %b\n)"),
                Vec::new(),
            ),
            (
                "prefix-comment",
                template.replacen(
                    "define i64",
                    "define dso_local ; ignored ( @not_entry )\n  ccc\n  i64",
                    1,
                ),
                Vec::new(),
            ),
            (
                "parameter-comment",
                template.replace(
                    "i64 %a, i64 %b",
                    "i64 %a, ; ignored , ) @not_entry\n  i64 %b",
                ),
                Vec::new(),
            ),
            (
                "numeric-cc-comment",
                template.replacen(
                    "define i64",
                    "define cc ; ignored ( @not_entry )\n  0 i64",
                    1,
                ),
                Vec::new(),
            ),
            (
                "comma-first-parameter",
                template.replace("%a", "%\"left, operand\""),
                Vec::new(),
            ),
            (
                "comma-second-parameter",
                template.replace("%b", "%\"right, operand\""),
                Vec::new(),
            ),
            (
                "comma-parentheses-parameters",
                template
                    .replace("%a", "%\"left, (operand)\"")
                    .replace("%b", "%\"right, (operand)\""),
                Vec::new(),
            ),
            (
                "inline-unnamed-call",
                format!(
                    "{preamble}declare i64 @llvm.bswap.i64(i64)\n\ndefine i64 @scale_add(i64, i64) {{ %swapped = call i64 @llvm.bswap.i64(i64 %0) %restored = call i64 @llvm.bswap.i64(i64 %swapped) %sum = add i64 %restored, %1 %scaled = shl i64 %sum, 2 ret i64 %scaled }}\n"
                ),
                vec!["llvm.bswap.i64".to_owned()],
            ),
            (
                "quoted-definition-entry",
                template.replace("@scale_add(", r#"@"scale_add"("#),
                Vec::new(),
            ),
            (
                "escaped-definition-entry",
                template.replace("@scale_add(", r#"@"scale_\61dd"("#),
                Vec::new(),
            ),
            (
                "escaped-uppercase-definition-entry",
                template.replace("@scale_add(", r#"@"scale\5Fadd"("#),
                Vec::new(),
            ),
            (
                "escaped-target-triple",
                template.replace("aarch64", r"aarch\36\34"),
                Vec::new(),
            ),
            (
                "escaped-target-layout",
                template.replace("e-m:e", r"\65-m:e"),
                Vec::new(),
            ),
            (
                "escaped-target-declarations",
                template
                    .replace("aarch64", r"aarch\36\34")
                    .replace("e-m:e", r"\65-m:e"),
                Vec::new(),
            ),
            ("local-names", named, Vec::new()),
            ("comment-words", comments, Vec::new()),
            ("quoted-words", quoted, Vec::new()),
            (
                "assume-names-and-unused-declaration",
                format!(
                    "{preamble}declare void @llvm.assume(i1)\n\ndefine {}",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%\"value llvm.assume\"")
                        .replacen("{\n", "{\nllvm.assume:\n; @llvm.assume\n", 1)
                ),
                Vec::new(),
            ),
            (
                "contraction-names-and-unused-declaration",
                format!(
                    "{preamble}declare double @\"llvm.fmul\\61dd.f64\"(double, double, double)\n\ndefine {}",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%\"value contract llvm.fmuladd\"")
                        .replace("%a", "%llvm.fmuladd")
                        .replacen(
                            "{\n",
                            "{\ncontract:\n; contract @llvm.fmuladd.f64\n",
                            1,
                        )
                ),
                Vec::new(),
            ),
            (
                "zero-sign-names-and-unused-declaration",
                format!(
                    "{preamble}declare double @nsz(double, double)\n\ndefine {}",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace(
                            "%sum = add i64 %a, %b",
                            "%sum = add i64 %a, %b, !annotation !{!\"nsz\"}",
                        )
                        .replace("%sum", "%\"value nsz\"")
                        .replacen("{\n", "{\nnsz:\n; nsz @nsz\n/* nsz */\n", 1)
                ),
                Vec::new(),
            ),
            (
                "rewrite-flag-names-and-unused-declarations",
                format!(
                    "{preamble}declare double @arcp(double, double)\n\
                     declare double @reassoc(double, double)\n\
                     declare double @afn(double, double)\n\ndefine {}",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%a", "%arcp")
                        .replace("%sum", "%\"value arcp reassoc afn\"")
                        .replacen(
                            "{\n",
                            "{\nafn:\n; arcp reassoc afn\n/* arcp reassoc afn */\n",
                            1,
                        )
                ),
                Vec::new(),
            ),
            (
                "direct-function-attribute",
                template.replace(") {", ") nounwind {"),
                Vec::new(),
            ),
            (
                "grouped-function-attribute",
                format!(
                    "{}\nattributes #7 = {{ nounwind }}\nattributes #8 = {{ noreturn }}\n",
                    template.replace(") {", ") #7 {")
                ),
                Vec::new(),
            ),
            (
                "multiple-function-attribute-groups",
                format!(
                    "{}\nattributes #7 = {{ nounwind }}\n\
                     attributes #8 = {{ nounwind }}\nattributes #9 = {{ noreturn }}\n",
                    template.replace(") {", ") #7 #8 {")
                ),
                Vec::new(),
            ),
            (
                "aligned-function-attribute",
                template.replace(") {", ") align 16 nounwind {"),
                Vec::new(),
            ),
            (
                "grouped-prefix-function-attribute",
                format!(
                    "{}\nattributes #7 = {{ nounwind }}\nattributes #8 = {{ noreturn }}\n",
                    template.replace(") {", ") #7 prefix {i64} {i64 0} {")
                ),
                Vec::new(),
            ),
            (
                "body-block-comment",
                template.replacen(
                    "{\n",
                    "{\n/* contract @llvm.fmuladd.f64 nuw load define } \" */\n",
                    1,
                ),
                Vec::new(),
            ),
            (
                "module-block-comment",
                format!(
                    "/* define void @other() {{\n  ret void\n}}\ntarget triple = \"other\"\ncontract @llvm.fmuladd.f64 */\n{template}"
                ),
                Vec::new(),
            ),
            (
                "header-block-comments",
                template
                    .replace("define i64", "define /* contract */ i64")
                    .replace("i64 %a", "i64 /* @llvm.fmuladd.f64 */ %a"),
                Vec::new(),
            ),
            (
                "integer-rounding-names-and-unused-declarations",
                format!(
                    "{preamble}declare i64 @\"llvm.l\\72ound.i64.f64\"(double)\n\
                     declare i64 @llvm.llround.i64.f64(double)\n\ndefine {}\n\
                     declare i64 @llvm.lrint.i64.f64(double)\n\
                     declare i64 @llvm.llrint.i64.f64(double)\n",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%\"value llvm.lround\"")
                        .replace("%a", "%llvm.llround")
                        .replacen(
                            "{\n",
                            "{\nllvm.lrint:\n; @llvm.lround.i64.f64 @llvm.llrint.i64.f64\n",
                            1,
                        )
                ),
                Vec::new(),
            ),
            (
                "fixed-multiplication-names-and-unused-declarations",
                format!(
                    "{preamble}declare i64 @\"llvm.smul.f\\69x.i64\"(i64, i64, i32 immarg)\n\
                     declare i64 @llvm.umul.fix.sat.i64(i64, i64, i32 immarg)\n\ndefine {}\n\
                     declare i64 @llvm.smul.fix.sat.i64(i64, i64, i32 immarg)\n\
                     declare i64 @llvm.umul.fix.i64(i64, i64, i32 immarg)\n",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%\"value llvm.smul.fix\"")
                        .replace("%a", "%llvm.umul.fix")
                        .replacen(
                            "{\n",
                            "{\nllvm.smul.fix.sat:\n; @llvm.smul.fix.i64 @llvm.umul.fix.sat.i64\n",
                            1,
                        )
                ),
                Vec::new(),
            ),
            (
                "fixed-division-names-and-unused-declarations",
                format!(
                    "{preamble}declare i64 @\"llvm.sdiv.f\\69x.i64\"(i64, i64, i32 immarg)\n\
                     declare i64 @llvm.udiv.fix.sat.i64(i64, i64, i32 immarg)\n\ndefine {}\n\
                     declare i64 @llvm.sdiv.fix.sat.i64(i64, i64, i32 immarg)\n\
                     declare i64 @llvm.udiv.fix.i64(i64, i64, i32 immarg)\n",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%\"value llvm.sdiv.fix\"")
                        .replace("%a", "%llvm.udiv.fix")
                        .replacen(
                            "{\n",
                            "{\nllvm.sdiv.fix.sat:\n; @llvm.sdiv.fix.i64 @llvm.udiv.fix.sat.i64\n",
                            1,
                        )
                ),
                Vec::new(),
            ),
            (
                "runtime-policy-names-and-unused-declarations",
                format!(
                    "{preamble}declare i1 @\"llvm.\\61llow.runtime.check\"(metadata)\ndefine {}\ndeclare i1 @llvm.allow.ubsan.check(i8 immarg)\n!0 = !{{!\"@llvm.allow.runtime.check @llvm.allow.ubsan.check\"}}\n",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%\"value @llvm.allow.runtime.check\"")
                        .replace("%a", "%llvm.allow.ubsan.check")
                        .replace("ret i64 %scaled", "ret i64 %scaled, !annotation !0")
                        .replacen(
                            "{\n",
                            "{\n\"runtime policy block\":\n; call i1 @llvm.allow.runtime.check(metadata !\"my_check\")\n/* @llvm.allow.ubsan.check */\n",
                            1,
                        )
                ),
                Vec::new(),
            ),
            (
                "widenable-names-and-unused-declaration",
                format!(
                    "{preamble}define {}\ndeclare i1 @\"llvm.experimental.\\77idenable.condition\"()\n!0 = !{{!\"@llvm.experimental.widenable.condition\"}}\n",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%\"value @llvm.experimental.widenable.condition\"")
                        .replace("%a", "%llvm.experimental.widenable.condition")
                        .replace("ret i64 %scaled", "ret i64 %scaled, !annotation !0")
                        .replacen(
                            "{\n",
                            "{\n\"widenable.condition block\":\n; call i1 @llvm.experimental.widenable.condition()\n/* @llvm.experimental.widenable.condition */\n",
                            1,
                        )
                ),
                Vec::new(),
            ),
            (
                "counter-names-and-unused-declarations",
                format!(
                    "{preamble}declare i64 @llvm.readcyclecounter()\n\
                     declare i64 @llvm.readsteadycounter()\n\ndefine {}",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%\"value llvm.readcyclecounter\"")
                        .replace("%a", "%llvm.readcyclecounter")
                        .replacen(
                            "{\n",
                            "{\nllvm.readsteadycounter:\n; @llvm.readcyclecounter @llvm.readsteadycounter\n",
                            1,
                        )
                ),
                Vec::new(),
            ),
            (
                "register-names-and-unused-declarations",
                format!(
                    "{preamble}declare i64 @llvm.read_register.i64(metadata)\n\
                     declare i64 @llvm.read_volatile_register.i64(metadata)\n\
                     declare void @llvm.write_register.i64(metadata, i64)\n\ndefine {}",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%\"value llvm.read_register\"")
                        .replace("%a", "%llvm.read_register")
                        .replacen(
                            "{\n",
                            "{\nllvm.write_register:\n; @llvm.read_register.i64\n/* @llvm.write_register.i64 */\n",
                            1,
                        )
                ),
                Vec::new(),
            ),
            (
                "unused-fpclass-declarations",
                format!(
                    "{preamble}declare nofpclass(nan) double @\"llvm.f\\61bs.f64\"(double nofpclass(inf))\n\ndefine {}\ndeclare nofpclass(zero) double @llvm.ceil.f64(double nofpclass(nan))\n",
                    template.split_once("define ").unwrap().1
                ),
                Vec::new(),
            ),
            (
                "fpclass-local-and-annotation-names",
                format!(
                    "{}\n!nofpclass = !{{!0}}\n!0 = !{{!\"nofpclass(nan)\"}}\n",
                    template
                        .replace(
                            "%sum = add i64 %a, %b",
                            "%sum = add i64 %a, %b, !annotation !{!\"nofpclass\", !\"nofpclass(nan)\"}",
                        )
                        .replace("%sum", "%nofpclass")
                        .replace("%scaled", "%\"value nofpclass(nan)\"")
                ),
                Vec::new(),
            ),
            (
                "fpclass-label-and-unused-attribute-strings",
                format!(
                    "{preamble}declare i64 @unused(i64) \"nofpclass\"=\"nofpclass(nan)\"\ndeclare i64 @llvm.bswap.i64(i64 %nofpclass)\n\ndefine {}",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace(
                            "%sum = add i64 %a, %b",
                            "%swapped = call i64 @llvm.bswap.i64(i64 %a)\n  %restored = call i64 @llvm.bswap.i64(i64 %swapped)\n  %sum = add i64 %restored, %b",
                        )
                        .replacen("{\n", "{\nnofpclass:\n; nofpclass(nan)\n", 1)
                ),
                vec!["llvm.bswap.i64".to_owned()],
            ),
            (
                "range-value-names",
                template
                    .replace("%sum", "%range")
                    .replace("%scaled", "%\"value !range range(i64 1, 65)\""),
                Vec::new(),
            ),
            (
                "range-label-and-unused-declaration",
                format!(
                    "{preamble}declare i64 @range(i64)\n\ndefine {}",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replacen("{\n", "{\nrange:\n; range !range range(i64 1, 65)\n", 1)
                ),
                Vec::new(),
            ),
            (
                "unused-declaration-ranges",
                format!(
                    "{preamble}declare range(i64 1, 65) i64 @\"llvm.ct\\70op.i64\"(i64 range(i64 1, -1))\n\ndefine {}\ndeclare range(i64 1, -1) i64 @llvm.bswap.i64(i64 range(i64 1, -1))\n",
                    template.split_once("define ").unwrap().1
                ),
                Vec::new(),
            ),
            (
                "unused-declaration-range-with-other-call",
                format!(
                    "{preamble}declare range(i64 1, 65) i64 @llvm.ctpop.i64(i64) \"range\"=\"range(i64 1, 65)\"\n\
                     declare i64 @llvm.bswap.i64(i64 %range)\n\ndefine {}",
                    template.split_once("define ").unwrap().1.replace(
                        "%sum = add i64 %a, %b",
                        "%swapped = call i64 @llvm.bswap.i64(i64 %a)\n  %restored = call i64 @llvm.bswap.i64(i64 %swapped)\n  %sum = add i64 %restored, %b"
                    )
                ),
                vec!["llvm.bswap.i64".to_owned()],
            ),
            (
                "range-annotation",
                format!(
                    "{}\n!0 = !{{!\"range\", !\"!range\", !\"range(i64 1, 65)\"}}\n",
                    template.replace(
                        "%sum = add i64 %a, %b",
                        "%sum = add i64 %a, %b, !annotation !0"
                    )
                ),
                Vec::new(),
            ),
            (
                "inline-range-annotation",
                template.replace(
                    "%sum = add i64 %a, %b",
                    "%sum = add i64 %a, %b, !annotation !{!\"range\", !\"!range\", !\"range(i64 1, 65)\"}",
                ),
                Vec::new(),
            ),
            (
                "unused-range-metadata",
                format!("{template}\n!range = !{{!0}}\n!0 = !{{i64 1, i64 65}}\n"),
                Vec::new(),
            ),
            (
                "conversion-names-and-unused-declaration",
                format!(
                    "{preamble}declare i64 @fptosi(i64)\n\ndefine {}",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%fptosi")
                        .replacen("{\n", "{\nfptoui:\n; fptosi fptoui\n", 1)
                ),
                Vec::new(),
            ),
            (
                "width-conversion-names-and-unused-declarations",
                format!(
                    "{preamble}declare double @fptrunc(double)\ndeclare float @fpext(float)\n\ndefine {}",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%fptrunc")
                        .replace("%scaled", "%\"value fpext\"")
                        .replacen("{\n", "{\nfpext:\n; fptrunc fpext\n", 1)
                ),
                Vec::new(),
            ),
            (
                "pointer-conversion-names-and-unused-declaration",
                format!(
                    "{preamble}declare i64 @ptrtoint(i64)\n\ndefine {}",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%sum", "%\"value ptrtoint\"")
                        .replacen("{\n", "{\nptrtoint:\n; ptrtoint\n", 1)
                ),
                Vec::new(),
            ),
            (
                "poison-flag-names",
                template
                    .replace("%sum", "%\"disjoint nneg samesign\"")
                    .replace("%scaled", "%nneg")
                    .replacen("{\n", "{\nsamesign:\n; disjoint nneg samesign\n", 1),
                Vec::new(),
            ),
            (
                "floating-flag-names",
                template
                    .replace("%sum", "%\"nnan ninf fast\"")
                    .replace("%scaled", "%nsz")
                    .replace("%a", "%nnan")
                    .replace("%b", "%ninf")
                    .replacen("{\n", "{\nfast:\n; nnan ninf fast\n", 1),
                Vec::new(),
            ),
            (
                "atomic-label-names",
                template
                    .replace("%sum", "%atomicrmw")
                    .replace("%scaled", "%cmpxchg")
                    .replacen("{\n", "{\nfence:\n", 1),
                Vec::new(),
            ),
            (
                "atomic-quoted-comment",
                template
                    .replace("%sum", "%\"atomicrmw cmpxchg fence\"")
                    .replacen("{\n", "{\n; atomicrmw cmpxchg fence\n", 1),
                Vec::new(),
            ),
            (
                "integer-intrinsic",
                format!(
                    "{preamble}declare i64 @llvm.bswap.i64(i64)\n{integer_body}"
                ),
                vec!["llvm.bswap.i64".to_owned()],
            ),
            (
                "nounwind-declaration",
                format!(
                    "{preamble}declare i64 @llvm.bswap.i64(i64) nounwind\n{integer_body}"
                ),
                vec!["llvm.bswap.i64".to_owned()],
            ),
            (
                "comdat-after-declaration",
                format!(
                    "{preamble}declare i64 @llvm.bswap.i64(i64) nounwind\n$unused = comdat any\n{integer_body}"
                ),
                vec!["llvm.bswap.i64".to_owned()],
            ),
            (
                "quoted-comdat-after-declaration",
                format!(
                    "{preamble}declare i64 @llvm.bswap.i64(i64) nounwind\n$\"noreturn group\" = comdat any\n{integer_body}"
                ),
                vec!["llvm.bswap.i64".to_owned()],
            ),
            (
                "grouped-nounwind-declaration-after-entry",
                format!(
                    "{preamble}{integer_body}declare i64 @llvm.bswap.i64(i64) #7\nattributes #7 = {{ nounwind }}\n"
                ),
                vec!["llvm.bswap.i64".to_owned()],
            ),
            (
                "unused-noreturn-declaration",
                format!(
                    "{preamble}declare i64 @unused(i64) noreturn\ndeclare i64 @llvm.bswap.i64(i64)\n{integer_body}"
                ),
                vec!["llvm.bswap.i64".to_owned()],
            ),
            (
                "inline-unused-memory-intrinsic",
                format!(
                    "{preamble}define {}\ndeclare void @llvm.memset.p0.i64(ptr, i8, i64, i1 immarg)\n",
                    template.split_once("define ").unwrap().1.replace('\n', " ")
                ),
                vec!["llvm.memset.p0.i64".to_owned()],
            ),
            (
                "aggregate-prefix-inline-unused-memory-intrinsic",
                format!(
                    "{preamble}define {}\ndeclare void @llvm.memset.p0.i64(ptr, i8, i64, i1 immarg)\n",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace(") {", ") prefix {i64} {i64 0} {")
                        .replace('\n', " ")
                ),
                vec!["llvm.memset.p0.i64".to_owned()],
            ),
            (
                "nested-aggregate-types",
                format!(
                    "{preamble}define i64 @scale_add(i64 %a, i64 %b) {{\n  %pair = insertvalue {{i64, i64}} zeroinitializer, i64 %a, 0\n  %left = extractvalue {{i64, i64}} %pair, 0\n  %sum = add i64 %left, %b\n  %scaled = shl i64 %sum, 2\n  ret i64 %scaled\n}}\n"
                ),
                Vec::new(),
            ),
            (
                "quoted-brace-name",
                template.replace("%sum", "%\"value }\""),
                Vec::new(),
            ),
            (
                "unused-memory-intrinsic",
                format!(
                    "{preamble}declare void @llvm.memset.p0.i64(ptr, i8, i64, i1 immarg)\n\ndefine {}",
                    template.split_once("define ").unwrap().1
                ),
                Vec::new(),
            ),
            (
                "stack-state-names-and-unused-declarations",
                format!(
                    "{preamble}declare ptr @llvm.stacksave.p0()\ndeclare void @llvm.stackrestore.p0(ptr)\ndefine {}\n!0 = !{{!\"llvm.stacksave.p0 llvm.stackrestore.p0\"}}\n",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%a", "%stacksave")
                        .replace("%b", "%other")
                        .replacen("{\n", "{\nstackrestore:\n  ; llvm.stacksave.p0 llvm.stackrestore.p0\n", 1)
                        .replace("%sum, 2", "%sum, 2, !annotation !0")
                ),
                Vec::new(),
            ),
            (
                "inline-unused-stack-state-declarations",
                format!(
                    "{preamble}define {}\ndeclare ptr @llvm.stacksave.p0()\ndeclare void @llvm.stackrestore.p0(ptr)\n",
                    template
                        .split_once("define ")
                        .unwrap()
                        .1
                        .replace("%a", "%stackrestore")
                        .replace('\n', " ")
                ),
                Vec::new(),
            ),
            (
                "intrinsic-local-name",
                template.replace("%sum", "%llvm.memcpy.p0.p0.i64"),
                Vec::new(),
            ),
            (
                "intrinsic-quoted-local-name",
                template.replace("%sum", "%\"value llvm.memset.p0.i64\""),
                Vec::new(),
            ),
            (
                "intrinsic-label",
                template.replacen("{\n", "{\nllvm.memmove.p0.p0.i64:\n", 1),
                Vec::new(),
            ),
            (
                "intrinsic-comment",
                format!("; llvm.memcpy.p0.p0.i64 llvm.memset.p0.i64\n{template}"),
                Vec::new(),
            ),
            (
                "symbolic-local-names",
                template
                    .replace("%sum", "%poison")
                    .replace("%scaled", "%undef"),
                Vec::new(),
            ),
            (
                "symbolic-poison-label",
                template.replacen("{\n", "{\npoison:\n", 1),
                Vec::new(),
            ),
            (
                "symbolic-undef-label",
                template.replacen("{\n", "{\nundef:\n", 1),
                Vec::new(),
            ),
            (
                "symbolic-quoted-name",
                template.replace("%sum", "%\"poison undef\""),
                Vec::new(),
            ),
            (
                "symbolic-comment",
                format!("; poison undef\n{template}"),
                Vec::new(),
            ),
            (
                "concrete-freeze",
                template.replace(
                    "  %scaled = shl i64 %sum, 2",
                    "  %frozen = freeze i64 %sum\n  %scaled = shl i64 %frozen, 2",
                ),
                Vec::new(),
            ),
            (
                "assembly-local-name",
                template.replace("%sum", "%asm"),
                Vec::new(),
            ),
            (
                "assembly-label",
                template.replacen("{\n", "{\nasm:\n", 1),
                Vec::new(),
            ),
            (
                "assembly-quoted-name",
                template.replace("%sum", "%\"asm value\""),
                Vec::new(),
            ),
            (
                "assembly-comment",
                format!("; module asm \"asm\"\n{template}"),
                Vec::new(),
            ),
            (
                "assembly-global-name",
                format!(
                    "{preamble}@asm = global i64 0\ndefine {}",
                    template.split_once("define ").unwrap().1
                ),
                Vec::new(),
            ),
            (
                "definition-comment",
                format!("; define i64 @not_a_definition() {{}}\n{template}"),
                Vec::new(),
            ),
            (
                "definition-filename",
                format!("source_filename = \"define another function\"\n{template}"),
                Vec::new(),
            ),
            (
                "definition-constant",
                template.replacen(
                    "define ",
                    "@text = private constant [7 x i8] c\"define \"\ndefine ",
                    1,
                ),
                Vec::new(),
            ),
            (
                "definition-global-name",
                template.replacen("define ", "declare void @\"define note\"()\ndefine ", 1),
                Vec::new(),
            ),
            ("commented-targets", commented_targets, Vec::new()),
            ("tabbed-targets", tabbed_targets, Vec::new()),
            ("quoted-filename", quoted_filename, Vec::new()),
            ("same-line-targets", same_line_targets, Vec::new()),
            (
                "quoted-intrinsic",
                external("\"llvm.bitreverse.i32\""),
                vec!["llvm.bitreverse.i32".to_owned()],
            ),
            (
                "escaped-intrinsic",
                external(r#""llvm.\62itreverse.i32""#),
                vec!["llvm.bitreverse.i32".to_owned()],
            ),
        ] {
            let case_root = directory.path().join(name);
            fs::create_dir(&case_root).unwrap();
            fs::write(case_root.join("source.ll"), &source).unwrap();
            fs::write(case_root.join("target.ll"), &source).unwrap();
            let mut request = request();
            request.permitted_externals = allowed;
            let request_path = case_root.join("request.json");
            fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
            let out = case_root.join("out");
            assert!(
                !run(Options {
                    common: CommonOptions {
                        out: out.clone(),
                        toolchain: crate::PINNED_RUST.to_owned(),
                        timeout_ms: 30_000,
                        max_storage_mib: 64,
                        min_free_mib: 0,
                        check_lifecycle: false,
                    },
                    request: Some(request_path),
                    replay: None,
            alive_tv: None,
                })
                .unwrap()
            );
            let report: Value =
                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
            assert_eq!(report["outcome"], "unverified", "{name}: {report}");
            assert_eq!(report["replay"]["outcome"], "agreement");
            let observed = report["replay"]["samples"]
                .as_array()
                .unwrap()
                .iter()
                .map(|sample| {
                    (
                        [
                            sample["input"][0].as_u64().unwrap(),
                            sample["input"][1].as_u64().unwrap(),
                        ],
                        sample["source"].as_str().unwrap().parse::<u64>().unwrap(),
                        sample["target"].as_str().unwrap().parse::<u64>().unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            let expected = boundary_pairs()
                .into_iter()
                .map(|input| {
                    let result = input[0].wrapping_add(input[1]).wrapping_mul(4);
                    (input, result, result)
                })
                .collect::<Vec<_>>();
            assert_eq!(observed, expected, "{name}");
        }
    }

    #[test]
    fn non_utf8_modules_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        let mut source = format!("{preamble}declare i32 @\"a").into_bytes();
        source.push(0xff);
        source.extend_from_slice(
            b"s\"(i32)\n\ndefine i64 @scale_add(i64 %a, i64 %b) {\n  ret i64 %a\n}\n",
        );
        fs::write(directory.path().join("source.ll"), source).unwrap();
        fs::write(directory.path().join("target.ll"), template).unwrap();
        let request_path = directory.path().join("request.json");
        fs::write(&request_path, serde_json::to_vec(&request()).unwrap()).unwrap();
        let out = directory.path().join("out");
        assert!(
            !run(Options {
                common: CommonOptions {
                    out: out.clone(),
                    toolchain: crate::PINNED_RUST.to_owned(),
                    timeout_ms: 30_000,
                    max_storage_mib: 64,
                    min_free_mib: 0,
                    check_lifecycle: false,
                },
                request: Some(request_path),
                replay: None,
            alive_tv: None,
            })
            .unwrap()
        );
        let report: Value =
            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["outcome"], "unsupported");
        assert!(report.get("replay").is_none());
    }

    #[test]
    fn external_name_escapes_need_two_hexadecimal_digits() {
        for spelling in ["a\\+1s", "a\\6"] {
            assert!(decoded_llvm_string(spelling).is_err(), "{spelling}");
        }
    }

    #[test]
    fn ccc_prefixes_preserve_supported_visibility_and_return_attributes() {
        for prefix in [
            "",
            "ccc",
            "dso_local ccc",
            "dso_local cc 0",
            "dso_local hidden ccc noundef",
            "external dso_preemptable protected ccc signext",
        ] {
            let source = module("source.ll").replace("define i64", &format!("define {prefix} i64"));
            let found = reasons(&source, &module("target.ll"));
            assert!(found.is_empty(), "{prefix}: {found:?}");
        }
    }

    #[test]
    fn unsupported_prefixes_refuse_before_native_replay() {
        let directory = tempfile::tempdir().unwrap();
        let template = module("source.ll");
        let preamble = template.split_once("define ").unwrap().0;
        for (name, prefix, target_only) in [
            ("hidden-fastcc", "dso_local fastcc", false),
            ("numeric-convention", "dso_local cc 8", false),
            (
                "comment-before-fastcc",
                "dso_local ; ignored ccc i64 @not_entry(\n  fastcc",
                false,
            ),
            (
                "target-comment-before-fastcc",
                "dso_local ; ignored ccc i64 @not_entry(\n  fastcc",
                true,
            ),
            (
                "comment-in-numeric-convention",
                "dso_local cc ; ignored 0 i64 @not_entry(\n  8",
                false,
            ),
            (
                "target-comment-in-numeric-convention",
                "dso_local cc ; ignored 0 i64 @not_entry(\n  8",
                true,
            ),
            (
                "visibility-and-attribute",
                "dso_local hidden fastcc noundef",
                false,
            ),
            ("spir-convention", "spir_func", false),
            ("unknown-prefix", "futurecc", false),
            ("internal-entry", "internal", false),
            ("missing-numeric-convention", "cc", false),
            ("target-only", "dso_local fastcc", true),
        ] {
            let case_root = directory.path().join(name);
            fs::create_dir(&case_root).unwrap();
            let unsupported = format!(
                "{preamble}define {prefix} i64 @scale_add(i64 %a, i64 %b) {{\n  ret i64 0\n}}\n"
            );
            fs::write(
                case_root.join("source.ll"),
                if target_only { &template } else { &unsupported },
            )
            .unwrap();
            fs::write(case_root.join("target.ll"), &unsupported).unwrap();
            let request_path = case_root.join("request.json");
            fs::write(&request_path, serde_json::to_vec(&request()).unwrap()).unwrap();
            let out = case_root.join("out");
            assert!(
                !run(Options {
                    common: CommonOptions {
                        out: out.clone(),
                        toolchain: crate::PINNED_RUST.to_owned(),
                        timeout_ms: 30_000,
                        max_storage_mib: 64,
                        min_free_mib: 0,
                        check_lifecycle: false,
                    },
                    request: Some(request_path),
                    replay: None,
            alive_tv: None,
                })
                .unwrap()
            );
            let report: Value =
                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
            assert_eq!(report["outcome"], "unsupported", "{name}: {report}");
            assert!(report.get("replay").is_none());
        }
    }

    #[test]
    fn replay_output_accepts_complete_u64_records() {
        assert_eq!(
            replay_values("source", "0\n18446744073709551615\n", 2).unwrap(),
            [("0", 0), ("18446744073709551615", u64::MAX)]
        );
    }

    #[test]
    fn replay_output_rejects_missing_extra_and_invalid_records() {
        for stdout in [
            "",
            "0\n",
            "0\n1\n2\n",
            "0\nabsent\n",
            "0\n-1\n",
            "0\n18446744073709551616\n",
            "0\n\n",
            "0\n 1\n",
        ] {
            assert!(replay_values("target", stdout, 2).is_err(), "{stdout:?}");
        }
    }

    #[test]
    fn native_replay_rejects_empty_process_output() {
        if tools::locate(None, "clang").is_err() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let mut session = CommonOptions {
            out: directory.path().join("out"),
            toolchain: crate::PINNED_RUST.to_owned(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let module = fixture("exit-before-output.ll");
        let replay = replay(&mut session, &request(), &module, &module).unwrap();
        assert_eq!(replay["outcome"], "invalid_output");
        assert_eq!(replay["stage"], "source");
        assert_eq!(replay["execute"]["stdout"], "");
        assert!(replay.get("samples").is_none());
    }

    #[test]
    fn replay_calls_each_declared_entry() {
        if tools::locate(None, "clang").is_err() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let initial: Request =
            serde_json::from_slice(&fs::read(fixture("renamed-entry.json")).unwrap()).unwrap();
        for (name, source_entry, factor, outcome, target_value) in [
            ("agreement", "scale_add", 4, "unverified", "4"),
            ("disagreement", "scale_add", 5, "fail", "5"),
            ("library-collision", "labs", 4, "unverified", "4"),
        ] {
            let case_root = directory.path().join(name);
            fs::create_dir(&case_root).unwrap();
            let source = module("source.ll").replace("@scale_add(", &format!("@{source_entry}("));
            let target = module("target-renamed.ll").replace(", 4", &format!(", {factor}"));
            fs::write(case_root.join("source.ll"), source).unwrap();
            fs::write(case_root.join("target.ll"), target).unwrap();
            let mut request = initial.clone();
            request.source_module.entry = source_entry.to_owned();
            request.target_module.path = "target.ll".to_owned();
            let request_path = case_root.join("request.json");
            fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
            let out = case_root.join("out");
            assert!(
                !run(Options {
                    common: CommonOptions {
                        out: out.clone(),
                        toolchain: crate::PINNED_RUST.to_owned(),
                        timeout_ms: 30_000,
                        max_storage_mib: 64,
                        min_free_mib: 0,
                        check_lifecycle: false,
                    },
                    request: Some(request_path),
                    replay: None,
            alive_tv: None,
                })
                .unwrap()
            );
            let report: Value =
                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
            assert_eq!(report["outcome"], outcome, "{name}: {report}");
            let samples = report["replay"]["samples"].as_array().unwrap();
            let sample = samples
                .iter()
                .find(|sample| sample["input"][0] == 0 && sample["input"][1] == 1)
                .unwrap();
            assert_eq!(sample["source"], "4");
            assert_eq!(sample["target"], target_value);
            assert_eq!(
                samples.iter().all(|sample| sample["agree"] == true),
                factor == 4
            );
        }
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

    /// A stopped process names its stage.
    #[test]
    fn a_stopped_process_names_its_stage() {
        let replay = serde_json::json!({
            "stage": "target",
            "compile": {"status": "timeout", "exit_code": null},
        });
        assert_eq!(
            stopped_detail(&replay, "process timeout"),
            "The target stage stopped at the process timeout."
        );
        let quiet = serde_json::json!({"compile": {}});
        assert_eq!(
            stopped_detail(&quiet, "storage limit"),
            "The unknown stage stopped at the storage limit."
        );
    }

    /// A failed build names its stage and its first error line.
    #[test]
    fn a_failed_build_names_the_stderr_line() {
        let replay = serde_json::json!({
            "stage": "source",
            "compile": {"stderr": "Undefined symbols for architecture arm64:\n  \"_decode\"\n", "exit_code": 1},
        });
        assert_eq!(
            build_failure_detail(&replay),
            "The source module did not build or link: Undefined symbols for architecture arm64:"
        );
        let quiet = serde_json::json!({"stage": "target", "compile": {"stderr": ""}});
        assert_eq!(
            build_failure_detail(&quiet),
            "The target module did not build or link."
        );
    }

    /// Agreement names what it does not establish.
    #[test]
    fn agreement_names_the_refinement_gap() {
        assert_eq!(
            agreement_detail("refinement", 16),
            "Both modules agree on 16 boundary input pairs. Agreement does not establish a refinement. No relation checker ran."
        );
        assert_eq!(
            agreement_detail("equivalence", 16),
            "Both modules agree on 16 boundary input pairs. No relation checker ran."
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

    /// A failed replay process reports its own kind.
    #[test]
    fn a_failed_process_keeps_its_kind() {
        assert_eq!(failure_name(&ProcessStatus::Timeout), "timeout");
        assert_eq!(failure_name(&ProcessStatus::StorageLimit), "storage_limit");
        assert_eq!(failure_name(&ProcessStatus::Failure), "unsupported");
    }

    /// A named control must refute its pair, and the lane labels it.
    #[test]
    fn a_named_control_carries_an_expectation() {
        let raw = fs::read(fixture("control.json")).unwrap();
        let control: Request = serde_json::from_slice(&raw).unwrap();
        assert_eq!(control.control.as_deref(), Some("changed-multiplier"));
        assert!(control_reasons(&control).is_empty());
        let mut blank = control.clone();
        blank.control = Some(" ".to_owned());
        assert_eq!(control_reasons(&blank), ["The control name is empty"]);
        assert!(control_reasons(&request()).is_empty());
    }

    /// Another convention or attribute refuses the profile.
    #[test]
    fn the_convention_and_attribute_rule_refuses() {
        let mut widened = request();
        widened.calling_convention = "fastcc".to_owned();
        assert_eq!(
            request_reasons(&widened),
            vec!["This profile reads the ccc calling convention only".to_owned()]
        );
        let mut attributed = request();
        attributed.attributes = vec!["memory(none)".to_owned()];
        assert_eq!(
            request_reasons(&attributed),
            vec!["The attribute memory(none) is not supported".to_owned()]
        );
        let mut accepted = request();
        accepted.attributes = vec!["nounwind".to_owned()];
        assert!(request_reasons(&accepted).is_empty());
    }

    /// A refinement request carries a different obligation and binding.
    #[test]
    fn a_refinement_request_changes_the_obligation() {
        let equivalence = request();
        let raw = fs::read(fixture("refinement.json")).unwrap();
        let refinement: Request = serde_json::from_slice(&raw).unwrap();
        assert_eq!(
            obligation(&equivalence),
            "both directions on 16 boundary pairs of one two-i64-to-i64 function"
        );
        assert_eq!(
            obligation(&refinement),
            "source to target on 16 boundary pairs of one two-i64-to-i64 function"
        );
        let source = fs::read(fixture("source.ll")).unwrap();
        let target = fs::read(fixture("target.ll")).unwrap();
        assert_ne!(
            binding_sha256(&equivalence, &source, &target).unwrap(),
            binding_sha256(&refinement, &source, &target).unwrap()
        );
    }

    /// A relation and direction pair admits or refuses by one rule.
    #[test]
    fn the_relation_rule_refuses_a_mismatched_direction() {
        let mut equivalence = request();
        assert!(relation_reasons(&equivalence).is_empty());
        equivalence.direction = "source-to-target".to_owned();
        assert_eq!(
            relation_reasons(&equivalence),
            ["An equivalence request needs both directions"]
        );
        let raw = fs::read(fixture("refinement.json")).unwrap();
        let mut refinement: Request = serde_json::from_slice(&raw).unwrap();
        assert!(relation_reasons(&refinement).is_empty());
        refinement.direction = "both".to_owned();
        assert_eq!(
            relation_reasons(&refinement),
            ["A refinement request names one direction"]
        );
    }

    /// The boundary table covers sixteen pairs.
    #[test]
    fn the_boundary_table_covers_sixteen_pairs() {
        assert_eq!(boundary_pairs().len(), 16);
    }

    /// Another shape refuses the profile.
    #[test]
    fn another_shape_refuses() {
        let mut widened = request();
        widened.arguments.push("i64".to_owned());
        assert_eq!(
            shape_reasons(&widened),
            ["This profile reads the two-i64-to-i64 shape only"]
        );
        assert!(shape_reasons(&request()).is_empty());
    }

    /// A changed input domain moves the binding.
    #[test]
    fn a_changed_input_domain_moves_the_binding() {
        let source = module("source.ll");
        let target = module("target.ll");
        let mut request = request();
        let before = binding_sha256(&request, source.as_bytes(), target.as_bytes()).unwrap();
        request.input_domain = "all-u64-pairs-except-zero".to_owned();
        let after = binding_sha256(&request, source.as_bytes(), target.as_bytes()).unwrap();
        assert_ne!(before, after);
    }
}
