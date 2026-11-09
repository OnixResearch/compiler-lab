//! Opt-in statement equivalence evidence. Repair acceptance stays unchanged.

mod corpus;
mod protocol;

use super::{CommonOptions, Outcome, Session, hash_file, repair_checker::Sandbox};
use crate::process::ProcessStatus;
use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const MANIFEST: &str = include_str!("../../tests/fixtures/statement-audit/manifest.json");
const CORPUS: &str = include_str!("../../tests/fixtures/statement-audit/corpus.json");
const DRIVER: &str = include_str!("statement_audit/Audit.lean");
const PATCH: &str = include_str!("statement_audit/full-proof.json");
const REVISION: &str = "f92767000e14d11744580946980cf874324f5d19";
const MATHLIB: &str = "0c154d67103f74be3a0f2c509f72ccbf5be9f2a7";
const LEAN: &str = "leanprover/lean4:v4.30.0-rc1";

#[derive(Debug, Clone, Copy, ValueEnum, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fragment {
    Fixtures,
    RepairCorpus,
}

#[derive(Debug, Clone, Args, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[arg(long, default_value = ".tools/semanteq")]
    pub semanteq_root: PathBuf,
    #[arg(long, value_enum, default_value = "fixtures")]
    pub fragment: Fragment,
    #[arg(long)]
    pub case: Vec<String>,
    /// Audit two supplied proof expressions against one frozen fixture.
    #[arg(long)]
    pub proofs: Option<PathBuf>,
    /// Select a generated Lean 4.33 case. This profile reports incompatibility.
    #[arg(long, requires = "original_source")]
    pub generated_case: Option<PathBuf>,
    #[arg(long, requires = "generated_case")]
    pub original_source: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    profile: String,
    lean: String,
    semanteq: String,
    mathlib: String,
    imports: Vec<String>,
    review: Value,
    cases: Vec<Fixture>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    id: String,
    expected: String,
    reference: String,
    candidate: String,
    #[serde(default)]
    proofs: Option<[String; 2]>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Supplied {
    schema: u32,
    case: String,
    fixture_blake3: String,
    proofs: [String; 2],
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Setup {
    schema: u32,
    semanteq: String,
    mathlib: String,
    lean_toolchain: String,
    source: PathBuf,
    lean: PathBuf,
    lake: PathBuf,
    lean_path: String,
    lean_version: String,
    patch_sha256: String,
    files: Vec<SetupFile>,
    licenses: Value,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SetupFile {
    path: PathBuf,
    sha256: String,
}

#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum AuditOutcome {
    RestrictedEquivalence,
    Refusal,
    Inconclusive,
    Unsupported,
    Unavailable,
    Timeout,
    StorageLimit,
    HarnessError,
    CheckerDisagreement,
}

#[derive(Serialize)]
struct CaseResult {
    id: String,
    proof_status: &'static str,
    statement_audit: AuditOutcome,
    expected_control: String,
    control_satisfied: bool,
    fixture_blake3: String,
    input_blake3: Option<String>,
    evidence: Option<String>,
    evidence_blake3: Option<String>,
    reason: Option<String>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("statement-audit-options.json", &options)?;
    session.write(
        "frozen-manifest.json",
        &serde_json::from_str::<Value>(MANIFEST)?,
    )?;
    session.write(
        "frozen-corpus.json",
        &serde_json::from_str::<Value>(CORPUS)?,
    )?;
    session.write(
        "reference-reviews.json",
        &serde_json::from_str::<Value>(include_str!(
            "../../tests/fixtures/statement-audit/reviews.json"
        ))?,
    )?;
    session.write(
        "semantic-sources.json",
        &json!({
            "integer": include_str!("../integer.rs"),
            "evaluator": include_str!("../evaluator.rs"),
            "case": include_str!("../case.rs"),
            "corpus_reference": include_str!("../../tests/fixtures/statement-audit/ArgFree.lean")
        }),
    )?;
    let result = campaign(&mut session, &options);
    match result {
        Ok(results) => {
            let audit_passed = !results.is_empty()
                && results
                    .iter()
                    .all(|result| result.statement_audit == AuditOutcome::RestrictedEquivalence);
            let controls_passed =
                !results.is_empty() && results.iter().all(|result| result.control_satisfied);
            session.finish(&json!({
                "schema": 1, "kind": "statement_audit", "mode": "shadow",
                "proof_status": "not_evaluated", "repair_acceptance_changed": false,
                "independent_translation_validation": false,
                "configuration": protocol::configuration(), "cases": results,
                "audit_passed": audit_passed, "controls_passed": controls_passed,
                "manifest_blake3": digest(MANIFEST.as_bytes()),
                "corpus_blake3": digest(CORPUS.as_bytes()),
                "reference_reviews_blake3": hash_file(&session.root.join("reference-reviews.json"))?,
                "trust_boundary": "Equivalence concerns a frozen formal reference. It does not prove source intent or machine code."
            }), audit_passed)
        }
        Err(error) => {
            let outcome = match Outcome::from_error(&error) {
                Outcome::Unavailable => AuditOutcome::Unavailable,
                Outcome::Timeout => AuditOutcome::Timeout,
                Outcome::StorageLimit => AuditOutcome::StorageLimit,
                _ => AuditOutcome::HarnessError,
            };
            session.finish(
                &json!({"schema":1,"kind":"statement_audit", "mode":"shadow",
                "proof_status":"not_evaluated", "statement_audit":outcome,
                "repair_acceptance_changed":false,"error":format!("{error:#}")}),
                false,
            )
        }
    }
}

fn campaign(session: &mut Session, options: &Options) -> Result<Vec<CaseResult>> {
    if matches!(options.fragment, Fragment::RepairCorpus) || options.generated_case.is_some() {
        if let Some(root) = &options.generated_case {
            let original = options
                .original_source
                .as_ref()
                .context("A generated audit needs the frozen original source")?;
            corpus::retain(session, root, original, CORPUS)?;
        }
        return Ok(vec![CaseResult {
            id: "repair-corpus-lean-4.33".into(), proof_status: "not_evaluated",
            statement_audit: AuditOutcome::Unsupported, expected_control: "unsupported".into(),
            control_satisfied: true, fixture_blake3: digest(CORPUS.as_bytes()),
            input_blake3: None, evidence: Some("frozen-corpus.json".into()),
            evidence_blake3: Some(hash_file(&session.root.join("frozen-corpus.json"))?),
            reason: Some("Lean 4.33 obligations need an auditor port and fresh checker-environment validation. Lean 4.30 re-elaboration does not preserve identity.".into()),
        }]);
    }
    let manifest: Manifest = serde_json::from_str(MANIFEST)?;
    ensure!(
        manifest.schema == 1 && manifest.profile == "isolated-shadow-v1",
        "Unsupported frozen manifest"
    );
    ensure!(
        manifest.lean == LEAN && manifest.semanteq == REVISION && manifest.mathlib == MATHLIB,
        "The frozen tool pins differ"
    );
    ensure!(
        json!(manifest.imports) == protocol::configuration()["imports"],
        "The import profile differs"
    );
    let ids: BTreeSet<_> = manifest.cases.iter().map(|case| case.id.as_str()).collect();
    ensure!(
        ids.len() == manifest.cases.len(),
        "Duplicate frozen fixture"
    );
    for id in &options.case {
        ensure!(
            ids.contains(id.as_str()),
            "Unknown fixture: {id}. Use a case identifier from the statement-audit corpus manifest"
        );
    }
    let supplied = options
        .proofs
        .as_ref()
        .map(|path| -> Result<Supplied> {
            let metadata = fs::metadata(path)
                .with_context(|| format!("The supplied proofs are absent at {}", path.display()))?;
            ensure!(
                metadata.len() <= 1024 * 1024,
                "The supplied proofs exceed the input limit"
            );
            let bytes = fs::read(path)
                .with_context(|| format!("Cannot read the supplied proofs {}", path.display()))?;
            let supplied: Supplied = serde_json::from_slice(&bytes)
                .with_context(|| format!("Decode the supplied proofs {}", path.display()))?;
            session.write("supplied-proofs.json", &supplied)?;
            Ok(supplied)
        })
        .transpose()?;
    if let Some(proof) = &supplied {
        ensure!(
            proof.schema == 1 && options.case == [proof.case.clone()],
            "Supplied proofs need one exact selected case"
        );
    }
    let setup_path = options.semanteq_root.join("setup.json");
    let setup: Setup = serde_json::from_slice(
        &fs::read(&setup_path).context("Run python3 nix/setup-semanteq.py first")?,
    )?;
    validate_setup(&setup)?;
    session.write("tool-identity.json", &setup)?;
    let sandbox = Sandbox::locate()?;
    let driver = session.root.join("Audit.lean");
    write_source(session, &driver, DRIVER)?;
    let temporary = session.root.join("tmp");
    fs::create_dir(&temporary)?;
    let header = manifest
        .imports
        .iter()
        .map(|name| format!("import {name}\n"))
        .collect::<String>();
    let mut results = Vec::new();
    for case in &manifest.cases {
        if !options.case.is_empty() && !options.case.contains(&case.id) {
            continue;
        }
        let fixture_blake3 = digest(&serde_json::to_vec(case)?);
        let mut proofs = case.proofs.clone();
        if let Some(proof) = &supplied {
            ensure!(
                proof.case == case.id && proof.fixture_blake3 == fixture_blake3,
                "Stale supplied proof identity"
            );
            proofs = Some(proof.proofs.clone());
        }
        let directory = session.root.join("cases").join(&case.id);
        fs::create_dir_all(&directory)?;
        let mut request = json!({"schema":1,"id":case.id,"header":header,
            "reference":case.reference,"candidate":case.candidate,
            "mode":if proofs.is_some() {"proof"} else {"search"},"proofs":proofs,
            "configuration":protocol::configuration(),"fixture_blake3":fixture_blake3,
            "driver_blake3":digest(DRIVER.as_bytes()),"tool_identity_blake3":hash_file(&session.root.join("tool-identity.json"))?,
            "manifest_blake3":digest(MANIFEST.as_bytes()),"corpus_blake3":digest(CORPUS.as_bytes()),
            "semantic_sources_blake3":hash_file(&session.root.join("semantic-sources.json"))?,
            "outer_timeout_ms":options.common.timeout_ms,"storage_mib":options.common.max_storage_mib});
        let input = digest(&serde_json::to_vec(&request)?);
        request["input_blake3"] = input.clone().into();
        let relative = format!("cases/{}/request.json", case.id);
        session.write(&relative, &request)?;
        let mut command = Command::new(&setup.lean);
        command
            .arg("--run")
            .arg(&driver)
            .arg(session.root.join(&relative))
            .arg(&directory)
            .current_dir(&setup.source)
            .env_clear()
            .env(
                "PATH",
                setup
                    .lean
                    .parent()
                    .context("The isolated Lean executable has no parent")?,
            )
            .env("HOME", &temporary)
            .env("TMPDIR", &temporary)
            .env("TMP", &temporary)
            .env("TEMP", &temporary)
            .env("LEAN_PATH", &setup.lean_path)
            .env("LEAN_ABORT_ON_PANIC", "1");
        let mut command = sandbox.wrap(
            &command,
            &[directory.clone(), temporary.clone()],
            false,
            true,
        )?;
        let process = session.run(&format!("statement-audit-{}", case.id), &mut command)?;
        let mut result = CaseResult {
            id: case.id.clone(),
            proof_status: "not_evaluated",
            statement_audit: AuditOutcome::HarnessError,
            expected_control: case.expected.clone(),
            control_satisfied: false,
            fixture_blake3,
            input_blake3: Some(input.clone()),
            evidence: None,
            evidence_blake3: None,
            reason: None,
        };
        match process.status {
            ProcessStatus::Timeout => result.statement_audit = AuditOutcome::Timeout,
            ProcessStatus::StorageLimit => result.statement_audit = AuditOutcome::StorageLimit,
            ProcessStatus::Failure => {
                result.statement_audit = AuditOutcome::HarnessError;
                result.reason = Some(process.stderr);
            }
            ProcessStatus::Success => {
                let native = (|| -> Result<_> {
                    ensure!(process.stdout.trim().is_empty(), "Unexpected native stdout");
                    let output = fs::read_to_string(directory.join("native-output.json"))?;
                    protocol::parse(&output, &case.id, &input)
                })();
                match native {
                    Ok(native) => {
                        ensure!(
                            native.reference_source
                                == format!(
                                    "{header}\ntheorem reference : {} := by sorry\n",
                                    case.reference
                                ),
                            "The retained reference source differs"
                        );
                        ensure!(
                            native.candidate_source
                                == format!(
                                    "{header}\ntheorem candidate : {} := by sorry\n",
                                    case.candidate
                                ),
                            "The retained candidate source differs"
                        );
                        let modules = bind_modules(&setup, &native)?;
                        let native_path = format!("cases/{}/native.json", case.id);
                        session.write(&native_path, &native)?;
                        session.write(&format!("cases/{}/modules.json", case.id), &modules)?;
                        result.evidence_blake3 = Some(hash_file(&session.root.join(&native_path))?);
                        result.evidence = Some(native_path);
                        result.statement_audit = if protocol::equivalent(&native) {
                            AuditOutcome::RestrictedEquivalence
                        } else if native.search["verdict"] == "Timeout" {
                            AuditOutcome::Timeout
                        } else if native.search["verdict"] == "NotAProposition" {
                            AuditOutcome::Unsupported
                        } else if matches!(
                            native.search["verdict"].as_str(),
                            Some(
                                "ReferenceCompileError"
                                    | "CandidateCompileError"
                                    | "BothCompileError"
                                    | "ContextMergeError"
                                    | "ReferenceNoStatement"
                                    | "CandidateNoStatement"
                                    | "MalformedInput"
                                    | "InternalError"
                            )
                        ) {
                            AuditOutcome::HarnessError
                        } else if !native.refusals.is_empty()
                            || native
                                .directions
                                .iter()
                                .any(|direction| direction.verdict.verdict != "PASS")
                        {
                            AuditOutcome::Refusal
                        } else {
                            AuditOutcome::Inconclusive
                        };
                        if result.statement_audit == AuditOutcome::RestrictedEquivalence {
                            let mut rechecks = Vec::new();
                            for direction in &native.directions {
                                let (antecedent, goal) = if direction.direction == "ref_to_cand" {
                                    (&case.reference, &case.candidate)
                                } else {
                                    (&case.candidate, &case.reference)
                                };
                                let closed = directory.join(&direction.direction);
                                fs::create_dir_all(&closed)?;
                                let source = format!(
                                    "{header}\ntheorem closure (antecedent : {antecedent}) : {goal} := {}\n",
                                    direction.proof
                                );
                                fs::write(closed.join("Closure.lean"), source)?;
                                let mut command = Command::new(&setup.lean);
                                command
                                    .current_dir(&closed)
                                    .args(["-o", "Closure.olean", "Closure.lean"])
                                    .env("LEAN_PATH", &setup.lean_path);
                                let mut command = sandbox.wrap(
                                    &command,
                                    &[closed.clone(), temporary.clone()],
                                    false,
                                    false,
                                )?;
                                let compiled = session
                                    .run("statement-audit-closed-implication", &mut command)?;
                                let recheck = if super::process_passed(&compiled) {
                                    let paths = std::env::join_paths(
                                        std::iter::once(closed.clone())
                                            .chain(std::env::split_paths(&setup.lean_path)),
                                    )?;
                                    super::lean_recheck::check(
                                        session,
                                        &setup.source,
                                        paths.to_str().context("The closure path is not UTF-8")?,
                                        "Closure",
                                        &["closure".into()],
                                        &format!(
                                            "cases/{}/{}/kernel-recheck",
                                            case.id, direction.direction
                                        ),
                                    )?
                                } else {
                                    json!({"outcome":match compiled.status {ProcessStatus::Timeout=>"timeout",ProcessStatus::StorageLimit=>"storage-limit",_=>"proof-failure"},"process":compiled})
                                };
                                if recheck["outcome"] != "accepted"
                                    && result.statement_audit != AuditOutcome::CheckerDisagreement
                                {
                                    result.statement_audit = match recheck["outcome"].as_str() {
                                        Some("checker-disagreement") => {
                                            AuditOutcome::CheckerDisagreement
                                        }
                                        Some("timeout") => AuditOutcome::Timeout,
                                        Some("storage-limit") => AuditOutcome::StorageLimit,
                                        Some("unavailable") => AuditOutcome::Unavailable,
                                        _ => AuditOutcome::Refusal,
                                    };
                                    result.reason = Some(format!(
                                        "Independent Lean replay reports {}",
                                        recheck["outcome"]
                                    ));
                                }
                                rechecks.push(recheck);
                            }
                            session.write(
                                &format!("cases/{}/kernel-rechecks.json", case.id),
                                &rechecks,
                            )?;
                        }
                        if native.directions.len() != 2 {
                            result.reason = Some("Both audited implication directions are necessary. No proof does not establish inequivalence.".into());
                        }
                        if !native.refusals.is_empty() {
                            result.reason = Some(serde_json::to_string(&native.refusals)?);
                        }
                    }
                    Err(error) => {
                        result.reason = Some(format!("Malformed native evidence: {error:#}"))
                    }
                }
            }
        }
        result.control_satisfied = match case.expected.as_str() {
            "equivalent" => result.statement_audit == AuditOutcome::RestrictedEquivalence,
            "non_success" => matches!(
                result.statement_audit,
                AuditOutcome::Refusal | AuditOutcome::Inconclusive
            ),
            _ => false,
        };
        let evidence_path = format!("cases/{}/evidence.json", case.id);
        let archive = session
            .archive(&format!("statement-audit-{}", case.id))
            .with_context(|| {
                format!(
                    "The statement-audit command archive for {} is absent",
                    case.id
                )
            })?;
        let command_path = archive.join("command.json");
        let process_path = archive.join("process.json");
        session.write(&evidence_path, &json!({
            "schema":1, "input_blake3":input,
            "request":{"path":relative,"blake3":hash_file(&session.root.join(&relative))?},
            "command":{"path":command_path,"blake3":hash_file(&command_path)?},
            "process":{"path":process_path,"blake3":hash_file(&process_path)?},
            "native":{"path":result.evidence,"blake3":result.evidence_blake3},
            "modules_blake3":session.root.join(format!("cases/{}/modules.json", case.id)).is_file()
                .then(|| hash_file(&session.root.join(format!("cases/{}/modules.json", case.id)))).transpose()?,
            "semantic_sources_blake3":hash_file(&session.root.join("semantic-sources.json"))?,
            "driver_blake3":digest(DRIVER.as_bytes())
        }))?;
        result.evidence_blake3 = Some(hash_file(&session.root.join(&evidence_path))?);
        result.evidence = Some(evidence_path);
        results.push(result);
        session.check_storage()?;
    }
    validate_setup(&setup)?;
    Ok(results)
}

fn validate_setup(setup: &Setup) -> Result<()> {
    ensure!(
        setup.schema == 1
            && setup.semanteq == REVISION
            && setup.mathlib == MATHLIB
            && setup.lean_toolchain == LEAN,
        "The isolated tool identity differs"
    );
    ensure!(
        setup.lean_version.starts_with("Lean (version 4.30.0-rc1"),
        "The Lean version differs"
    );
    ensure!(
        setup.patch_sha256 == sha256_bytes(PATCH.as_bytes()),
        "The proof retention patch differs"
    );
    let mut seen = BTreeSet::new();
    for file in &setup.files {
        ensure!(
            file.path.is_absolute() && seen.insert(file.path.clone()),
            "Duplicate or relative tool artifact"
        );
        check_artifact(file)?;
    }
    for file in &setup.files {
        if file
            .path
            .extension()
            .is_some_and(|extension| extension == "olean")
        {
            ensure!(
                artifact_family(&file.path)?
                    .values()
                    .all(|path| seen.contains(path)),
                "An unrecorded artifact can enter the checker"
            );
        }
    }
    ensure!(
        seen.contains(&setup.lean) && seen.contains(&setup.lake),
        "Missing checker tool artifacts"
    );
    ensure!(
        !setup.lean_path.is_empty(),
        "Missing isolated Lean import path"
    );
    Ok(())
}

fn check_artifact(file: &SetupFile) -> Result<()> {
    let mut source = fs::File::open(&file.path)?;
    let mut hasher = Sha256::new();
    let mut block = [0u8; 65536];
    loop {
        let count = source.read(&mut block)?;
        if count == 0 {
            break;
        }
        hasher.update(&block[..count]);
    }
    ensure!(
        format!("{:x}", hasher.finalize()) == file.sha256,
        "Stale tool artifact: {}",
        file.path.display()
    );
    Ok(())
}

fn artifact_family(primary: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut artifacts = BTreeMap::new();
    for kind in ["olean", "olean.server", "olean.private", "ir", "ir.sig"] {
        let path = primary.with_extension(kind);
        if path.is_file() {
            artifacts.insert(kind.to_owned(), path.canonicalize()?);
        }
    }
    Ok(artifacts)
}

fn bind_modules(setup: &Setup, native: &protocol::NativeReport) -> Result<BTreeMap<String, Value>> {
    let files: BTreeMap<_, _> = setup
        .files
        .iter()
        .map(|file| (&file.path, &file.sha256))
        .collect();
    let mut closure = BTreeMap::new();
    for direction in &native.directions {
        for module in &direction.modules {
            let path = PathBuf::from(&module.path);
            let actual = artifact_family(&path)?;
            let declared: BTreeMap<_, _> = module
                .artifacts
                .iter()
                .map(|artifact| (artifact.kind.clone(), PathBuf::from(&artifact.path)))
                .collect();
            ensure!(
                actual == declared,
                "The loaded module artifact set differs: {}",
                module.name
            );
            let mut artifacts = BTreeMap::new();
            for (kind, path) in actual {
                let expected = files
                    .get(&path)
                    .context("An artifact escaped the pinned module closure")?;
                artifacts.insert(
                    kind,
                    json!({"path":path,"blake3":hash_file(&path)?,"setup_sha256":expected}),
                );
            }
            let identity = json!({"path":path,"artifacts":artifacts});
            if let Some(previous) = closure.insert(module.name.clone(), identity.clone()) {
                ensure!(previous == identity, "An imported module identity changed");
            }
        }
    }
    Ok(closure)
}

fn write_source(session: &Session, path: &Path, source: &str) -> Result<()> {
    let mut file = session.budget.create_stdout(path)?;
    file.write_all(source.as_bytes())?;
    Ok(())
}

fn sha256_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loaded_artifact_changes_invalidate_identity() {
        let temporary = tempfile::tempdir().unwrap();
        let primary = temporary.path().join("Module.olean");
        fs::write(&primary, b"primary module control").unwrap();
        let initial = artifact_family(&primary).unwrap();
        for kind in ["olean.server", "olean.private", "ir", "ir.sig"] {
            let path = primary.with_extension(kind);
            let original = format!("loaded {kind} control");
            fs::write(&path, &original).unwrap();
            let record = SetupFile {
                path: path.clone(),
                sha256: sha256_bytes(original.as_bytes()),
            };
            assert!(check_artifact(&record).is_ok());
            fs::write(&path, b"changed loaded artifact").unwrap();
            assert!(check_artifact(&record).is_err());
        }
        let changed = artifact_family(&primary).unwrap();
        assert!(
            !changed
                .values()
                .all(|path| initial.values().any(|original| original == path))
        );
    }
}
