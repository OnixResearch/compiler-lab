//! Exact Core Wasm module proofs with pinned WasmCert semantics.
//!
//! The claim covers Wasmtime input bytes, not native compiler output.

use super::{CommonOptions, Outcome, Session, process_passed, tools};
use crate::case::Case;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const CLAIM: &str = "wasmcert-exact-core-module-universal-i64-v1";
const PINS: &str = include_str!("wasm_proof/pins.json");
const ASSESSMENT: &str = include_str!("wasm_proof/assessment.json");

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Pinned Nix closure from nix/setup-wasm-proof.py.
    #[arg(long)]
    pub proofs_root: Option<PathBuf>,
    /// Explicit case JSON. The normal case generator supplies the default.
    #[arg(long, conflicts_with = "recheck")]
    pub case: Option<PathBuf>,
    /// Retained session directory. Replay does not call the emitter.
    #[arg(long, conflicts_with = "case")]
    pub recheck: Option<PathBuf>,
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u64).range(1..=256))]
    pub size: u64,
    /// Case generator profile. The switch profile holds one fixed switch shape.
    #[arg(long, value_enum, default_value_t = crate::case::GenerationProfile::Scalar)]
    pub generation: crate::case::GenerationProfile,
    /// Bound for the upstream proof-producing interpreter.
    #[arg(long, default_value_t = 256, value_parser = clap::value_parser!(u64).range(1..=1000000))]
    pub max_steps: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub schema: u32,
    pub claim: String,
    pub case: Case,
    pub module: Vec<u8>,
    pub module_sha256: String,
    pub export: String,
    pub parameters: [String; 2],
    pub results: [String; 1],
    pub max_steps: u64,
    pub pins_sha256: String,
    pub emitter: String,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    capture_identity: Option<String>,
    kernel_runs: u32,
    controls: Vec<Value>,
    closure: Option<Value>,
    proof: Option<Value>,
    offline_replay: bool,
    detail: String,
    scope: &'static str,
}

pub fn capture(case: &Case, max_steps: u64) -> Result<Capture> {
    case.validate()?;
    ensure!(!case.observes_every_step(), UNSUPPORTED_SCHEMA_DETAIL);
    ensure!(
        (1..=1_000_000).contains(&max_steps),
        "The proof bound is invalid"
    );
    let module = crate::wasm::encode(case)?;
    Ok(Capture {
        schema: 1,
        claim: CLAIM.to_owned(),
        case: case.clone(),
        module_sha256: sha256(&module),
        module,
        export: "generated".to_owned(),
        parameters: ["i64".to_owned(), "i64".to_owned()],
        results: ["i64".to_owned()],
        max_steps,
        pins_sha256: sha256(PINS.as_bytes()),
        emitter: "compiler-lab wasm::encode".to_owned(),
    })
}

fn validate_capture(capture: &Capture) -> Result<()> {
    capture.case.validate()?;
    ensure!(
        !capture.case.observes_every_step(),
        UNSUPPORTED_SCHEMA_DETAIL
    );
    ensure!(
        capture.schema == 1 && capture.claim == CLAIM,
        "The capture schema or claim differs"
    );
    ensure!(
        capture.module_sha256 == sha256(&capture.module),
        "The retained module identity differs"
    );
    ensure!(
        capture.pins_sha256 == sha256(PINS.as_bytes()),
        "The retained pins differ"
    );
    ensure!(
        capture.export == "generated"
            && capture.parameters == ["i64", "i64"]
            && capture.results == ["i64"],
        "The retained export or function type differs"
    );
    ensure!(
        capture.emitter == "compiler-lab wasm::encode",
        "The emitter identity differs"
    );
    ensure!(
        (1..=1_000_000).contains(&capture.max_steps),
        "The retained proof bound is invalid"
    );
    Ok(())
}

