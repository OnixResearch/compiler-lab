//! Ask runtime, Verus, and Lean about each generated mutant.
//!
//! Mutant bodies come from `verus-spec-check`. Runtime outcomes come from
//! its generated runners. Verus supplies the SMT verdict. Vermilion
//! supplies the Lean verdict.

mod instrument;
mod replay;
mod witness;

use super::{CommonOptions, Outcome, Session, process_passed, tools};
use anyhow::{Context, Result, ensure};
use clap::Args;
use quote::ToTokens;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Cargo project with `#[vcheck_cov_mutate]` functions.
    #[arg(long, required_unless_present = "replay")]
    pub spec_project: Option<PathBuf>,
    /// Vermilion checkout.
    #[arg(long, required_unless_present = "replay")]
    pub vermilion_root: Option<PathBuf>,
    /// Runtime evidence artifact for exact witness replay.
    #[arg(long, requires = "witness")]
    pub replay: Option<PathBuf>,
    /// Witness identity from the runtime evidence artifact.
    #[arg(long, requires = "replay")]
    pub witness: Option<String>,
    /// Source relative to the spec project.
    #[arg(long, default_value = "src/lib.rs")]
    pub source: PathBuf,
    /// Proof library passed to the Lean runner.
    #[arg(long, default_value = "M1Pipeline")]
    pub lake_lib: String,
    /// Rust toolchain pinned by the Vermilion Verus checkout.
    #[arg(long, default_value = "1.96.0")]
    pub rust_toolchain: String,
    /// Cargo binary.
    #[arg(long, default_value = "cargo")]
    pub cargo: String,
    /// Second Verus binary for a cross-version verdict.
    #[arg(long)]
    pub cross_verus: Option<PathBuf>,
    /// Maximum mutants to test.
    #[arg(long, default_value_t = 16, value_parser = clap::value_parser!(u32).range(1..=512))]
    pub limit: u32,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    spec_project: String,
    vermilion_root: String,
    expansion_blake3: String,
    runtime_evidence: String,
    summary: Summary,
    mutants: Vec<Row>,
}

#[derive(Debug, Serialize, Default)]
struct Summary {
    mutants: usize,
    runtime_killed: usize,
    runtime_survived: usize,
    runtime_inconclusive: usize,
    both_accept: usize,
    both_reject: usize,
    verus_only: usize,
    lean_only: usize,
    inconclusive: usize,
    unsupported: usize,
    cross_split: usize,
    proof_blind_spots: usize,
}

