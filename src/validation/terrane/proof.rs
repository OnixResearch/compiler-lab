//! Separate front-end acceptance from fresh local proof evidence.

use super::{Artifact, Pins, Setup, artifact, source::Snapshot, write_bytes};
use crate::process::{ProcessOutput, ProcessStatus};
use crate::validation::{Outcome, Session, process_passed};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const BRIDGE: &[u8] = include_bytes!("bridge.rs");
const MODULES: [&str; 7] = [
    "arithmetic",
    "cas_loop",
    "reachability",
    "dominator_tree",
    "fetch_add",
    "ssa_construction",
    "constant_folding",
];
const ARITHMETIC_FUNCTIONS: [&str; 5] = [
    "constant_folding::fold_expr",
    "constant_folding::compiler_lab_arithmetic_bridge",
    "constant_folding::wrapping_sub_matches_spec",
    "constant_folding::wrapping_mul_matches_spec",
    "fetch_add::u64_wrapping_add",
];
const CONTROL: &[u8] = br#"use vstd::prelude::*;
verus! {
    pub proof fn compiler_lab_reject_false_claim() {
        #[verifier::proof_note("compiler_lab_false_claim")]
        assert(false);
    }
}
"#;

#[derive(Serialize)]
pub(super) struct Stage {
    pub outcome: Outcome,
    pub detail: String,
    pub verified: Option<u64>,
    pub errors: Option<u64>,
    pub functions: Vec<FunctionResult>,
    pub output: Option<Artifact>,
}

impl Stage {
    fn absent(detail: &str) -> Self {
        Self {
            outcome: Outcome::Unverified,
            detail: detail.into(),
            verified: None,
            errors: None,
            functions: vec![],
            output: None,
        }
    }
}

#[derive(Serialize)]
pub(super) struct Case {
    pub surface: &'static str,
    pub scope: &'static str,
    pub postcondition_style: &'static str,
    pub frontend: Stage,
    pub proof: Stage,
    pub admitted: bool,
    pub sources: Vec<Artifact>,
}

#[derive(Debug, Deserialize)]
struct Export {
    verus: Version,
    #[serde(rename = "verification-results")]
    verification: Verification,
    #[serde(rename = "times-ms")]
    times: Option<Times>,
    #[serde(rename = "func-details")]
    details: BTreeMap<String, FunctionDetails>,
}

#[derive(Debug, Deserialize)]
struct Version {
    version: String,
    commit: String,
}