pub fn run(options: Options) -> Result<bool> {
    if let Some(path) = &options.case {
        ensure!(
            path.is_file(),
            "The case JSON is not a file at {}",
            path.display()
        );
    }
    let mut session = options.common.session()?;
    session.write("pins.json", &serde_json::from_str::<Value>(PINS)?)?;
    session.write(
        "assessment.json",
        &serde_json::from_str::<Value>(ASSESSMENT)?,
    )?;
    session.write(
        "proof-options.json",
        &json!({
            "proofs_root": options.proofs_root, "case": options.case,
            "recheck": options.recheck, "seed": options.seed, "size": options.size,
            "max_steps": options.max_steps,
        }),
    )?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Unverified,
        capture_identity: None,
        kernel_runs: 0,
        controls: Vec::new(),
        closure: None,
        proof: None,
        offline_replay: options.recheck.is_some(),
        detail: String::new(),
        scope: "All i64 input pairs under upstream WasmCert reduction. The claim covers the exact Wasmtime input module. It does not cover Cranelift or Winch output. The upstream binary decoder is unverified.",
    };
    match check(&options, &mut session, &mut report) {
        Ok(outcome) => report.outcome = outcome,
        Err(error) => {
            report.outcome = Outcome::from_error(&error);
            report.detail = format!("{error:#}");
        }
    }
    session.finish(&report, report.outcome == Outcome::Pass)
}

/// The theorem and its controls cover the case schema 1 result only.
pub const UNSUPPORTED_SCHEMA_DETAIL: &str = "The proof lane supports case schema 1 only. Case schema 2 observes every step through a checksum, which the exact-module theorem does not cover.";

/// The case features that the exact-module proof does not admit.
pub const UNSUPPORTED_CASE_DETAIL: &str =
    "The proof lane does not support buffers, contracts, or memory instructions.";

/// A switch whose label span is short lowers through a branch table.
pub const UNSUPPORTED_SWITCH_DETAIL: &str = "A switch with a label span below 256 needs the branch table, which this proof lane does not admit.";

/// A switch plus another split exceeds the declared proof budget here.
pub const UNSUPPORTED_SPLIT_DETAIL: &str = "The proof lane admits one symbolic split. A branch or switch that shares a case with another one grows past the budget here.";

/// A loop step exceeds the declared proof budget here.
pub const UNSUPPORTED_LOOP_DETAIL: &str =
    "A loop step needs the parsed-module replay, which grows past this proof budget.";

/// Return why the proof does not admit this case, or `None` when it does.
///
/// The capability matrix calls this function, so a new restricted case feature
/// cannot leave the published inventory stale.
pub fn unsupported_case_detail(case: &Case) -> Option<&'static str> {
    if case.observes_every_step() {
        return Some(UNSUPPORTED_SCHEMA_DETAIL);
    }
    if case.buffers.is_some()
        || case.contract.is_some()
        || case.steps.iter().any(|step| {
            matches!(
                step,
                crate::evaluator::Step::Load { .. } | crate::evaluator::Step::Store { .. }
            )
        })
    {
        return Some(UNSUPPORTED_CASE_DETAIL);
    }
    let dense_switch = case.steps.iter().any(|step| match step {
        crate::evaluator::Step::Switch { cases, .. } => {
            let span = cases
                .iter()
                .map(|arm| arm.0)
                .min()
                .zip(cases.iter().map(|arm| arm.0).max());
            span.is_some_and(|(minimum, maximum)| maximum - minimum < 256)
        }
        _ => false,
    });
    if dense_switch {
        return Some(UNSUPPORTED_SWITCH_DETAIL);
    }
    let loops = case
        .steps
        .iter()
        .filter(|step| matches!(step, crate::evaluator::Step::Loop { .. }))
        .count();
    if loops > 0 {
        return Some(UNSUPPORTED_LOOP_DETAIL);
    }
    let switches = case
        .steps
        .iter()
        .filter(|step| matches!(step, crate::evaluator::Step::Switch { .. }))
        .count();
    let branches = case
        .steps
        .iter()
        .filter(|step| matches!(step, crate::evaluator::Step::Branch { .. }))
        .count();
    (switches + branches > 1).then_some(UNSUPPORTED_SPLIT_DETAIL)
}

