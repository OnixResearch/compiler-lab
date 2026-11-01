//! Audit the assumptions of every generated obligation with Lean itself.

use super::{Session, process_passed, repair_checker::Checker, repair_provenance, tools};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize)]
pub(super) struct Audit {
    pub passed: bool,
    pub statement_blake3: String,
    pub roots: Vec<String>,
    pub axioms: Vec<String>,
    pub modules: Vec<(String, String)>,
    pub proof_provenance: Option<repair_provenance::Summary>,
    pub kernel_recheck: Option<serde_json::Value>,
    pub detail: Option<String>,
}

pub(super) fn run(session: &mut Session, checker: &Checker, case: &Path) -> Result<Audit> {
    let manifest_path = case.join("generated/candidate.json");
    let manifest_bytes =
        fs::read(&manifest_path).context("Read the generated obligation manifest")?;
    let manifest: serde_json::Value = serde_json::from_slice(&manifest_bytes)?;
    let obligations = manifest["obligations"]
        .as_array()
        .context("The obligation manifest has no obligations array")?;
    ensure!(
        !obligations.is_empty(),
        "No generated theorem binds this candidate to a claim"
    );
    let case_root = case.canonicalize()?;
    let mut roots = BTreeSet::new();
    let mut modules = BTreeSet::new();
    match (
        manifest["specs_module"].as_str(),
        manifest["specs_lean"].as_str(),
    ) {
        (Some(name), Some(source)) => {
            ensure!(
                valid_name(name),
                "The specifications module name is not supported"
            );
            let source = PathBuf::from(source).canonicalize()?;
            ensure!(
                source.starts_with(&case_root),
                "The specifications source escaped its case"
            );
            modules.insert((name.to_owned(), source));
        }
        (None, None) => {}
        _ => anyhow::bail!("The specifications module identity is incomplete"),
    }
    for obligation in obligations {
        let root = obligation["name"]
            .as_str()
            .context("A generated obligation has no theorem name")?;
        ensure!(
            valid_name(root),
            "The generated theorem name is not supported: {root}"
        );
        roots.insert(root.to_owned());
        let source = PathBuf::from(
            obligation["lean_file"]
                .as_str()
                .context("An obligation has no Lean source")?,
        );
        let source = source.canonicalize()?;
        let relative = source
            .strip_prefix(&case_root)
            .context("A generated module escaped its case")?;
        ensure!(
            relative.starts_with("generated"),
            "A generated module has no generated namespace"
        );
        let module = relative
            .with_extension("")
            .iter()
            .map(|part| part.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(".");
        ensure!(
            valid_name(&module),
            "The generated module name is not supported"
        );
        modules.insert((module, source));
    }
    let cached_path = fs::read_to_string(checker.root.join(".vermilion/lean-path"))?;
    let mut lean_paths = vec![checker.root.join(".lake/build/lib/lean"), case.to_owned()];
    lean_paths.extend(std::env::split_paths(cached_path.trim()));
    let lean_path = std::env::join_paths(lean_paths)?;
    let lean = tools::locate(None, "lean")?;
    let plugin = ["libcvc5_cvc5.dylib", "libcvc5_cvc5.so"]
        .into_iter()
        .map(|name| {
            checker
                .root
                .join(".lake/packages/cvc5/.lake/build/lib")
                .join(name)
        })
        .find(|path| path.is_file())
        .context("The pinned Lean cvc5 plugin is absent")?;
    for (index, (module, source)) in modules.iter().enumerate() {
        let output = checker
            .root
            .join(".lake/build/lib/lean")
            .join(module.replace('.', "/"))
            .with_extension("olean");
        fs::create_dir_all(output.parent().context("The audit module has no parent")?)?;
        let mut command = checker.command(&lean);
        command
            .arg("-R")
            .arg(&case_root)
            .arg(format!("--plugin={}", plugin.display()))
            .arg("-o")
            .arg(&output)
            .arg(source)
            .env("LEAN_PATH", &lean_path);
        let result = checker.run(
            session,
            &format!("repair-audit-module-{index}"),
            &command,
            case,
        )?;
        if !process_passed(&result) {
            return Ok(Audit {
                passed: false,
                statement_blake3: digest(&manifest_bytes),
                roots: roots.into_iter().collect(),
                axioms: Vec::new(),
                modules: Vec::new(),
                proof_provenance: None,
                kernel_recheck: None,
                detail: Some(format!(
                    "The generated proof module did not kernel-check: {}",
                    result.stderr
                )),
            });
        }
    }
    let mut source = String::new();
    for (module, _) in &modules {
        source.push_str(&format!("import {module}\n"));
    }
    for (index, root) in roots.iter().enumerate() {
        source.push_str(&format!(
            "#eval IO.println \"COMPILER_LAB_AXIOMS_{index}\"\n#print axioms {root}\n"
        ));
    }
    let audit_path = case.join("assumptions.lean");
    fs::write(&audit_path, source)?;
    let mut command = checker.command(&lean);
    command
        .arg("-R")
        .arg(&case_root)
        .arg(format!("--plugin={}", plugin.display()))
        .arg("-o")
        .arg(case.join("assumptions.olean"))
        .arg(&audit_path)
        .env("LEAN_PATH", &lean_path);
    let result = checker.run(session, "repair-lean-assumptions", &command, case)?;
    let mut axioms = BTreeSet::new();
    let mut detail = None;
    if process_passed(&result) {
        for index in 0..roots.len() {
            let marker = format!("COMPILER_LAB_AXIOMS_{index}\n");
            let section = result
                .stdout
                .split_once(&marker)
                .map(|(_, text)| text.split("COMPILER_LAB_AXIOMS_").next().unwrap_or(text))
                .with_context(|| {
                    format!("Lean did not report the assumptions of obligation {index}")
                })?;
            match parse_axioms(section) {
                Ok(found) => axioms.extend(found),
                Err(error) => {
                    detail = Some(error.to_string());
                    break;
                }
            }
        }
        for axiom in &axioms {
            if !checker
                .evidence
                .allowed_lean_axioms
                .contains(&axiom.as_str())
            {
                detail = Some(format!(
                    "The Lean theorem uses an unapproved axiom: {axiom}"
                ));
                break;
            }
        }
    } else {
        detail = Some(format!(
            "The native Lean assumption audit failed: {}",
            result.stderr
        ));
    }
    // Provenance failure must not change the native proof verdict.
    let proof_provenance = detail.is_none().then(|| {
        let mut export = || -> Result<repair_provenance::Summary> {
            let mut source = String::new();
            for (module, _) in &modules {
                source.push_str(&format!("import {module}\n"));
            }
            source.push_str(repair_provenance::EXTRACTOR);
            source.push_str("\nrun_cmd CompilerLab.ProofProvenance.exportFromEnvironment\n");
            let path = case.join("proof-provenance.lean");
            fs::write(&path, source)?;
            let mut command = checker.command(&lean);
            command
                .arg("-R")
                .arg(&case_root)
                .arg(format!("--plugin={}", plugin.display()))
                .arg(&path)
                .env("LEAN_PATH", &lean_path)
                .env("COMPILER_LAB_PROOF_INPUT", &manifest_path)
                .env(
                    "COMPILER_LAB_PROOF_OUTPUT",
                    case.join("proof-provenance-native.json"),
                );
            let result = checker.run(session, "repair-lean-provenance", &command, case)?;
            ensure!(
                process_passed(&result),
                "The native Lean provenance export failed: {}{}",
                result.stdout,
                result.stderr
            );
            repair_provenance::capture(
                checker,
                &case_root,
                &manifest,
                &manifest_bytes,
                &roots,
                &modules,
                &axioms,
            )
        };
        export()
            .unwrap_or_else(|error| repair_provenance::Summary::unavailable(format!("{error:#}")))
    });
    let kernel_recheck = if detail.is_none() {
        let relative = case
            .strip_prefix(&session.root)
            .context("The proof case is outside the session")?;
        let directory = format!("{}/kernel-recheck", relative.display());
        let recheck = super::lean_recheck::check(
            session,
            &checker.root,
            lean_path.to_str().context("The Lean path is not UTF-8")?,
            "assumptions",
            &roots.iter().cloned().collect::<Vec<_>>(),
            &directory,
        )?;
        if recheck["outcome"] != "accepted" {
            detail = Some(format!(
                "Independent Lean replay reports {}",
                recheck["outcome"]
            ));
        }
        Some(recheck)
    } else {
        None
    };
    let module_hashes = modules
        .into_iter()
        .map(|(module, source)| Ok((module, super::hash_file(&source)?)))
        .collect::<Result<Vec<_>>>()?;
    Ok(Audit {
        passed: detail.is_none(),
        statement_blake3: digest(&manifest_bytes),
        roots: roots.into_iter().collect(),
        axioms: axioms.into_iter().collect(),
        modules: module_hashes,
        proof_provenance,
        kernel_recheck,
        detail,
    })
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|part| {
            !part.is_empty()
                && !part.as_bytes()[0].is_ascii_digit()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}

fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn parse_axioms(text: &str) -> Result<BTreeSet<String>> {
    if text.contains("does not depend on any axioms") {
        return Ok(BTreeSet::new());
    }
    let (_, rest) = text
        .split_once("depends on axioms:")
        .context("Lean returned an unknown assumption report")?;
    let rest = rest.trim();
    let list = rest
        .strip_prefix('[')
        .and_then(|value| value.split_once(']').map(|(list, _)| list))
        .context("Lean returned a malformed axiom list")?;
    let mut axioms = BTreeSet::new();
    for name in list
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        ensure!(valid_name(name), "Lean returned an unknown axiom name");
        axioms.insert(name.to_owned());
    }
    Ok(axioms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assumption_reports_preserve_unapproved_axioms() {
        let names =
            parse_axioms("'f' depends on axioms: [propext, sorryAx, Classical.choice]\n").unwrap();
        assert!(names.contains("sorryAx"));
        assert!(names.contains("Classical.choice"));
        assert_eq!(names.len(), 3);
    }

    #[test]
    fn an_unknown_or_incomplete_report_is_not_closed() {
        assert!(parse_axioms("").is_err());
        assert!(parse_axioms("'f' depends on axioms: [propext").is_err());
        assert!(
            parse_axioms("'f' does not depend on any axioms")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn theorem_names_cannot_inject_lean_commands() {
        assert!(valid_name("candidate.function.postcondition_0"));
        assert!(!valid_name("candidate.f\naxiom forged : False"));
        assert!(!valid_name("candidate.0"));
    }
}