#[derive(Debug, Serialize)]
struct Row {
    function: String,
    mutant: u32,
    runtime: String,
    runtime_evidence: witness::Runtime,
    verus: String,
    lean: String,
    cross_verus: Option<String>,
    verdict_class: String,
    observation: String,
    detail: Option<String>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    if let Some(path) = &options.replay {
        return replay::run(&mut session, &options, path);
    }
    let project_path = options
        .spec_project
        .as_deref()
        .context("The matrix requires a spec project")?;
    let project = project_path.canonicalize().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!("The spec project is absent at {}", project_path.display())
        } else {
            anyhow::Error::new(error).context(format!(
                "The spec project is unreadable at {}",
                project_path.display()
            ))
        }
    })?;
    let vermilion_path = options
        .vermilion_root
        .as_deref()
        .context("The matrix requires a Vermilion checkout")?;
    let vermilion = vermilion_path.canonicalize().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!(
                "The Vermilion checkout is absent at {}",
                vermilion_path.display()
            )
        } else {
            anyhow::Error::new(error).context(format!(
                "The Vermilion checkout is unreadable at {}",
                vermilion_path.display()
            ))
        }
    })?;
    session.write(
        "request.json",
        &serde_json::json!({
            "spec_project": options.spec_project,
            "vermilion_root": options.vermilion_root,
            "source": options.source,
            "limit": options.limit,
        }),
    )?;
    let cargo = tools::locate(None, &options.cargo).context("Locate Cargo")?;
    let rustup = tools::locate(None, "rustup").context("Locate rustup")?;
    let source_path = project.join(&options.source);
    let source = fs::read_to_string(&source_path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!("The spec source is absent at {}", source_path.display())
        } else {
            anyhow::Error::new(error).context(format!(
                "The spec source is unreadable at {}",
                source_path.display()
            ))
        }
    })?;
    validate_vermilion(&vermilion)?;
    let expansion = expansion(&mut session, &project, &cargo)?;
    let sysroot = rust_sysroot(&mut session, &rustup, &options.rust_toolchain)?;
    let runtime = runtime_outcomes(
        &mut session,
        &project,
        &options.source,
        &source,
        &expansion,
        &cargo,
    )?;
    let mutants = mutant_bodies(&expansion)?;
    ensure!(!mutants.is_empty(), "The expansion has no mutant bodies");
    let cross = options.cross_verus.as_deref().map(cross_root).transpose()?;
    let mut functions = BTreeMap::new();
    for (function, _, _) in &mutants {
        if functions.contains_key(function) {
            continue;
        }
        let contract = original_contract(&source, function)?;
        functions.insert(function.clone(), contract);
    }
    let work = session.root.join("lean-cases");
    fs::create_dir_all(&work)?;
    let mut rows = Vec::new();
    for (function, index, body) in mutants.into_iter().take(options.limit as usize) {
        let contract = functions
            .get(&function)
            .with_context(|| format!("The source has no function {function}"))?;
        let mutant_source = format!(
            "use verus_builtin::*;\nuse verus_builtin_macros::*;\nuse vstd::prelude::*;\n\nverus! {{\n\n{contract}{body}\n\n}}\n"
        );
        let case = work.join(format!("{function}-{index}"));
        fs::create_dir_all(&case)?;
        let file = format!("matrix_{function}_{index}.rs");
        fs::write(case.join(&file), &mutant_source)?;
        let checkout = vermilion.join(".verus-checkout");
        let release = checkout.join("source/target-verus/release");
        let (verus, verus_detail) = verus_verdict(
            &mut session,
            (
                &release.join("rust_verify"),
                &release,
                Some(checkout.join("source/z3")),
            ),
            &sysroot,
            &case.join(&file),
            &function,
            index,
        )?;
        let (cross_verus, cross_detail) = match &cross {
            Some((binary, root)) => {
                let (verdict, detail) = verus_verdict(
                    &mut session,
                    (binary, root, None),
                    &sysroot,
                    &case.join(&file),
                    &function,
                    index,
                )?;
                (Some(verdict), detail)
            }
            None => (None, None),
        };
        let (lean, lean_detail) = lean_verdict(
            &mut session,
            &vermilion,
            &case,
            &file,
            &options.lake_lib,
            &function,
            index,
        )?;
        let runtime_evidence = runtime
            .get(&(function.clone(), index))
            .cloned()
            .context("The runtime evidence has no mutant row")?;
        let runtime = runtime_evidence.outcome.clone();
        let checked_runtime =
            if runtime == "killed" && runtime_evidence.distinguishing_input.is_none() {
                "inconclusive"
            } else {
                &runtime
            };
        let (verdict_class, observation) = classify(checked_runtime, &verus, &lean);
        rows.push(Row {
            function,
            mutant: index,
            runtime,
            runtime_evidence,
            verus,
            lean,
            cross_verus,
            verdict_class,
            observation,
            detail: verus_detail.or(lean_detail).or(cross_detail),
        });
    }
    let summary = summarize(&rows);
    let report = Report {
        schema: 2,
        outcome: Outcome::Pass,
        spec_project: project.display().to_string(),
        vermilion_root: vermilion.display().to_string(),
        expansion_blake3: blake3::hash(expansion.as_bytes()).to_hex().to_string(),
        runtime_evidence: "runtime-evidence.json".into(),
        summary,
        mutants: rows,
    };
    session.write("matrix.json", &report)?;
    fs::write(session.root.join("matrix.md"), render(&report))
        .context("Write the matrix summary")?;
    session.finish(
        &serde_json::json!({
            "schema": 2,
            "outcome": Outcome::Pass,
            "matrix": "matrix.json",
            "runtime_evidence": "runtime-evidence.json",
            "summary": report.summary,
        }),
        true,
    )
}