fn check(options: &Options, session: &mut Session, report: &mut Report) -> Result<Outcome> {
    let capture = if let Some(root) = &options.recheck {
        read_json::<Capture>(&root.join("capture.json"))?
    } else {
        let case = match &options.case {
            Some(path) => read_json(path)?,
            None => crate::case::generate_with_profile(
                options.seed,
                options.size as usize,
                options.generation,
            ),
        };
        if let Err(error) = case.validate() {
            report.detail = error.to_string();
            return Ok(Outcome::Unsupported);
        }
        if case.observes_every_step() {
            report.detail = UNSUPPORTED_SCHEMA_DETAIL.to_owned();
            return Ok(Outcome::Unsupported);
        }
        capture(&case, options.max_steps)?
    };
    validate_capture(&capture)?;
    if let Some(retained) = &options.recheck {
        ensure!(
            fs::read(retained.join("module.wasm"))? == capture.module,
            "The retained module file differs from the capture"
        );
        ensure!(
            read_json::<Case>(&retained.join("case.json"))? == capture.case,
            "The retained case file differs from the capture"
        );
    }
    let identity = sha256(&serde_json::to_vec(&capture)?);
    report.capture_identity = Some(identity.clone());
    session.write("capture.json", &capture)?;
    session.write("case.json", &capture.case)?;
    write_bytes(session, "module.wasm", &capture.module)?;
    let Some(root) = &options.proofs_root else {
        report.detail = "The pinned WasmCert closure is absent. Use --proofs-root.".to_owned();
        return Ok(Outcome::Unavailable);
    };
    if let Some(detail) = unsupported_case_detail(&capture.case) {
        report.detail = detail.to_owned();
        return Ok(Outcome::Unsupported);
    }
    let python = tools::locate(None, "python3")?;
    let Some(root) = prepare(session, root, report)? else {
        return Ok(report.outcome);
    };
    write_bytes(
        session,
        "tooling/check.py",
        include_bytes!("wasm_proof/check.py"),
    )?;
    write_bytes(
        session,
        "tooling/controls.py",
        include_bytes!("wasm_proof/controls.py"),
    )?;
    write_bytes(session, "tooling/pins.json", PINS.as_bytes())?;
    let mut command = Command::new(&python);
    clean_proof_environment(&mut command);
    command
        .arg("-I")
        .arg(session.root.join("tooling/check.py"))
        .arg("--module")
        .arg(session.root.join("module.wasm"))
        .arg("--case")
        .arg(session.root.join("case.json"))
        .arg("--fuel")
        .arg(capture.max_steps.to_string())
        .arg("--out")
        .arg(session.root.join("proof"))
        .arg("--coqc")
        .arg(root.join("bin/coqc"))
        .arg("--timeout-ms")
        .arg(options.common.timeout_ms.to_string());
    let process = session.run("wasm-exact-theorem", &mut command)?;
    let derive: Value = if session.root.join("proof/derive.json").is_file() {
        read_json(&session.root.join("proof/derive.json"))?
    } else {
        json!({"process": process})
    };
    report.proof = Some(derive.clone());
    if !process_passed(&process) {
        report.detail = "The upstream exact-module theorem did not close. No sample execution replaces the theorem.".to_owned();
        return Ok(match derive["outcome"].as_str() {
            Some("unsupported") => Outcome::Unsupported,
            Some("unavailable") => Outcome::Unavailable,
            Some("timeout") => Outcome::Timeout,
            _ => nonproof(&process),
        });
    }
    let pins: Value = serde_json::from_str(PINS)?;
    let mut expected = string_array(&pins["allowed_upstream_axioms"])?;
    expected.extend(string_array(&pins["opaque_semantics_parameters"])?);
    expected.sort();
    let mut assumptions = string_array(&derive["assumptions"])?;
    assumptions.sort();
    ensure!(
        assumptions == expected,
        "The exact theorem uses unexpected axioms or semantic parameters"
    );
    let source = fs::read(session.root.join("proof/Exact.v"))?;
    let compiled = fs::read(session.root.join("proof/Exact.vo"))?;
    let manifest = json!({"schema": 1, "claim": CLAIM, "capture_identity": identity,
        "source_sha256": sha256(&source), "compiled_sha256": sha256(&compiled),
        "generator_sha256": sha256(include_bytes!("wasm_proof/check.py")),
        "pins_sha256": sha256(PINS.as_bytes()), "assumptions": assumptions});
    if let Some(retained) = &options.recheck {
        let saved: Value = read_json(&retained.join("proof/identity.json"))?;
        ensure!(
            saved["schema"] == 1
                && saved["claim"] == CLAIM
                && saved["capture_identity"] == identity
                && saved["generator_sha256"] == manifest["generator_sha256"]
                && saved["pins_sha256"] == manifest["pins_sha256"]
                && saved["assumptions"] == manifest["assumptions"],
            "The retained theorem identity differs"
        );
        ensure!(
            fs::read(retained.join("proof/Exact.v"))? == source,
            "The retained theorem differs from the canonical exact-module theorem"
        );
        let retained_compiled = fs::read(retained.join("proof/Exact.vo"))?;
        ensure!(
            saved["source_sha256"] == sha256(&source)
                && saved["compiled_sha256"] == sha256(&retained_compiled),
            "The retained source or compiled proof identity differs"
        );
        ensure!(
            retained_compiled == compiled,
            "The retained compiled proof differs from canonical recompilation"
        );
        write_bytes(session, "proof/Exact.vo", &retained_compiled)?;
    }
    session.write("proof/identity.json", &manifest)?;
    for index in 0..2 {
        let mut command = Command::new(root.join("bin/coqchk"));
        clean_proof_environment(&mut command);
        command
            .current_dir(session.root.join("proof"))
            .args(["-silent", "Exact"]);
        let process = session.run(&format!("wasm-fresh-kernel-{index}"), &mut command)?;
        if !process_passed(&process) {
            report.detail =
                "A fresh kernel did not accept the retained compiled theorem.".to_owned();
            return Ok(nonproof(&process));
        }
        report.kernel_runs += 1;
    }
    let mut command = Command::new(python);
    clean_proof_environment(&mut command);
    command
        .arg("-I")
        .arg(session.root.join("tooling/controls.py"))
        .arg("--evidence")
        .arg(session.root.join("proof"))
        .arg("--out")
        .arg(session.root.join("controls"))
        .arg("--tools")
        .arg(&root)
        .arg("--timeout-ms")
        .arg(options.common.timeout_ms.to_string());
    // Each control receives the same bound. The outer bound covers all controls.
    let timeout = session.timeout;
    session.timeout = timeout.saturating_mul(9);
    let result = session.run("wasm-invalid-controls", &mut command);
    session.timeout = timeout;
    let process = result?;
    if session.root.join("controls/controls.json").is_file() {
        let controls: Value = read_json(&session.root.join("controls/controls.json"))?;
        report.controls = controls["controls"]
            .as_array()
            .context("The controls are absent")?
            .clone();
    }
    let required = [
        "changed_byte",
        "changed_specification",
        "wrong_result",
        "changed_claim",
        "unexpected_axiom",
        "unsupported_instruction",
        "unsupported_simd",
        "incomplete_proof",
    ];
    let accepted = process_passed(&process)
        && report.controls.len() == required.len()
        && required.iter().all(|name| {
            report.controls.iter().any(|entry| {
                entry["name"] == *name && entry["changed"] == true && entry["rejected"] == true
            })
        });
    report.detail = if accepted {
        "Two fresh kernels accepted the exact-module theorem. Every required invalid control rejected. Four classical axioms and five opaque SIMD parameters remain explicit. SIMD instructions are unsupported."
    } else { "The theorem passed kernel replay, but a required invalid control did not reject." }.to_owned();
    Ok(if accepted {
        Outcome::Pass
    } else {
        Outcome::Unverified
    })
}