#[derive(Debug, Deserialize)]
struct FunctionDetails {
    obligation_proof_notes: Vec<String>,
    failed_proof_notes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Verification {
    #[serde(rename = "encountered-error")]
    encountered_error: bool,
    #[serde(rename = "encountered-vir-error")]
    encountered_vir_error: bool,
    success: Option<bool>,
    verified: Option<u64>,
    errors: Option<u64>,
    #[serde(rename = "is-verifying-entire-crate")]
    entire_crate: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct Times {
    smt: Option<Smt>,
}

#[derive(Debug, Deserialize)]
struct Smt {
    #[serde(rename = "smt-run-module-times")]
    modules: Vec<ModuleTimes>,
}

#[derive(Debug, Deserialize)]
struct ModuleTimes {
    #[serde(rename = "function-breakdown")]
    functions: Vec<FunctionResult>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(super) struct FunctionResult {
    function: String,
    success: bool,
}

fn local_name(name: &str) -> Option<&str> {
    name.strip_prefix("compiler_lab_terrane::")
}

fn decode(bytes: &[u8], pins: &Pins) -> Result<Export> {
    let export: Export = serde_json::from_slice(bytes).context("Decode the Verus export")?;
    ensure!(
        export.verus.version == pins.verus_version && export.verus.commit == pins.verus_commit,
        "The verifier export identity differs"
    );
    Ok(export)
}

fn complete(export: &Export, functions: &[&str]) -> bool {
    let result = &export.verification;
    !result.encountered_error
        && !result.encountered_vir_error
        && result.success == Some(true)
        && result.entire_crate == Some(true)
        && result.errors == Some(0)
        && result.verified.is_some_and(|count| count > 0)
        && functions.iter().all(|name| {
            let mut matching = function_results(export)
                .filter(|function| local_name(&function.function) == Some(*name));
            matching.next().is_some_and(|function| function.success) && matching.next().is_none()
        })
}

fn function_results(export: &Export) -> impl Iterator<Item = &FunctionResult> {
    export
        .times
        .iter()
        .filter_map(|times| times.smt.as_ref())
        .flat_map(|smt| &smt.modules)
        .flat_map(|module| &module.functions)
}

pub(super) fn arithmetic(
    session: &mut Session,
    snapshot: &Snapshot,
    setup: &Setup,
    pins: &Pins,
) -> Result<Case> {
    let mut root = String::from(
        "#![cfg_attr(not(verus_keep_ghost), feature(register_tool))]\n#![register_tool(tigerstyle)]\n#![cfg_attr(verus_keep_ghost, verifier::deprecated_postcondition_mut_ref_style(true))]\n",
    );
    let mut sources = Vec::new();
    for module in MODULES {
        let mut bytes = fs::read(snapshot.root().join(format!("src/{module}.rs")))?;
        if module == "constant_folding" {
            bytes.extend_from_slice(b"\n");
            bytes.extend_from_slice(BRIDGE);
        }
        sources.push(write_bytes(
            session,
            &format!("proofs/arithmetic/modules/{module}.rs"),
            &bytes,
        )?);
        root.push_str(&format!(
            "#[path = \"modules/{module}.rs\"] pub mod {module};\n"
        ));
    }
    sources.push(write_bytes(session, "proofs/arithmetic/bridge.rs", BRIDGE)?);
    let root = write_bytes(session, "proofs/arithmetic/root.rs", root.as_bytes())?;
    sources.push(root.clone());
    run_case(
        session,
        snapshot,
        setup,
        pins,
        "arithmetic",
        "Terrane fold_expr returns the corresponding wrapping or bitwise u64 result for unrestricted operands. No evaluator or compiler proof transfers.",
        "upstream_legacy",
        root.path,
        sources,
        &ARITHMETIC_FUNCTIONS,
    )
}

pub(super) fn provenance(
    session: &mut Session,
    snapshot: &Snapshot,
    setup: &Setup,
    pins: &Pins,
) -> Result<Case> {
    let source = write_bytes(
        session,
        "proofs/provenance/source.rs",
        &fs::read(snapshot.root().join("src/proof/artifact/provenance.rs"))?,
    )?;
    run_case(
        session,
        snapshot,
        setup,
        pins,
        "provenance",
        "Local predicates over caller-supplied metadata. These predicates do not validate proof truth or downstream correctness.",
        "native",
        source.path.clone(),
        vec![source],
        &["metadata_valid", "identity_valid", "boundary_valid"],
    )
}

pub(super) fn wasm(
    session: &mut Session,
    snapshot: &Snapshot,
    setup: &Setup,
    pins: &Pins,
) -> Result<Case> {
    let source = write_bytes(
        session,
        "proofs/wasm/source.rs",
        &fs::read(snapshot.root().join("src/wasm_primitives.rs"))?,
    )?;
    run_case(
        session,
        snapshot,
        setup,
        pins,
        "wasm",
        "Standalone upstream Wasm primitive contracts. No complete i64 execution semantics or arithmetic bridge applies.",
        "native",
        source.path.clone(),
        vec![source],
        &["exec_i32_add"],
    )
}

#[allow(clippy::too_many_arguments)]
fn run_case(
    session: &mut Session,
    snapshot: &Snapshot,
    setup: &Setup,
    pins: &Pins,
    surface: &'static str,
    scope: &'static str,
    postcondition_style: &'static str,
    root: PathBuf,
    sources: Vec<Artifact>,
    functions: &[&str],
) -> Result<Case> {
    snapshot.check()?;
    check_sources(&sources)?;
    let frontend = run_stage(session, setup, pins, surface, &root, true, &[])?;
    snapshot.check()?;
    check_sources(&sources)?;
    let proof = if frontend.outcome == Outcome::Pass {
        run_stage(session, setup, pins, surface, &root, false, functions)?
    } else {
        Stage::absent("The front end did not accept this source. No proof command ran.")
    };
    snapshot.check()?;
    check_sources(&sources)?;
    Ok(Case {
        surface,
        scope,
        postcondition_style,
        frontend,
        proof,
        admitted: false,
        sources,
    })
}

fn check_sources(sources: &[Artifact]) -> Result<()> {
    for source in sources {
        ensure!(
            artifact(&source.path)?.blake3 == source.blake3,
            "A verifier input changed during its check"
        );
    }
    Ok(())
}

fn command(setup: &Setup, session: &Session, root: &Path, frontend: bool) -> Command {
    let library = setup.verus_root.join("libexec/verus");
    let mut command = Command::new(setup.verus_root.join("bin/terrane-verus"));
    command
        .env_clear()
        .current_dir(&session.root)
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", session.root.join("home"))
        .env("TMPDIR", session.root.join("tmp"))
        .args([
            "--crate-type=lib",
            "--crate-name=compiler_lab_terrane",
            "--edition=2024",
            "--output-json",
            "--time",
            "--no-cheating",
            "--triggers-mode",
            "silent",
            "--rlimit",
            "20",
            "--num-threads",
            "1",
        ]);
    if frontend {
        command.arg("--no-verify");
    }
    for (name, file) in [
        ("vstd", "libvstd.rlib".to_owned()),
        ("verus_builtin", "libverus_builtin.rlib".to_owned()),
        (
            "verus_builtin_macros",
            format!("libverus_builtin_macros{}", std::env::consts::DLL_SUFFIX),
        ),
        (
            "verus_state_machines_macros",
            format!(
                "libverus_state_machines_macros{}",
                std::env::consts::DLL_SUFFIX
            ),
        ),
    ] {
        command
            .arg("--extern")
            .arg(format!("{name}={}", library.join(file).display()));
    }
    command
        .arg("-L")
        .arg(format!("dependency={}", library.display()))
        .arg("--log-dir")
        .arg(session.root.join("verus-logs"))
        .arg(root);
    command
}

fn run_stage(
    session: &mut Session,
    setup: &Setup,
    pins: &Pins,
    surface: &str,
    root: &Path,
    frontend: bool,
    functions: &[&str],
) -> Result<Stage> {
    fs::create_dir_all(session.root.join("tmp"))?;
    fs::create_dir_all(session.root.join("home"))?;
    let phase = if frontend { "frontend" } else { "proof" };
    let path = session.root.join(format!("proofs/{surface}/{phase}.json"));
    let mut command = command(setup, session, root, frontend);
    let process =
        session.run_to_file(&format!("terrane-{surface}-{phase}"), &mut command, &path)?;
    let mut stage = Stage {
        outcome: Outcome::from_process(&process),
        detail: String::new(),
        verified: None,
        errors: None,
        functions: vec![],
        output: if path.try_exists()? {
            Some(artifact(&path)?)
        } else {
            None
        },
    };
    if matches!(
        process.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit
    ) {
        stage.detail = format!(
            "The {phase} command did not complete: {}",
            process.status.label()
        );
        return Ok(stage);
    }
    let bytes = super::read_bounded(&path, 16 * 1024 * 1024)?;
    match decode(&bytes, pins) {
        Ok(export) => {
            stage.verified = export.verification.verified;
            stage.errors = export.verification.errors;
            stage.functions = function_results(&export).cloned().collect();
            let accepted = if frontend {
                process_passed(&process)
                    && !export.verification.encountered_error
                    && !export.verification.encountered_vir_error
                    && export.verification.errors.unwrap_or(0) == 0
            } else {
                process_passed(&process) && complete(&export, functions)
            };
            stage.outcome = if accepted {
                Outcome::Pass
            } else if process_passed(&process) {
                Outcome::Unverified
            } else {
                Outcome::Fail
            };
            stage.detail = if accepted {
                format!("The {phase} check passed for this exact source.")
            } else {
                format!(
                    "The {phase} check lacks complete accepted evidence. Inspect the command diagnostics."
                )
            };
        }
        Err(error) => {
            stage.outcome = if process_passed(&process) {
                Outcome::Unverified
            } else {
                Outcome::Fail
            };
            stage.detail = format!("The {phase} export is not valid proof evidence: {error:#}");
        }
    }
    Ok(stage)
}

#[derive(Serialize)]
pub(super) struct Control {
    pub expected_rejection: bool,
    pub process: ProcessOutput,
    pub source: Artifact,
    pub output: Option<Artifact>,
}

pub(super) fn control(session: &mut Session, setup: &Setup, pins: &Pins) -> Result<Control> {
    let source = write_bytes(session, "proofs/control/source.rs", CONTROL)?;
    let path = session.root.join("proofs/control/proof.json");
    let mut command = command(setup, session, &source.path, false);
    let process = session.run_to_file("terrane-false-claim-control", &mut command, &path)?;
    let rejected = if process.status == ProcessStatus::Failure && process.exit_code == Some(1) {
        let bytes = super::read_bounded(&path, 16 * 1024 * 1024)?;
        decode(&bytes, pins).is_ok_and(|export| assertion_rejected(&export))
    } else {
        false
    };
    check_sources(std::slice::from_ref(&source))?;
    Ok(Control {
        expected_rejection: rejected,
        process,
        source,
        output: if path.try_exists()? {
            Some(artifact(&path)?)
        } else {
            None
        },
    })
}

fn assertion_rejected(export: &Export) -> bool {
    export.verification.success == Some(false)
        && export.verification.entire_crate == Some(true)
        && !export.verification.encountered_vir_error
        && export.verification.errors.is_some_and(|errors| errors > 0)
        && function_results(export).any(|function| {
            local_name(&function.function) == Some("compiler_lab_reject_false_claim")
                && !function.success
        })
        && export
            .details
            .get("compiler_lab_terrane::compiler_lab_reject_false_claim")
            .is_some_and(|details| {
                details
                    .obligation_proof_notes
                    .iter()
                    .any(|note| note == "compiler_lab_false_claim")
                    && details.failed_proof_notes == ["compiler_lab_false_claim"]
            })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn export() -> serde_json::Value {
        let pins: Pins = serde_json::from_slice(super::super::PINS).unwrap();
        json!({"verus": {"version": pins.verus_version, "commit": pins.verus_commit},
        "func-details": {},
        "verification-results": {"encountered-error": false, "encountered-vir-error": false,
            "success": true, "verified": 1, "errors": 0, "is-verifying-entire-crate": true},
        "times-ms": {"smt": {"smt-run-module-times": [{"function-breakdown": [
            {"function": "compiler_lab_terrane::constant_folding::compiler_lab_arithmetic_bridge", "success": true}
        ]}]}}})
    }

    #[test]
    fn proof_admission_needs_complete_named_verification() {
        let pins: Pins = serde_json::from_slice(super::super::PINS).unwrap();
        let required = ["constant_folding::compiler_lab_arithmetic_bridge"];
        for (pointer, replacement) in [
            ("/verification-results/verified", json!(0)),
            ("/verification-results/errors", json!(1)),
            (
                "/verification-results/is-verifying-entire-crate",
                json!(false),
            ),
            ("/verification-results/encountered-error", json!(true)),
            (
                "/times-ms/smt/smt-run-module-times/0/function-breakdown/0/function",
                json!("another_crate::constant_folding::compiler_lab_arithmetic_bridge"),
            ),
            (
                "/times-ms/smt/smt-run-module-times/0/function-breakdown/0/success",
                json!(false),
            ),
        ] {
            let mut value = export();
            *value.pointer_mut(pointer).unwrap() = replacement;
            assert!(!complete(
                &decode(&serde_json::to_vec(&value).unwrap(), &pins).unwrap(),
                &required
            ));
        }
        let value = export();
        assert!(complete(
            &decode(&serde_json::to_vec(&value).unwrap(), &pins).unwrap(),
            &required
        ));
    }

    #[test]
    fn solver_cancellation_cannot_satisfy_the_false_claim_control() {
        let pins: Pins = serde_json::from_slice(super::super::PINS).unwrap();
        let mut value = export();
        value["verification-results"]["success"] = json!(false);
        value["verification-results"]["errors"] = json!(1);
        value["times-ms"]["smt"]["smt-run-module-times"][0]["function-breakdown"] = json!([
            {"function": "compiler_lab_terrane::compiler_lab_reject_false_claim", "success": false}
        ]);
        value["func-details"] = json!({"compiler_lab_terrane::compiler_lab_reject_false_claim": {
            "obligation_proof_notes": ["compiler_lab_false_claim"], "failed_proof_notes": []
        }});
        assert!(!assertion_rejected(
            &decode(&serde_json::to_vec(&value).unwrap(), &pins).unwrap()
        ));
        value["func-details"]["compiler_lab_terrane::compiler_lab_reject_false_claim"]["failed_proof_notes"] =
            json!(["compiler_lab_false_claim"]);
        assert!(assertion_rejected(
            &decode(&serde_json::to_vec(&value).unwrap(), &pins).unwrap()
        ));
    }

    #[test]
    fn proof_export_rejects_duplicate_or_wrong_identity() {
        let pins: Pins = serde_json::from_slice(super::super::PINS).unwrap();
        let mut value = export();
        value["verus"]["commit"] = json!("another_commit");
        assert!(decode(&serde_json::to_vec(&value).unwrap(), &pins).is_err());
        let bytes = serde_json::to_string(&export()).unwrap();
        let duplicate = format!("{{\"verification-results\":{{}},{}", &bytes[1..]);
        assert!(decode(duplicate.as_bytes(), &pins).is_err());
        assert!(decode(b"verification results: 1 verified, 0 errors", &pins).is_err());
    }

    #[test]
    fn storage_stop_before_verifier_spawn_retains_its_outcome() {
        let temporary = tempfile::tempdir().unwrap();
        let options = crate::validation::CommonOptions {
            out: temporary.path().join("run"),
            toolchain: "test".into(),
            timeout_ms: 1000,
            max_storage_mib: 1,
            min_free_mib: 0,
            check_lifecycle: false,
        };
        let mut session = options.session().unwrap();
        let source = write_bytes(&session, "proofs/resource/source.rs", CONTROL).unwrap();
        let setup = Setup {
            schema: 1,
            source_root: session.root.clone(),
            source_archive: session.root.join("unused.tar.gz"),
            cargo_home: session.root.join("cargo"),
            rust_root: session.root.join("rust"),
            verus_root: session.root.join("absent-verus"),
        };
        let pins: Pins = serde_json::from_slice(super::super::PINS).unwrap();
        fs::File::create(session.root.join("large"))
            .unwrap()
            .set_len(2 * 1024 * 1024)
            .unwrap();
        let stage = run_stage(
            &mut session,
            &setup,
            &pins,
            "resource",
            &source.path,
            false,
            &[],
        )
        .unwrap();
        assert_eq!(stage.outcome, Outcome::StorageLimit);
        assert!(stage.output.is_none());
    }
}