fn validate_vermilion(root: &Path) -> Result<()> {
    ensure!(
        root.join(".verus-checkout/source/target-verus/release/rust_verify")
            .is_file(),
        "The Vermilion checkout at {} has no pinned Verus binary",
        root.display()
    );
    ensure!(
        root.join("scripts/run_example.sh").is_file(),
        "The Vermilion checkout at {} has no Lean runner",
        root.display()
    );
    Ok(())
}

fn expansion(session: &mut Session, project: &Path, cargo: &Path) -> Result<String> {
    let mut command = Command::new(cargo);
    command
        .current_dir(project)
        .args(["test", "--lib", "--no-run"])
        .env("VERUS_SPEC_CHECK_PRINT_EXPANSION", "1");
    let output = session.run("spec-expansion", &mut command)?;
    ensure!(
        process_passed(&output),
        "The spec project did not expand: {}",
        first_line(&output.stderr)
    );
    extract_module(&output.stderr).context("The expansion has no generated module")
}

fn extract_module(text: &str) -> Option<String> {
    let start = text.find("// ==== verus-spec-check expansion:")?;
    let open = start + text[start..].find('{')?;
    let end = matching_brace(text, open)?;
    Some(text[start..=end].replace(" :::", ": ::"))
}

fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0_u32;
    let mut index = open;
    let mut line = false;
    let mut block = 0_u32;
    let mut string = false;
    let mut character = false;
    let mut escaped = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if line {
            line = byte != b'\n';
            index += 1;
            continue;
        }
        if block > 0 {
            if byte == b'*' && bytes.get(index + 1) == Some(&b'/') {
                block -= 1;
                index += 2;
            } else if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
                block += 1;
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if string || character {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if string && byte == b'"' {
                string = false;
            } else if character && byte == b'\'' {
                character = false;
            }
            index += 1;
            continue;
        }
        match byte {
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                line = true;
                index += 2;
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                block = 1;
                index += 2;
            }
            b'"' => {
                string = true;
                index += 1;
            }
            b'\'' => {
                character = true;
                index += 1;
            }
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth -= 1;
                index += 1;
                if depth == 0 {
                    return Some(index - 1);
                }
            }
            _ => index += 1,
        }
    }
    None
}

fn rust_sysroot(session: &mut Session, rustup: &Path, toolchain: &str) -> Result<PathBuf> {
    let mut command = Command::new(rustup);
    command.args(["run", toolchain, "rustc", "--print", "sysroot"]);
    let output = session.run("rust-sysroot", &mut command)?;
    ensure!(
        process_passed(&output),
        "rustup did not report a sysroot: {}",
        first_line(&output.stderr)
    );
    Ok(PathBuf::from(output.stdout.trim()))
}

fn runtime_outcomes(
    session: &mut Session,
    project: &Path,
    source_path: &Path,
    source: &str,
    expansion: &str,
    cargo: &Path,
) -> Result<BTreeMap<(String, u32), witness::Runtime>> {
    let copy = session.root.join("runtime-project");
    fs::create_dir_all(copy.join("src"))?;
    let manifest = fs::read_to_string(project.join("Cargo.toml"))?;
    let manifest: toml::Value = toml::from_str(&manifest).context("Decode the Cargo manifest")?;
    let mut manifest = absolute_paths(&manifest, project);
    if let Some(package) = manifest
        .get_mut("package")
        .and_then(toml::Value::as_table_mut)
    {
        package.insert(
            "name".to_owned(),
            toml::Value::String("compiler_lab_oracle_matrix".to_owned()),
        );
    }
    fs::write(
        copy.join("Cargo.toml"),
        toml::to_string_pretty(&manifest).context("Encode the Cargo manifest")?,
    )?;
    if project.join("Cargo.lock").is_file() {
        fs::copy(project.join("Cargo.lock"), copy.join("Cargo.lock"))?;
    }
    let stripped = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("#[vcheck"))
        .collect::<Vec<_>>()
        .join("\n");
    let runners = runner_names(expansion)?;
    let instrumented = instrument::expand(expansion)?;
    let emitted = &instrumented.source;
    let mut tests = String::new();
    for (function, index) in runners.keys() {
        tests.push_str(&format!(
            "\n    #[test]\n    fn __matrix_probe_{}_{}__case() {{\n        let outcome = __vcheck_mutant_run_{}_{}();\n        let text = match outcome {{\n            ::verus_spec_check::cov_mutate::MutantOutcome::Killed => \"killed\",\n            ::verus_spec_check::cov_mutate::MutantOutcome::Survived => \"survived\",\n            ::verus_spec_check::cov_mutate::MutantOutcome::Inconclusive => \"inconclusive\",\n        }};\n        println!(\"MATRIX\\t{}\\t{}\\t{{}}\", text);\n    }}\n",
            function, index, index, function, function, index
        ));
    }
    let close = emitted
        .rfind('}')
        .context("The expansion module is unclosed")?;
    let mut runtime_source = String::with_capacity(source.len() + emitted.len() + tests.len());
    runtime_source.push_str(&stripped);
    runtime_source.push('\n');
    runtime_source.push_str(&emitted[..close]);
    runtime_source.push_str(&tests);
    runtime_source.push_str(&emitted[close..]);
    fs::write(copy.join("src/lib.rs"), runtime_source)?;
    replay::capture(
        session,
        project,
        source_path,
        source,
        expansion,
        instrumented.properties,
        cargo,
    )
}