fn prepare(session: &mut Session, root: &Path, report: &mut Report) -> Result<Option<PathBuf>> {
    let root = root
        .canonicalize()
        .with_context(|| format!("The WasmCert closure is absent at {}", root.display()))?;
    ensure!(
        root.starts_with("/nix/store"),
        "The WasmCert closure is not in the Nix store"
    );
    write_bytes(
        session,
        "tooling/nix/wasm-proof.nix",
        include_bytes!("../../nix/wasm-proof.nix"),
    )?;
    write_bytes(
        session,
        "tooling/src/validation/wasm_proof/pins.json",
        PINS.as_bytes(),
    )?;
    let pins: Value = serde_json::from_str(PINS)?;
    let mut command = Command::new(tools::locate(None, "nix-store")?);
    command
        .args(["--print-fixed-path", "--recursive", "sha256"])
        .arg(
            pins["nixpkgs"]["nar_hash"]
                .as_str()
                .context("The Nix source hash is absent")?,
        )
        .arg("source");
    let process = session.run("wasm-pinned-source-path", &mut command)?;
    if !process_passed(&process) {
        report.outcome = Outcome::Unavailable;
        report.detail = "The pinned Nix source identity is unavailable.".to_owned();
        return Ok(None);
    }
    let nixpkgs = PathBuf::from(process.stdout.trim());
    if !nixpkgs.is_dir() {
        report.outcome = Outcome::Unavailable;
        report.detail =
            "The pinned Nix source is absent. The proof command does not download sources."
                .to_owned();
        return Ok(None);
    }
    let nix = tools::locate(None, "nix")?;
    let mut command = Command::new(&nix);
    command
        .args(["store", "verify", "--no-trust"])
        .arg(&nixpkgs);
    let process = session.run("wasm-authenticated-nix-source", &mut command)?;
    if !process_passed(&process) {
        report.outcome = nonproof(&process);
        report.detail = "The pinned Nix source did not pass content verification.".to_owned();
        return Ok(None);
    }
    let mut command = Command::new(tools::locate(None, "nix-instantiate")?);
    command
        .args(["--eval", "--strict", "--json", "--expr"])
        .arg(format!(
            "(import (builtins.toPath {}) {{nixpkgsSource = builtins.storePath {};}}).outPath",
            serde_json::to_string(&session.root.join("tooling/nix/wasm-proof.nix"))?,
            serde_json::to_string(&nixpkgs)?
        ))
        .args([
            "--option",
            "pure-eval",
            "false",
            "--option",
            "nix-path",
            "",
            "--option",
            "substitute",
            "false",
            "--option",
            "restrict-eval",
            "true",
        ])
        .arg("-I")
        .arg(session.root.join("tooling"))
        .arg("-I")
        .arg(&nixpkgs);
    let process = session.run("wasm-canonical-closure", &mut command)?;
    if !process_passed(&process) {
        report.outcome = Outcome::Unavailable;
        report.detail = "The canonical pinned Nix derivation is unavailable.".to_owned();
        return Ok(None);
    }
    let canonical: String = serde_json::from_str(&process.stdout)?;
    ensure!(
        Path::new(&canonical) == root,
        "The supplied WasmCert closure differs from the canonical Nix derivation"
    );
    let retained: Value = read_json(&root.join("share/compiler-lab/pins.json"))?;
    ensure!(
        retained == serde_json::from_str::<Value>(PINS)?,
        "The closure pins differ"
    );
    let mut command = Command::new(&nix);
    command
        .args(["store", "verify", "--recursive", "--no-trust"])
        .arg(&root);
    let process = session.run("wasm-authenticated-closure", &mut command)?;
    if !process_passed(&process) {
        report.outcome = nonproof(&process);
        report.detail = "The pinned Nix closure did not pass content verification.".to_owned();
        return Ok(None);
    }
    let mut command = Command::new(&nix);
    command
        .args(["path-info", "--recursive", "--json"])
        .arg(&root);
    let process = session.run("wasm-closure-identity", &mut command)?;
    if !process_passed(&process) {
        report.outcome = nonproof(&process);
        report.detail = "The pinned Nix closure identity is unavailable.".to_owned();
        return Ok(None);
    }
    let closure: Value = serde_json::from_str(&process.stdout)?;
    session.write("closure-identity.json", &closure)?;
    report.closure = Some(json!({"root": root, "nixpkgs_source": nixpkgs,
        "identity_sha256": sha256(process.stdout.as_bytes())}));
    Ok(Some(root))
}

