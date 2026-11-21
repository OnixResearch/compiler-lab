//! Bind one checked Verus function to rustc object bytes and fresh HOL proofs.

mod object;
mod source;

use super::{CommonOptions, Outcome, Session, assembly_proof, process_passed, tools};
use crate::case::Case;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use source::{Sources, Variant};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const VERUS_VERSION: &str = "0.2026.10.18.7d82994";
const VERUS_COMMIT: &str = "7d829946231d6413a398f6e4160cdfe951261dad";
const CLAIM: &str = "verus-source-rustc-object-hol-lab-eval-v2";

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Pinned HOL setup from nix/setup-assembly-proof.py.
    #[arg(long)]
    pub proofs_root: PathBuf,
    /// Pinned Verus package from nix/setup-terrane.py.
    #[arg(long, required_unless_present = "recheck")]
    pub verus_root: Option<PathBuf>,
    /// Rust compiler. The default uses PATH.
    #[arg(long)]
    pub rustc: Option<PathBuf>,
    /// Case JSON. The default uses the XOR parity fixture.
    #[arg(long, conflicts_with = "recheck")]
    pub case: Option<PathBuf>,
    /// Replay saved source bindings and HOL proofs without rustc or Verus.
    #[arg(long)]
    pub recheck: Option<PathBuf>,
    #[arg(long, default_value_t = 4096, value_parser = clap::value_parser!(u64).range(1..=1000000))]
    pub max_steps: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    schema: u32,
    claim: String,
    case: Case,
    sources: Sources,
    target: String,
    compiler: String,
    max_steps: u64,
    files_sha256: BTreeMap<String, String>,
    verus: Value,
    hol: Value,
    controls: Vec<Value>,
    tools: Value,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let work = match &options.recheck {
        Some(root) => replay(&mut session, &options, root),
        None => capture(&mut session, &options),
    };
    let (passed, detail, evidence, outcome) = match work {
        Ok(value) => (
            true,
            "The Verus postcondition and the HOL artifact proofs hold for this fixture.".to_owned(),
            value,
            Outcome::Pass,
        ),
        Err(error) => (
            false,
            super::sentence(format!("{error:#}")),
            Value::Null,
            Outcome::from_error(&error),
        ),
    };
    session.finish(&json!({
        "schema": 1, "claim": CLAIM,
        "outcome": outcome,
        "detail": detail, "evidence": evidence,
        "semantics_link": "reviewed-not-proved",
        "proved": "Verus proves the source postcondition and the stored specification samples. HOL independently proves the exact object bytes against fixed lab_eval. The XOR fixture also has a HOL source-property theorem and an artifact composition theorem.",
        "reviewed": "The source map removes ghost-only declarations and the named return binder. It preserves every executable byte of source. Stored input checks connect the two specification texts. No universal cross-prover equivalence theorem exists.",
        "non_claims": ["rustc correctness", "Verus soundness", "Vermilion checking", "a universal Verus-to-HOL bridge"],
    }), passed)
}