fn absolute_paths(value: &toml::Value, root: &Path) -> toml::Value {
    let mut value = value.clone();
    rewrite_paths(&mut value, root, false);
    value
}

fn rewrite_paths(value: &mut toml::Value, root: &Path, active: bool) {
    match value {
        toml::Value::Table(table) => {
            if active && let Some(path) = table.get("path").and_then(toml::Value::as_str) {
                let path = Path::new(path);
                if path.is_relative() {
                    table.insert(
                        "path".to_owned(),
                        toml::Value::String(root.join(path).display().to_string()),
                    );
                }
            }
            for (key, child) in table.iter_mut() {
                let child_active = active
                    || matches!(
                        key.as_str(),
                        "dependencies" | "dev-dependencies" | "build-dependencies" | "patch"
                    );
                rewrite_paths(child, root, child_active);
            }
        }
        toml::Value::Array(array) => {
            for child in array {
                rewrite_paths(child, root, active);
            }
        }
        _ => {}
    }
}

fn parse_items(expansion: &str) -> Result<Vec<syn::ItemFn>> {
    let file = syn::parse_file(expansion).context("Parse the expanded harness")?;
    let mut functions = Vec::new();
    for item in file.items {
        let syn::Item::Mod(module) = item else {
            continue;
        };
        let Some((_, items)) = module.content else {
            continue;
        };
        for item in items {
            if let syn::Item::Fn(function) = item {
                functions.push(function);
            }
        }
    }
    Ok(functions)
}

fn runner_names(expansion: &str) -> Result<BTreeMap<(String, u32), String>> {
    let mut names = BTreeMap::new();
    for function in parse_items(expansion)? {
        let name = function.sig.ident.to_string();
        if let Some(key) = split_mutant_name(&name, true) {
            names.insert(key, name);
        }
    }
    ensure!(!names.is_empty(), "The expansion has no mutant runners");
    Ok(names)
}

fn mutant_bodies(expansion: &str) -> Result<Vec<(String, u32, String)>> {
    let mut bodies = Vec::new();
    for item in parse_items(expansion)? {
        let name = item.sig.ident.to_string();
        if let Some((function, index)) = split_mutant_name(&name, false) {
            bodies.push((function, index, item.block.to_token_stream().to_string()));
        }
    }
    bodies.sort();
    Ok(bodies)
}

fn split_mutant_name(name: &str, runner: bool) -> Option<(String, u32)> {
    let prefix = if runner {
        "__vcheck_mutant_run_"
    } else {
        "__vcheck_mutant_"
    };
    let rest = name.strip_prefix(prefix)?;
    let (index, function) = rest.split_once('_')?;
    Some((function.to_owned(), index.parse().ok()?))
}

/// Identity of the extraction that supplies a matrix contract.
///
/// Historical evidence keeps the earlier textual extraction identity.
pub(super) const CONTRACT_EXTRACTION: &str = "verus-syn-2";