fn nonproof(process: &crate::process::ProcessOutput) -> Outcome {
    match process.status {
        crate::process::ProcessStatus::Timeout => Outcome::Timeout,
        crate::process::ProcessStatus::StorageLimit => Outcome::StorageLimit,
        _ => Outcome::Unverified,
    }
}

fn clean_proof_environment(command: &mut Command) {
    for name in [
        "COQPATH",
        "ROCQPATH",
        "COQLIB",
        "ROCQLIB",
        "OCAMLPATH",
        "CAML_LD_LIBRARY_PATH",
    ] {
        command.env_remove(name);
    }
}

fn string_array(value: &Value) -> Result<Vec<String>> {
    value
        .as_array()
        .context("The assumption list is absent")?
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .context("An assumption is not a string")
        })
        .collect()
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path)
        .with_context(|| format!("The WASM proof evidence is absent at {}", path.display()))?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn write_bytes(session: &Session, relative: &str, bytes: &[u8]) -> Result<()> {
    let path = session.root.join(relative);
    fs::create_dir_all(path.parent().context("The output path has no parent")?)?;
    let mut output = session.budget.create_stdout(&path)?;
    output.write_all(bytes)?;
    output.flush()?;
    session.check_storage()
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar() -> Capture {
        let case: Case = serde_json::from_str(include_str!("wasm_proof/scalar.json")).unwrap();
        capture(&case, 256).unwrap()
    }

    #[test]
    fn capture_binds_exact_module_export_and_type() {
        let artifact = scalar();
        validate_capture(&artifact).unwrap();
        assert_eq!(
            artifact.module,
            crate::wasm::encode(&artifact.case).unwrap()
        );
        assert_eq!(artifact.module_sha256, sha256(&artifact.module));
        assert_eq!(artifact.export, "generated");
        assert_eq!(artifact.parameters, ["i64", "i64"]);
        assert_eq!(artifact.results, ["i64"]);
    }

    #[test]
    fn stale_module_claim_and_pins_reject() {
        let mut artifact = scalar();
        artifact.module[0] ^= 1;
        assert!(validate_capture(&artifact).is_err());
        artifact = scalar();
        artifact.claim.push('x');
        assert!(validate_capture(&artifact).is_err());
        artifact = scalar();
        artifact.pins_sha256.push('x');
        assert!(validate_capture(&artifact).is_err());
    }

    #[test]
    fn capture_identity_binds_case_and_bound() {
        let artifact = scalar();
        let identity = sha256(&serde_json::to_vec(&artifact).unwrap());
        let mut changed = scalar();
        changed.case.seed ^= 1;
        assert_ne!(identity, sha256(&serde_json::to_vec(&changed).unwrap()));
        changed = scalar();
        changed.max_steps += 1;
        assert_ne!(identity, sha256(&serde_json::to_vec(&changed).unwrap()));
    }

    #[test]
    fn case_schema_2_refuses_before_encoding() {
        let case =
            crate::case::generate_with_profile(1, 8, crate::case::GenerationProfile::ScalarV2);
        assert!(case.observes_every_step());
        assert_eq!(
            capture(&case, 256).unwrap_err().to_string(),
            UNSUPPORTED_SCHEMA_DETAIL
        );
        let mut artifact = scalar();
        artifact.case = case;
        assert_eq!(
            validate_capture(&artifact).unwrap_err().to_string(),
            UNSUPPORTED_SCHEMA_DETAIL
        );
    }

    /// The inventory names every generated switch seed and its verdict.
    #[test]
    fn the_generated_seed_inventory_matches_its_admission() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/validation/wasm_proof");
        let inventory: Value = read_json(&root.join("inventory.json")).unwrap();
        let seeds = inventory["generated"].as_array().unwrap();
        assert_eq!(seeds.len(), 24, "The sweep covers every fixed shape");
        let mut admitted = Vec::new();
        for entry in seeds {
            let seed = entry["seed"].as_u64().unwrap();
            let case = crate::case::generate_switch(seed);
            let refused = unsupported_case_detail(&case).is_some();
            match entry["outcome"].as_str().unwrap() {
                "pass" => {
                    assert!(!refused, "seed {seed} must stay admitted");
                    admitted.push(seed);
                }
                "unsupported" => assert!(refused, "seed {seed} must stay refused"),
                other => panic!("seed {seed} names an unknown outcome {other}"),
            }
        }
        assert_eq!(admitted, [21, 22]);
    }

    /// The inventory names every case fixture and its admission verdict.
    #[test]
    fn the_fixture_inventory_matches_its_admission() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/validation/wasm_proof");
        let inventory: Value = read_json(&root.join("inventory.json")).unwrap();
        let mut listed = Vec::new();
        for entry in inventory["cases"].as_array().unwrap() {
            let name = entry["fixture"].as_str().unwrap();
            let outcome = entry["outcome"].as_str().unwrap();
            let case: Case = read_json(&root.join(name)).unwrap();
            let refused = case.validate().is_err() || unsupported_case_detail(&case).is_some();
            match outcome {
                "pass" => assert!(!refused, "{name} must stay admitted"),
                "unsupported" => {
                    assert!(refused, "{name} must stay refused");
                    let expected = match entry["reason"].as_str().unwrap() {
                        "case" => Some(UNSUPPORTED_CASE_DETAIL),
                        "loop" => Some(UNSUPPORTED_LOOP_DETAIL),
                        "span" => Some(UNSUPPORTED_SWITCH_DETAIL),
                        "split" => Some(UNSUPPORTED_SPLIT_DETAIL),
                        "invalid" => {
                            assert!(case.validate().is_err(), "{name} stays invalid");
                            None
                        }
                        other => panic!("{name} names an unknown reason {other}"),
                    };
                    if let Some(expected) = expected {
                        assert_eq!(
                            unsupported_case_detail(&case),
                            Some(expected),
                            "{name} must keep its refusal cause"
                        );
                    }
                }
                other => panic!("{name} names an unknown outcome {other}"),
            }
            listed.push(name.to_owned());
        }
        for entry in fs::read_dir(&root).unwrap() {
            let path = entry.unwrap().path();
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            if !name.ends_with(".json")
                || matches!(name, "assessment.json" | "pins.json" | "inventory.json")
            {
                continue;
            }
            assert!(
                listed.iter().any(|entry| entry == name),
                "{name} is absent from the inventory"
            );
        }
    }

    /// Every retained fixture parses and validates, apart from the repeated-label case.
    #[test]
    fn every_retained_fixture_parses_and_validates() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/validation/wasm_proof");
        let mut checked = 0;
        for entry in fs::read_dir(&root).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|value| value.to_str()) != Some("json") {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            if matches!(name, "assessment.json" | "pins.json" | "inventory.json") {
                let _: Value = read_json(&path).unwrap();
                continue;
            }
            let case: Case = read_json(&path)
                .unwrap_or_else(|error| panic!("{} does not parse: {error}", path.display()));
            if name == "switch-duplicate.json" {
                assert!(case.validate().is_err(), "The repeated label stays invalid");
                continue;
            }
            case.validate()
                .unwrap_or_else(|error| panic!("{} does not validate: {error}", path.display()));
            checked += 1;
        }
        assert!(checked >= 20, "The fixture directory keeps its cases");
    }
}