fn capture(session: &mut Session, options: &Options) -> Result<Value> {
    let case: Case = match &options.case {
        Some(path) => serde_json::from_slice(
            &limited_read(path, 1024 * 1024)
                .with_context(|| format!("Read the Verus case at {}", path.display()))?,
        )
        .with_context(|| format!("Decode the Verus case at {}", path.display()))?,
        None => serde_json::from_str(include_str!("verus_artifact/xor.json"))?,
    };
    case.validate()?;
    let sources = source::emit(&case, Variant::Original)?;
    retain_sources(session, "source", &sources)?;
    session.write("case.json", &case)?;
    if let Some(contract) = &sources.contract {
        session.write("contract.json", contract)?;
    }
    let verus_root_path = options
        .verus_root
        .as_ref()
        .context("The Verus root is absent")?;
    let verus_root = verus_root_path.canonicalize().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            crate::process::AbsentInput {
                subject: "The Verus root".to_owned(),
                path: verus_root_path.display().to_string(),
            }
            .into()
        } else {
            anyhow::Error::new(error).context(format!(
                "The Verus root is unreadable at {}",
                verus_root_path.display()
            ))
        }
    })?;
    let (verus_program, verus_identity) = verus_identity(&verus_root)?;
    let rustc = std::path::absolute(tools::locate(options.rustc.as_deref(), "rustc")?)?;
    let output = session.run(
        "verus-artifact-rustc-version",
        Command::new(&rustc).arg("-vV"),
    )?;
    ensure!(
        process_passed(&output),
        "The Rust compiler {} identity command failed: {}",
        rustc.display(),
        first_stderr_line(&output.stderr)
    );
    let compiler = output.stdout;
    let target = compiler
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .context("The Rust compiler host is absent")?
        .to_owned();
    require_aarch64(&target, &rustc)?;
    let sysroot = session.run(
        "verus-artifact-rustc-sysroot",
        Command::new(&rustc).args(["--print", "sysroot"]),
    )?;
    ensure!(
        process_passed(&sysroot),
        "The Rust compiler {} sysroot command failed: {}",
        rustc.display(),
        first_stderr_line(&sysroot.stderr)
    );
    let compiler_binary = Path::new(sysroot.stdout.trim()).join("bin/rustc");
    let tool_identity = json!({"verus": verus_identity, "rustc": rustc,
        "rustc_driver_sha256": digest_file(&rustc)?, "compiler_binary": compiler_binary,
        "compiler_sha256": digest_file(&compiler_binary)?, "rustc_version": compiler});
    session.write("tools.json", &tool_identity)?;
    let verus = verify(session, &verus_program, "source", true)?;
    ensure!(
        verus_passed(&verus),
        "Verus did not prove the source function and input checks"
    );
    check_samples(&case, &sources)?;
    let (artifact, object_report) = compile(session, &rustc, &target, &compiler, "source")?;
    session.write("object-capture.json", &object_report)?;
    let contract = sources
        .contract
        .as_ref()
        .map(|_| session.root.join("contract.json"));
    let hol = assembly_proof::check_external(
        session,
        &options.proofs_root,
        &case,
        artifact,
        options.max_steps,
        "hol",
        assembly_proof::ExternalOptions {
            contract: contract.as_deref(),
            supplement: None,
        },
    )?;
    session.write("hol-result.json", &hol)?;
    ensure!(
        hol_passed(&hol),
        "HOL did not admit the captured object bytes"
    );
    let mut controls = Vec::new();
    let rejected = source::emit(&case, Variant::RejectedSource)?;
    retain_sources(session, "controls/rejected-source", &rejected)?;
    let rejected_verus = verify(session, &verus_program, "controls/rejected-source", false)?;
    let rejected_source = !verus_passed(&rejected_verus)
        && rejected_verus["verification-results"]["errors"]
            .as_u64()
            .unwrap_or(0)
            > 0;
    controls.push(json!({"name": "verus-rejected-source", "rejected": rejected_source, "verus": rejected_verus}));
    let wrong = source::emit(&case, Variant::DifferentSource)?;
    retain_sources(session, "controls/different-source", &wrong)?;
    let (wrong_artifact, wrong_object) = compile(
        session,
        &rustc,
        &target,
        &compiler,
        "controls/different-source",
    )?;
    let (original, _) = object::capture(
        &limited_read(&session.root.join("source/probe.o"), 16 * 1024 * 1024)?,
        &target,
        &compiler,
    )?;
    ensure!(
        wrong_artifact.bytes != original.bytes,
        "The different-source control has the original bytes"
    );
    session.write(
        "controls/different-source/object-capture.json",
        &wrong_object,
    )?;
    let wrong_hol = assembly_proof::check_external(
        session,
        &options.proofs_root,
        &case,
        wrong_artifact,
        options.max_steps,
        "controls/different-source/hol",
        assembly_proof::ExternalOptions::default(),
    )?;
    let wrong_bytes_rejected = hol_rejected(&wrong_hol);
    controls.push(json!({"name": "bytes-from-different-source", "rejected": wrong_bytes_rejected, "hol": wrong_hol}));
    let different = source::emit(&case, Variant::DifferentSpecification)?;
    retain_sources(session, "controls/different-specification", &different)?;
    let different_verus = verify(
        session,
        &verus_program,
        "controls/different-specification",
        true,
    )?;
    let sample_rejection = check_samples(&case, &different)
        .err()
        .map(|error| format!("{error:#}"));
    controls.push(
        json!({"name": "verus-specification-disagrees-with-lab-eval",
        "rejected": verus_passed(&different_verus) && sample_rejection.is_some(),
        "verus": different_verus, "verus_specification_samples": different.specification_samples,
        "lab_eval_samples": case.expected(), "admitted": false,
        "reason": sample_rejection}),
    );
    session.write("controls.json", &controls)?;
    ensure!(
        controls.iter().all(|control| control["rejected"] == true),
        "A required control was not rejected"
    );
    ensure!(
        limited_read(&session.root.join("source/probe.verus.rs"), 4 * 1024 * 1024)?
            == sources.verus.as_bytes(),
        "The verified source changed after its proof"
    );
    ensure!(
        limited_read(&session.root.join("source/probe.rs"), 4 * 1024 * 1024)?
            == sources.rust.as_bytes(),
        "The executable source changed after object capture"
    );
    let final_object = limited_read(&session.root.join("source/probe.o"), 16 * 1024 * 1024)?;
    let (final_artifact, _) = object::capture(&final_object, &target, &compiler)?;
    let final_hol: Value = serde_json::from_slice(&limited_read(
        &session.root.join("hol/bundle.json"),
        16 * 1024 * 1024,
    )?)?;
    ensure!(
        final_hol["artifact"] == serde_json::to_value(&final_artifact)?,
        "The object changed after its HOL proof"
    );
    let files_sha256 = retained_files(&sources)
        .into_iter()
        .map(|name| Ok((name.clone(), digest_file(&session.root.join(name))?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let bundle = Bundle {
        schema: 2,
        claim: CLAIM.into(),
        case,
        sources,
        target,
        compiler,
        max_steps: options.max_steps,
        files_sha256,
        verus,
        hol,
        controls,
        tools: tool_identity,
    };
    session.write("bundle.json", &bundle)?;
    Ok(
        json!({"bundle_sha256": digest_file(&session.root.join("bundle.json"))?,
        "hol_identity": bundle.hol["identity"], "controls": bundle.controls,
        "source_sha256": bundle.files_sha256["source/probe.verus.rs"],
        "erased_source_sha256": bundle.files_sha256["source/probe.rs"],
        "object_sha256": bundle.files_sha256["source/probe.o"],
        "function_bytes_sha256": bundle.files_sha256["hol/artifact.bin"], "tools": bundle.tools}),
    )
}

fn replay(session: &mut Session, options: &Options, root: &Path) -> Result<Value> {
    let original_bytes = limited_read(&root.join("bundle.json"), 16 * 1024 * 1024)?;
    let bundle: Bundle = serde_json::from_slice(&original_bytes)?;
    ensure!(
        bundle.schema == 2 && bundle.claim == CLAIM,
        "The saved claim differs"
    );
    bundle.case.validate()?;
    let canonical = source::emit(&bundle.case, Variant::Original)?;
    ensure!(
        serde_json::to_vec(&canonical)? == serde_json::to_vec(&bundle.sources)?,
        "The saved source is not canonical"
    );
    source::check_correspondence(&bundle.sources)?;
    ensure!(
        bundle.sources.specification_samples == bundle.case.expected(),
        "The saved specification sample paths differ"
    );
    ensure!(
        verus_passed(&bundle.verus) && hol_passed(&bundle.hol),
        "The original proof results are not accepted"
    );
    ensure!(
        bundle.controls.len() == 3
            && bundle
                .controls
                .iter()
                .all(|control| control["rejected"] == true),
        "The saved controls are incomplete"
    );
    let expected = retained_files(&bundle.sources);
    ensure!(
        bundle.files_sha256.len() == expected.len(),
        "The retained file set differs"
    );
    for name in expected {
        let hash = bundle
            .files_sha256
            .get(&name)
            .context("A retained file identity is absent")?;
        ensure!(
            &digest_file(&root.join(&name))? == hash,
            "A retained file identity differs: {name}"
        );
    }
    ensure!(
        limited_read(&root.join("source/probe.verus.rs"), 4 * 1024 * 1024)?
            == canonical.verus.as_bytes(),
        "The retained Verus source differs"
    );
    ensure!(
        limited_read(&root.join("source/probe.rs"), 4 * 1024 * 1024)? == canonical.rust.as_bytes(),
        "The retained Rust source differs"
    );
    if let Some(contract) = &canonical.contract {
        let retained: crate::case_contract::Contract =
            serde_json::from_slice(&limited_read(&root.join("contract.json"), 1024 * 1024)?)?;
        ensure!(
            &retained == contract,
            "The retained source property differs"
        );
    }
    let object_bytes = limited_read(&root.join("source/probe.o"), 16 * 1024 * 1024)?;
    let (artifact, _) = object::capture(&object_bytes, &bundle.target, &bundle.compiler)?;
    let hol_bundle: Value = serde_json::from_slice(&limited_read(
        &root.join("hol/bundle.json"),
        16 * 1024 * 1024,
    )?)?;
    ensure!(
        hol_bundle["artifact"] == serde_json::to_value(&artifact)?,
        "The original HOL bytes differ from the object"
    );
    ensure!(
        hol_bundle["case"] == serde_json::to_value(&bundle.case)?,
        "The original HOL case differs"
    );
    let expected_contract = serde_json::to_value(&canonical.contract)?;
    ensure!(
        hol_bundle["contract"] == expected_contract,
        "The original HOL source property differs"
    );
    for (name, value) in [
        ("source/verus.json", &bundle.verus),
        ("hol-result.json", &bundle.hol),
        ("tools.json", &bundle.tools),
        ("controls.json", &serde_json::to_value(&bundle.controls)?),
    ] {
        let retained: Value =
            serde_json::from_slice(&limited_read(&root.join(name), 16 * 1024 * 1024)?)?;
        ensure!(
            &retained == value,
            "A retained result differs from its bundle: {name}"
        );
    }
    let control_variants = [
        ("controls/rejected-source", Variant::RejectedSource),
        ("controls/different-source", Variant::DifferentSource),
        (
            "controls/different-specification",
            Variant::DifferentSpecification,
        ),
    ];
    for (directory, variant) in control_variants {
        let control = source::emit(&bundle.case, variant)?;
        ensure!(
            limited_read(
                &root.join(directory).join("probe.verus.rs"),
                4 * 1024 * 1024
            )? == control.verus.as_bytes(),
            "A retained control source differs"
        );
        ensure!(
            limited_read(&root.join(directory).join("probe.rs"), 4 * 1024 * 1024)?
                == control.rust.as_bytes(),
            "A retained control executable source differs"
        );
    }
    ensure!(
        bundle.controls[0]["name"] == "verus-rejected-source"
            && bundle.controls[0]["verus"]["verification-results"]["errors"]
                .as_u64()
                .unwrap_or(0)
                > 0,
        "The retained Verus rejection is absent"
    );
    ensure!(
        bundle.controls[1]["name"] == "bytes-from-different-source"
            && hol_rejected(&bundle.controls[1]["hol"]),
        "The retained wrong-byte rejection is absent"
    );
    ensure!(
        bundle.controls[2]["name"] == "verus-specification-disagrees-with-lab-eval"
            && verus_passed(&bundle.controls[2]["verus"])
            && bundle.controls[2]["verus_specification_samples"]
                != serde_json::to_value(bundle.case.expected())?,
        "The retained specification disagreement is absent"
    );
    session.write("original-evidence.json", &json!({"root": root, "bundle_sha256": digest(&original_bytes),
        "files_sha256": bundle.files_sha256, "original_verus": bundle.verus, "original_hol": bundle.hol}))?;
    let hol = assembly_proof::recheck_external(
        session,
        &options.proofs_root,
        &root.join("hol"),
        "recheck/hol",
    )?;
    ensure!(
        hol_passed(&hol),
        "The fresh offline HOL replay did not pass"
    );
    let wrong_hol = assembly_proof::recheck_external(
        session,
        &options.proofs_root,
        &root.join("controls/different-source/hol"),
        "recheck/different-source-hol",
    )?;
    ensure!(
        hol_rejected(&wrong_hol),
        "The fresh HOL replay did not reject the wrong-source bytes"
    );
    Ok(
        json!({"original_bundle_sha256": digest(&original_bytes), "hol": hol,
        "verus_reexecuted": false, "rustc_reexecuted": false,
        "original_evidence_preserved": true, "semantics_link": "reviewed-not-proved"}),
    )
}

fn retained_files(sources: &Sources) -> Vec<String> {
    let mut names: Vec<String> = [
        "case.json",
        "source/probe.verus.rs",
        "source/probe.rs",
        "source/correspondence.json",
        "source/verus.json",
        "source/probe.o",
        "object-capture.json",
        "hol-result.json",
        "tools.json",
        "controls.json",
        "controls/different-source/probe.o",
        "controls/different-source/object-capture.json",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    for directory in ["hol", "controls/different-source/hol"] {
        for name in [
            "bundle.json",
            "artifact.bin",
            "case-specification.txt",
            "certificate.ml",
            "lab_eval.ml",
            "case-term.txt",
            "recursive-specification.txt",
            "unrolled-definitions.ml",
            "contract.json",
            "supplement.json",
            "proof-identity.json",
        ] {
            names.push(format!("{directory}/{name}"));
        }
    }
    for directory in [
        "controls/rejected-source",
        "controls/different-source",
        "controls/different-specification",
    ] {
        for name in ["probe.verus.rs", "probe.rs", "correspondence.json"] {
            names.push(format!("{directory}/{name}"));
        }
        if directory != "controls/different-source" {
            names.push(format!("{directory}/verus.json"));
        }
    }
    if sources.contract.is_some() {
        names.push("contract.json".into());
    }
    names
}

fn retain_sources(session: &Session, directory: &str, sources: &Sources) -> Result<()> {
    write_bytes(
        session,
        &format!("{directory}/probe.verus.rs"),
        sources.verus.as_bytes(),
    )?;
    write_bytes(
        session,
        &format!("{directory}/probe.rs"),
        sources.rust.as_bytes(),
    )?;
    session.write(&format!("{directory}/correspondence.json"), &json!({
        "schema": 1, "spans": sources.correspondence,
        "verus_sha256": digest(sources.verus.as_bytes()), "rust_sha256": digest(sources.rust.as_bytes()),
        "rule": "Copy the three mapped byte spans. Insert the Rust crate attribute and the u64 return type. Erase the specification, postconditions, sample proofs, and proof block. Canonical regeneration authenticates all unmapped text."}))
}

fn compile(
    session: &mut Session,
    rustc: &Path,
    target: &str,
    compiler: &str,
    directory: &str,
) -> Result<(crate::engine::NativeArtifact, Value)> {
    let root = session.root.join(directory);
    let output = session.run(
        "verus-artifact-rustc-object",
        Command::new(rustc)
            .arg(root.join("probe.rs"))
            .args(object::FLAGS)
            .arg("--target")
            .arg(target)
            .arg("-o")
            .arg(root.join("probe.o")),
    )?;
    ensure!(
        process_passed(&output),
        "rustc did not produce the case object"
    );
    session.check_storage()?;
    object::capture(
        &limited_read(&root.join("probe.o"), 16 * 1024 * 1024)?,
        target,
        compiler,
    )
}

/// The compiler that signs the object must target AArch64.
fn require_aarch64(target: &str, rustc: &Path) -> Result<()> {
    ensure!(
        target.starts_with("aarch64-"),
        "The Rust compiler {} targets {target}, and an aarch64- target is needed",
        rustc.display()
    );
    Ok(())
}

/// The first non-empty stderr line, so a refusal can quote it.
fn first_stderr_line(stderr: &str) -> &str {
    stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no output")
}

fn verify(
    session: &mut Session,
    verus: &Path,
    directory: &str,
    expect_success: bool,
) -> Result<Value> {
    let output = session.run(
        "verus-artifact-proof",
        Command::new(verus)
            .arg(session.root.join(directory).join("probe.verus.rs"))
            .args([
                "--crate-type=lib",
                "--crate-name=compiler_lab_verus_artifact",
                "--edition=2024",
                "--no-cheating",
                "--output-json",
            ]),
    )?;
    let value: Value = serde_json::from_str(&output.stdout)
        .context("Verus did not return its proof result JSON")?;
    session.write(&format!("{directory}/verus.json"), &value)?;
    ensure!(
        value["verus"]["version"] == VERUS_VERSION && value["verus"]["commit"] == VERUS_COMMIT,
        "The Verus proof result has a different tool identity"
    );
    if expect_success {
        ensure!(
            process_passed(&output) && verus_passed(&value),
            "Verus rejected the source proof"
        );
    } else {
        ensure!(
            !process_passed(&output),
            "Verus accepted the rejected-source control"
        );
    }
    Ok(value)
}

fn verus_passed(value: &Value) -> bool {
    let result = &value["verification-results"];
    result["success"] == true
        && result["errors"] == 0
        && result["encountered-error"] == false
        && result["is-verifying-entire-crate"] == true
        && result["verified"].as_u64().unwrap_or(0) >= 2
        && value["verus"]["version"] == VERUS_VERSION
        && value["verus"]["commit"] == VERUS_COMMIT
        && value["func-details"].as_object().is_some_and(|functions| {
            functions
                .keys()
                .any(|name| name.ends_with("::compiler_lab_probe"))
                && functions.keys().any(|name| name.ends_with("::lab_samples"))
        })
}

fn check_samples(case: &Case, sources: &Sources) -> Result<()> {
    ensure!(
        sources.specification_samples == case.expected(),
        "The Verus specification values differ from the fixed lab_eval sample path"
    );
    Ok(())
}

fn hol_passed(value: &Value) -> bool {
    value["outcome"] == "pass"
        && value["kernel_runs"] == 2
        && value["controls"].as_array().is_some_and(|controls| {
            !controls.is_empty() && controls.iter().all(|control| control["rejected"] == true)
        })
}

fn hol_rejected(value: &Value) -> bool {
    value["outcome"] == "unverified"
        && value["detail"] == "The kernel proof did not close every goal."
        && value["kernel_runs"].as_u64().unwrap_or(0) > 0
}

fn verus_identity(root: &Path) -> Result<(PathBuf, Value)> {
    let lib = root.join("libexec/verus");
    let metadata: Value =
        serde_json::from_slice(&limited_read(&lib.join("version.json"), 64 * 1024)?)?;
    ensure!(
        metadata["verus"]["version"] == VERUS_VERSION
            && metadata["verus"]["commit"] == VERUS_COMMIT,
        "The Verus package identity differs from the Terrane pin"
    );
    let program = root.join("bin/terrane-verus");
    ensure!(program.is_file(), "The pinned Verus wrapper is absent");
    let mut hashes = BTreeMap::new();
    for name in [
        "rust_verify",
        "z3",
        "libvstd.rlib",
        "vstd.vir",
        "libverus_builtin.rlib",
    ] {
        hashes.insert(name, digest_file(&lib.join(name))?);
    }
    for name in if cfg!(target_os = "macos") {
        [
            "libverus_builtin_macros.dylib",
            "libverus_state_machines_macros.dylib",
        ]
    } else {
        [
            "libverus_builtin_macros.so",
            "libverus_state_machines_macros.so",
        ]
    } {
        hashes.insert(name, digest_file(&lib.join(name))?);
    }
    Ok((
        program.clone(),
        json!({"root": root, "version": VERUS_VERSION, "commit": VERUS_COMMIT,
        "metadata": metadata, "wrapper_sha256": digest_file(&program)?, "artifacts_sha256": hashes}),
    ))
}

fn write_bytes(session: &Session, relative: &str, bytes: &[u8]) -> Result<()> {
    let path = session.root.join(relative);
    fs::create_dir_all(path.parent().context("The output parent is absent")?)?;
    let mut file = session.budget.create_stdout(&path)?;
    file.write_all(bytes)?;
    file.flush()?;
    session.check_storage()
}

fn limited_read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            crate::process::AbsentInput {
                subject: "The retained file".to_owned(),
                path: path.display().to_string(),
            }
            .into()
        } else {
            anyhow::Error::new(error).context(format!(
                "The retained file is unreadable at {}",
                path.display()
            ))
        }
    })?;
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() <= limit,
        "The retained file is not a bounded regular file at {}",
        path.display()
    );
    fs::read(path).with_context(|| format!("Cannot read the retained file {}", path.display()))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn digest_file(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A foreign target names the compiler and the target.
    #[test]
    fn a_foreign_target_names_its_value() {
        let error =
            require_aarch64("x86_64-unknown-linux-gnu", Path::new("/usr/bin/rustc")).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The Rust compiler /usr/bin/rustc targets x86_64-unknown-linux-gnu, and an aarch64- target is needed"
        );
        require_aarch64("aarch64-apple-darwin", Path::new("/usr/bin/rustc"))
            .expect("An AArch64 target passes");
        assert_eq!(
            first_stderr_line("\n\terror: nightly refused\n"),
            "error: nightly refused"
        );
        assert_eq!(first_stderr_line("  \n"), "no output");
    }

    use super::*;
    #[test]
    fn process_zero_or_a_hash_is_not_hol_acceptance() {
        assert!(!hol_passed(
            &json!({"outcome": "pass", "kernel_runs": 0, "identity": "abc"})
        ));
        assert!(!hol_passed(
            &json!({"outcome": "pass", "kernel_runs": 2, "controls": []})
        ));
    }
    #[test]
    fn verifier_success_requires_the_actual_probe_and_sample_proofs() {
        assert!(!verus_passed(
            &json!({"verification-results": {"success": true, "verified": 0}})
        ));
    }
    #[test]
    fn wrong_bytes_need_an_actual_unclosed_kernel_goal() {
        assert!(hol_rejected(&json!({
            "outcome": "unverified", "kernel_runs": 1,
            "detail": "The kernel proof did not close every goal."
        })));
        for detail in [
            "The kernel process evidence is truncated.",
            "The established decoder did not provide an execution rule.",
            "The kernel proof reached its machine execution search bound.",
        ] {
            assert!(!hol_rejected(&json!({
                "outcome": "unverified", "kernel_runs": 1, "detail": detail
            })));
        }
        assert!(!hol_rejected(&json!({
            "outcome": "unverified", "kernel_runs": 0,
            "detail": "The kernel proof did not close every goal."
        })));
    }
}