const LEGACY_CONTRACT_EXTRACTION: &str = "text-find-1";

/// Return the parsed contract of one original Verus function.
///
/// A comment, a string literal, or a near-matching name cannot supply the
/// contract. Ambiguous or unsupported layouts return an error.
fn original_contract(source: &str, name: &str) -> Result<String> {
    let declarations = declarations(source)?;
    resolve_declaration(&declarations, name)
}

fn declarations(source: &str) -> Result<BTreeMap<String, String>> {
    let file = verus_syn::parse_file(source).context("Parse the Verus source")?;
    let mut output = BTreeMap::new();
    collect_declarations(&file.items, "", &mut output)?;
    Ok(output)
}

fn collect_declarations(
    items: &[verus_syn::Item],
    prefix: &str,
    output: &mut BTreeMap<String, String>,
) -> Result<()> {
    for item in items {
        match item {
            verus_syn::Item::Macro(item) if item.mac.path.is_ident("verus") => {
                ensure!(item.ident.is_none(), "A named Verus macro is not supported");
                let inner: verus_syn::File = verus_syn::parse2(item.mac.tokens.clone())
                    .context("Parse the Verus macro body")?;
                collect_declarations(&inner.items, prefix, output)?;
            }
            verus_syn::Item::Fn(function) => {
                let name = format!("{prefix}{}", function.sig.ident);
                ensure!(
                    output
                        .insert(name.clone(), function.sig.to_token_stream().to_string())
                        .is_none(),
                    "Duplicate function {name}"
                );
            }
            verus_syn::Item::Mod(module) => {
                let Some((_, items)) = &module.content else {
                    continue;
                };
                collect_declarations(items, &format!("{prefix}{}::", module.ident), output)?;
            }
            verus_syn::Item::Impl(_) | verus_syn::Item::Trait(_) => {
                anyhow::bail!("Matrix contracts support free functions and inline modules");
            }
            _ => {}
        }
    }
    Ok(())
}

fn resolve_declaration(declarations: &BTreeMap<String, String>, name: &str) -> Result<String> {
    if let Some(contract) = declarations.get(name) {
        return Ok(contract.clone());
    }
    let qualified = declarations
        .iter()
        .filter(|(path, _)| path.replace("::", "_") == name)
        .collect::<Vec<_>>();
    let candidates = if qualified.is_empty() {
        declarations
            .iter()
            .filter(|(path, _)| path.rsplit("::").next() == Some(name))
            .collect::<Vec<_>>()
    } else {
        qualified
    };
    match candidates.as_slice() {
        [(_, contract)] => Ok((*contract).clone()),
        [] => Err(anyhow::anyhow!(
            "The source has no Verus function declaration {name}"
        )),
        many => Err(anyhow::anyhow!(
            "The source has several function declarations for {name}: {}",
            many.iter()
                .map(|(path, _)| path.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn verus_verdict(
    session: &mut Session,
    tool: (&Path, &Path, Option<PathBuf>),
    sysroot: &Path,
    source: &Path,
    function: &str,
    index: u32,
) -> Result<(String, Option<String>)> {
    let (binary, release, z3) = tool;
    let mut command = Command::new(binary);
    command
        .arg(source)
        .arg("--crate-type=lib")
        .env("VERUS_ROOT", release)
        .env("DYLD_LIBRARY_PATH", sysroot.join("lib"))
        .env("LD_LIBRARY_PATH", sysroot.join("lib"));
    if let Some(z3) = z3 {
        command.env("VERUS_Z3_PATH", z3);
    } else {
        command.env("VERUS_Z3_PATH", release.join("z3"));
    }
    let output = session.run(&format!("matrix-verus-{function}-{index}"), &mut command)?;
    if process_passed(&output) {
        return Ok(("pass".to_owned(), None));
    }
    Ok(("fail".to_owned(), first_line(&output.stderr).into()))
}

fn cross_root(binary: &Path) -> Result<(PathBuf, PathBuf)> {
    let root = binary
        .parent()
        .and_then(Path::parent)
        .context("A cross Verus binary needs a libexec directory")?
        .join("libexec/verus");
    let verify = root.join("rust_verify");
    ensure!(
        verify.is_file(),
        "The cross Verus root has no rust_verify binary"
    );
    Ok((verify, root))
}

fn lean_verdict(
    session: &mut Session,
    root: &Path,
    case: &Path,
    file: &str,
    lake_lib: &str,
    function: &str,
    index: u32,
) -> Result<(String, Option<String>)> {
    let mut command = Command::new(root.join("scripts/run_example.sh"));
    command
        .current_dir(root)
        .arg(case)
        .arg(file)
        .args(["--lib", lake_lib]);
    let output = session.run(&format!("matrix-lean-{function}-{index}"), &mut command)?;
    let verdict = match output.exit_code {
        Some(0) => "pass",
        Some(1)
            if output.stderr.contains("automation could not prove")
                || output.stderr.contains("no ladder rung closed the goal") =>
        {
            "unknown"
        }
        Some(1) => "fail",
        Some(3) => "unsupported",
        Some(4) => "translation",
        _ => "error",
    };
    if verdict == "pass" {
        let relative = case
            .strip_prefix(&session.root)
            .context("The oracle case is outside the session")?;
        let directory = format!("{}/kernel-recheck", relative.display());
        let stem = Path::new(file)
            .file_stem()
            .and_then(|part| part.to_str())
            .context("The oracle case has no file stem")?;
        let recheck = super::lean_recheck::check_generated(session, root, case, stem, &directory)?;
        if recheck["outcome"] != "accepted" {
            let outcome = recheck["outcome"].as_str().unwrap_or("unavailable");
            return Ok((
                outcome.to_owned(),
                Some(format!("Independent Lean replay reports {outcome}")),
            ));
        }
    }
    let detail = (verdict != "pass").then(|| first_line(&output.stderr));
    Ok((verdict.to_owned(), detail))
}

fn classify(runtime: &str, verus: &str, lean: &str) -> (String, String) {
    if lean == "checker-disagreement" {
        return (
            "checker-disagreement".to_owned(),
            "checker-disagreement".to_owned(),
        );
    }
    if lean == "unsupported" || lean == "translation" {
        return ("unsupported".to_owned(), "unsupported".to_owned());
    }
    if lean == "error" || verus == "error" {
        return ("error".to_owned(), "error".to_owned());
    }
    let verdict = match (verus, lean) {
        ("pass", "pass") => "both-accept",
        ("fail", "fail") => "both-reject",
        ("fail", "pass") => "verus-only",
        ("pass", "fail") => "lean-only",
        ("pass", "unknown") | ("fail", "unknown") => "inconclusive",
        _ => "error",
    };
    let observation = if verdict == "both-accept" && runtime == "killed" {
        "proof-blind-spot"
    } else {
        "none"
    };
    (verdict.to_owned(), observation.to_owned())
}

fn summarize(rows: &[Row]) -> Summary {
    let mut summary = Summary {
        mutants: rows.len(),
        ..Summary::default()
    };
    for row in rows {
        match row.runtime.as_str() {
            "killed" => summary.runtime_killed += 1,
            "survived" => summary.runtime_survived += 1,
            _ => summary.runtime_inconclusive += 1,
        }
        match row.verdict_class.as_str() {
            "both-accept" => summary.both_accept += 1,
            "both-reject" => summary.both_reject += 1,
            "verus-only" => summary.verus_only += 1,
            "lean-only" => summary.lean_only += 1,
            "inconclusive" => summary.inconclusive += 1,
            "unsupported" => summary.unsupported += 1,
            _ => {}
        }
        if row.observation == "proof-blind-spot" {
            summary.proof_blind_spots += 1;
        }
        if row
            .cross_verus
            .as_deref()
            .is_some_and(|cross| cross != row.verus)
        {
            summary.cross_split += 1;
        }
    }
    summary
}

fn render(report: &Report) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let _ = writeln!(text, "# Cross-oracle mutant matrix\n");
    let _ = writeln!(text, "| Measure | Count |");
    let _ = writeln!(text, "| --- | --- |");
    let _ = writeln!(text, "| Mutants | {} |", report.summary.mutants);
    let _ = writeln!(
        text,
        "| Runtime killed | {} |",
        report.summary.runtime_killed
    );
    let _ = writeln!(
        text,
        "| Runtime survived | {} |",
        report.summary.runtime_survived
    );
    let _ = writeln!(text, "| Both accept | {} |", report.summary.both_accept);
    let _ = writeln!(text, "| Both reject | {} |", report.summary.both_reject);
    let _ = writeln!(text, "| Verus only | {} |", report.summary.verus_only);
    let _ = writeln!(text, "| Lean only | {} |", report.summary.lean_only);
    let _ = writeln!(text, "| Inconclusive | {} |", report.summary.inconclusive);
    let _ = writeln!(text, "| Unsupported | {} |", report.summary.unsupported);
    let _ = writeln!(
        text,
        "| Cross-version splits | {} |",
        report.summary.cross_split
    );
    let _ = writeln!(
        text,
        "| Proof blind spots | {} |",
        report.summary.proof_blind_spots
    );
    let _ = writeln!(text, "\n## Mutants\n");
    let _ = writeln!(
        text,
        "| Function | Mutant | Runtime | Verus | Cross Verus | Lean | Verdict | Observation |"
    );
    let _ = writeln!(text, "| --- | --- | --- | --- | --- | --- | --- | --- |");
    for row in &report.mutants {
        let _ = writeln!(
            text,
            "| {} | {} | {} | {} | {} | {} | {} | {} |",
            row.function,
            row.mutant,
            row.runtime,
            row.verus,
            row.cross_verus.as_deref().unwrap_or("none"),
            row.lean,
            row.verdict_class,
            row.observation
        );
    }
    let _ = writeln!(text, "\n## Runtime witnesses\n");
    let _ = writeln!(
        text,
        "Property reach means clause evaluation. Implication engagement is not measured."
    );
    let _ = writeln!(
        text,
        "A survived mutant is not proof. A killed label without a counterexample is not evidence of a proof blind spot."
    );
    let _ = writeln!(
        text,
        "Use `runtime-evidence.json` with `--replay` and `--witness`. Keep `runtime-project` and the source checkout unchanged.\n"
    );
    let _ = writeln!(
        text,
        "| Function | Mutant | Ensures clause | Reached | Witness identity |"
    );
    let _ = writeln!(text, "| --- | --- | --- | --- | --- |");
    for row in &report.mutants {
        for property in &row.runtime_evidence.properties {
            let witness = property.evaluation_witness.as_ref();
            let _ = writeln!(
                text,
                "| {} | {} | {} | {} | {} |",
                row.function,
                row.mutant,
                property.index,
                if witness.is_some() {
                    "yes"
                } else {
                    "no evidence"
                },
                witness
                    .map(|witness| witness.identity.as_str())
                    .unwrap_or("none")
            );
        }
        if let Some(witness) = &row.runtime_evidence.distinguishing_input {
            let _ = writeln!(
                text,
                "\nDistinguishing input for `{}-{}`: `{}`.\n",
                row.function, row.mutant, witness.identity
            );
            let _ = writeln!(text, "```text\n{}\n```\n", witness.input_debug);
        }
        for missing in &row.runtime_evidence.missing_evidence {
            let _ = writeln!(text, "\n`{}-{}`: {}", row.function, row.mutant, missing);
        }
    }
    text
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no output")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutant_names_separate_index_and_function() {
        assert_eq!(
            split_mutant_name("__vcheck_mutant_12_compiler_lab_probe", false),
            Some(("compiler_lab_probe".to_owned(), 12))
        );
        assert_eq!(
            split_mutant_name("__vcheck_mutant_run_3_pack_u16", true),
            Some(("pack_u16".to_owned(), 3))
        );
        assert_eq!(
            split_mutant_name("__vcheck_mutant_run_3_pack_u16", false),
            None
        );
    }

    #[test]
    fn comments_and_string_literals_cannot_supply_the_contract() {
        let source = r#"verus! {
    // fn probe() {}
    fn probe(x: u64) -> (r: u64)
        ensures r == x
    {
        x
    }
}
"#;
        let contract = original_contract(source, "probe").unwrap();
        assert!(contract.contains("x : u64"), "{contract}");
        assert!(contract.contains("ensures r == x"), "{contract}");
        assert!(!contract.contains("fn probe ()"), "{contract}");
        let block = r#"verus! {
    /* fn probe() {} */
    fn probe(x: u64) -> (r: u64)
        ensures r == x
    {
        x
    }
}
"#;
        assert_eq!(original_contract(block, "probe").unwrap(), contract);
        let literal = r#"verus! {
    fn probe(x: u64) -> (r: u64)
        ensures r == x
    {
        let text = "fn probe() {}";
        let _ = text;
        x
    }
}
"#;
        assert_eq!(original_contract(literal, "probe").unwrap(), contract);
    }

    #[test]
    fn a_block_specification_clause_is_not_truncated_at_its_brace() {
        let source = r#"verus! {
    fn probe(x: u64) -> (r: u64)
        ensures { r == x },
    {
        x
    }
}
"#;
        let contract = original_contract(source, "probe").unwrap();
        assert!(contract.contains("x : u64"), "{contract}");
        assert!(contract.contains("ensures { r == x }"), "{contract}");
    }

    #[test]
    fn near_matching_and_duplicate_names_fail_closed() {
        let near = r#"verus! {
    fn probe_extra() {}
    fn probe(x: u64) -> (r: u64) ensures r == x { x }
}"#;
        let contract = original_contract(near, "probe").unwrap();
        assert!(contract.contains("ensures r == x"), "{contract}");
        let missing = original_contract(near, "probe_missing")
            .unwrap_err()
            .to_string();
        assert!(
            missing.contains("no Verus function declaration"),
            "{missing}"
        );
        let scoped = r#"verus! {
    fn probe() {}
    mod inner { fn probe() {} }
}"#;
        assert_eq!(original_contract(scoped, "probe").unwrap(), "fn probe ()");
        let duplicate = r#"verus! {
    mod first { fn probe() -> (r: u64) ensures r == 1 { 1 } }
    mod second { fn probe() -> (r: u64) ensures r == 2 { 2 } }
}"#;
        let error = original_contract(duplicate, "probe")
            .unwrap_err()
            .to_string();
        assert!(error.contains("several function declarations"), "{error}");
        let qualified = r#"verus! {
    fn probe() {}
    mod inner { fn probe(x: u64) -> (r: u64) ensures r == x { x } }
}"#;
        let contract = original_contract(qualified, "inner_probe").unwrap();
        assert!(contract.contains("ensures r == x"), "{contract}");
        let unsupported = r#"struct holder {}
impl holder { fn probe() {} }
"#;
        assert!(original_contract(unsupported, "probe").is_err());
    }

    #[test]
    fn mutant_sources_use_the_parsed_contract() {
        let source = r#"verus! {
    // fn probe() {}
    fn probe(x: u64) -> (r: u64)
        ensures r == x
    {
        x
    }
}"#;
        let contract = original_contract(source, "probe").unwrap();
        let mutant = format!(
            "use verus_builtin::*;\nuse verus_builtin_macros::*;\nuse vstd::prelude::*;\n\nverus! {{\n\n{contract}{{\n        x\n}}\n\n}}\n"
        );
        assert!(mutant.contains("fn probe"), "{mutant}");
        assert!(mutant.contains("x : u64"), "{mutant}");
        assert!(mutant.contains("ensures r == x"), "{mutant}");
    }

    #[test]
    fn classification_marks_a_runtime_kill_that_both_provers_accept() {
        assert_eq!(
            classify("killed", "pass", "pass"),
            ("both-accept".to_owned(), "proof-blind-spot".to_owned())
        );
        assert_eq!(
            classify("survived", "fail", "pass"),
            ("verus-only".to_owned(), "none".to_owned())
        );
        assert_eq!(
            classify("killed", "pass", "translation"),
            ("unsupported".to_owned(), "unsupported".to_owned())
        );
        assert_eq!(
            classify("survived", "pass", "unknown"),
            ("inconclusive".to_owned(), "none".to_owned())
        );
    }
}
