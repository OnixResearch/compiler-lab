//! Compare the native Rust reference with the pinned JVM codegen backend.
//!
//! The lane runs the default conformance fixtures through both paths.
//! It records the backend build identities and every observed output.
//! The backend stays default-off and outside the default lanes.

use super::{CommonOptions, Outcome, Session, Toolchain, find_tool, hash_file, process_passed};
use crate::process::ProcessOutput;
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const SCHEMA: u32 = 1;
const PROFILE: &str = "jvm-rust-v1";
const TRUST: &str = concat!(
    "The lab compared a native Rust reference with the pinned rustc_codegen_jvm backend. ",
    "The backend, JVM, and native compiler stay trusted. ",
    "Matching output is a bounded differential check, not a compiler correctness proof."
);

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Path to the built cargo-jvm executable.
    #[arg(long)]
    pub cargo_jvm: PathBuf,
    /// Path to the rustc_codegen_jvm checkout.
    #[arg(long)]
    pub backend_root: PathBuf,
    /// Nightly toolchain pinned by the backend.
    #[arg(long, default_value = "nightly-2026-10-23")]
    pub jvm_toolchain: String,
    /// Native reference toolchain.
    #[arg(long, default_value = crate::PINNED_RUST)]
    pub native_toolchain: String,
}

struct CorpusCase {
    name: &'static str,
    source: &'static str,
    expected: &'static str,
    cross: bool,
}

const CASES: [CorpusCase; 10] = [
    CorpusCase {
        name: "aggregates",
        source: include_str!("conformance_fixtures/aggregates.rs"),
        expected: "aggregate:7:65:12:2.5\n",
        cross: false,
    },
    CorpusCase {
        name: "enums",
        source: include_str!("conformance_fixtures/enums.rs"),
        expected: "enums:3:12:34:41\n",
        cross: false,
    },
    CorpusCase {
        name: "generics",
        source: include_str!("conformance_fixtures/generics.rs"),
        expected: "generics:40:14:5\n",
        cross: false,
    },
    CorpusCase {
        name: "trait_objects",
        source: include_str!("conformance_fixtures/trait_objects.rs"),
        expected: "trait-objects:20:56:11\n",
        cross: false,
    },
    CorpusCase {
        name: "closures",
        source: include_str!("conformance_fixtures/closures.rs"),
        expected: "closures:8:12:closure:16\n",
        cross: false,
    },
    CorpusCase {
        name: "function_pointers",
        source: include_str!("conformance_fixtures/function_pointers.rs"),
        expected: "function-pointers:13:42:1:1\n",
        cross: false,
    },
    CorpusCase {
        name: "partial_moves_drop",
        source: include_str!("conformance_fixtures/partial_moves_drop.rs"),
        expected: "partial-moves-drop:first,last,second\n",
        cross: false,
    },
    CorpusCase {
        name: "constants_statics_ctfe",
        source: include_str!("conformance_fixtures/constants_statics_ctfe.rs"),
        expected: "constants-statics-ctfe:9:36:61:static\n",
        cross: false,
    },
    CorpusCase {
        name: "cross_crate_generics",
        source: include_str!("conformance_fixtures/cross_crate_generics.rs"),
        expected: "cross-crate-generics:40:14:11:3\n",
        cross: true,
    },
    CorpusCase {
        name: "drop_unwind",
        source: include_str!("conformance_fixtures/drop_unwind.rs"),
        expected: "drop-unwind:inner,outer\n",
        cross: false,
    },
];

const AUX_SOURCE: &str = include_str!("conformance_fixtures/generic_aux.rs");
const MANIFEST: &str = r#"[package]
name = "jvm-case"
version = "0.0.0"
edition = "2021"

[workspace]
"#;

#[derive(Debug, Serialize)]
struct CaseReport {
    name: &'static str,
    expected: &'static str,
    native_stdout: String,
    jvm_stdout: String,
    matched: bool,
    native_compile: Option<ProcessOutput>,
    native_execution: Option<ProcessOutput>,
    jvm_execution: Option<ProcessOutput>,
    error: Option<String>,
    outcome: Outcome,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    trust: &'static str,
    native: Option<Toolchain>,
    jvm_toolchain: String,
    cargo_jvm: PathBuf,
    cargo_jvm_blake3: Option<String>,
    backend_root: PathBuf,
    backend_dylib_blake3: Option<String>,
    runtime_jar_blake3: Option<String>,
    setup: Option<ProcessOutput>,
    cases: Vec<CaseReport>,
    outcome: Outcome,
    detail: Option<String>,
    passed: bool,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let report = match execute(&mut session, &options) {
        Ok(report) => report,
        Err(error) => Report {
            schema: SCHEMA,
            profile: PROFILE,
            trust: TRUST,
            native: None,
            jvm_toolchain: options.jvm_toolchain.clone(),
            cargo_jvm: options.cargo_jvm.clone(),
            cargo_jvm_blake3: None,
            backend_root: options.backend_root.clone(),
            backend_dylib_blake3: None,
            runtime_jar_blake3: None,
            setup: None,
            cases: Vec::new(),
            outcome: Outcome::from_error(&error),
            detail: Some(super::sentence(format!(
                "The JVM comparison failed: {error:#}"
            ))),
            passed: false,
        },
    };
    session.finish(&report, report.passed)
}

fn execute(session: &mut Session, options: &Options) -> Result<Report> {
    ensure!(
        options.cargo_jvm.is_file(),
        "The cargo-jvm executable is absent at {}",
        options.cargo_jvm.display()
    );
    let dylib = backend_dylib(&options.backend_root)?;
    let runtime = options
        .backend_root
        .join("runtime/build/libs/runtime-0.1.0.jar");
    ensure!(
        runtime.is_file(),
        "The JVM runtime jar is absent at {}",
        runtime.display()
    );
    let cargo_jvm = find_tool(&options.cargo_jvm.to_string_lossy())?;
    let cargo = find_tool("cargo")?;
    let native = Toolchain::resolve(session, &options.native_toolchain)?;
    let path = tool_path(&cargo_jvm)?;
    let setup = setup_backend(
        session,
        &cargo,
        &path,
        &options.jvm_toolchain,
        &options.backend_root,
    )?;
    let dylib_blake3 = hash_file(&dylib)?;
    let cargo_jvm_blake3 = hash_file(&options.cargo_jvm)?;
    let runtime_jar_blake3 = hash_file(&runtime)?;
    let mut cases = Vec::new();
    for fixture in &CASES {
        let directory = session.root.join(format!("corpus/{}", fixture.name));
        fs::create_dir_all(directory.join("src"))?;
        fs::write(directory.join("Cargo.toml"), MANIFEST)?;
        fs::write(directory.join("src/main.rs"), fixture.source)?;
        if fixture.cross {
            let aux = session.root.join("corpus/generic-aux");
            fs::create_dir_all(aux.join("src"))?;
            fs::write(
                aux.join("Cargo.toml"),
                "[package]\nname = \"generic_aux\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
            )?;
            fs::write(aux.join("src/lib.rs"), AUX_SOURCE)?;
            fs::write(
                directory.join("Cargo.toml"),
                format!(
                    "{MANIFEST}\n[dependencies]\ngeneric_aux = {{ path = \"../generic-aux\" }}\n"
                ),
            )?;
        }
        let case = run_case(
            session,
            fixture,
            &directory,
            &native,
            &cargo,
            &path,
            &options.jvm_toolchain,
        )?;
        cases.push(case);
    }
    ensure!(
        hash_file(&dylib)? == dylib_blake3,
        "The JVM backend dylib changed during the comparison"
    );
    ensure!(
        hash_file(&options.cargo_jvm)? == cargo_jvm_blake3,
        "The cargo-jvm executable changed during the comparison"
    );
    ensure!(
        hash_file(&runtime)? == runtime_jar_blake3,
        "The JVM runtime jar changed during the comparison"
    );
    let passed = cases.iter().all(|case| case.outcome == Outcome::Pass);
    let outcome = if passed {
        Outcome::Pass
    } else {
        cases
            .iter()
            .find(|case| case.outcome != Outcome::Pass)
            .map_or(Outcome::Unverified, |case| case.outcome)
    };
    let detail = if passed {
        Some(format!(
            "The JVM backend matched the native reference on all {} default conformance fixtures.",
            cases.len()
        ))
    } else {
        cases
            .iter()
            .find(|case| case.outcome != Outcome::Pass)
            .map(|case| {
                format!(
                    "The JVM backend did not match {} on the native reference.",
                    case.name
                )
            })
    };
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        trust: TRUST,
        native: Some(native),
        jvm_toolchain: options.jvm_toolchain.clone(),
        cargo_jvm,
        cargo_jvm_blake3: Some(cargo_jvm_blake3),
        backend_root: options.backend_root.clone(),
        backend_dylib_blake3: Some(dylib_blake3),
        runtime_jar_blake3: Some(runtime_jar_blake3),
        setup: Some(setup),
        cases,
        outcome,
        detail,
        passed,
    })
}

fn backend_dylib(root: &Path) -> Result<PathBuf> {
    let directory = root.join("target/release");
    for name in ["librustc_codegen_jvm.dylib", "librustc_codegen_jvm.so"] {
        let path = directory.join(name);
        if path.is_file() {
            return Ok(path);
        }
    }
    anyhow::bail!(
        "The JVM backend dylib is absent under {}",
        directory.display()
    )
}

fn tool_path(cargo_jvm: &Path) -> Result<std::ffi::OsString> {
    let parent = cargo_jvm
        .parent()
        .context("The cargo-jvm path has no parent directory")?;
    let mut directories = vec![parent.to_path_buf()];
    if let Some(path) = std::env::var_os("PATH") {
        directories.extend(std::env::split_paths(&path));
    }
    std::env::join_paths(directories).context("Construct the JVM tool PATH")
}

fn setup_backend(
    session: &mut Session,
    cargo: &Path,
    path: &std::ffi::OsStr,
    toolchain: &str,
    root: &Path,
) -> Result<ProcessOutput> {
    let mut command = Command::new(cargo);
    command
        .args(["jvm", "setup"])
        .arg(root)
        .env("RUSTUP_TOOLCHAIN", toolchain)
        .env("PATH", path);
    let output = session.run("jvm-setup", &mut command)?;
    ensure!(
        process_passed(&output),
        "The JVM backend setup failed with exit code {:?}",
        output.exit_code
    );
    Ok(output)
}

fn run_case(
    session: &mut Session,
    fixture: &CorpusCase,
    directory: &Path,
    native: &Toolchain,
    cargo: &Path,
    path: &std::ffi::OsStr,
    toolchain: &str,
) -> Result<CaseReport> {
    let native_binary = directory.join("native");
    let mut native_compile = if fixture.cross {
        let mut command = native.cargo_command();
        command
            .current_dir(directory)
            .args(["build", "--quiet"])
            .env("PATH", path);
        command
    } else {
        let mut command = native.rustc_command();
        command
            .args(["--edition=2021"])
            .arg(directory.join("src/main.rs"))
            .arg("-o")
            .arg(&native_binary);
        command
    };
    let compile = session.run(
        &format!("jvm-{}-native-compile", fixture.name),
        &mut native_compile,
    )?;
    let native_execution = if process_passed(&compile) {
        let binary = if fixture.cross {
            directory.join("target/debug/jvm-case")
        } else {
            native_binary
        };
        let mut command = Command::new(binary);
        Some(session.run(&format!("jvm-{}-native-run", fixture.name), &mut command)?)
    } else {
        None
    };
    let mut command = Command::new(cargo);
    command
        .current_dir(directory)
        .args(["jvm", "run"])
        .env("RUSTUP_TOOLCHAIN", toolchain)
        .env("PATH", path);
    let jvm_execution = session.run(&format!("jvm-{}-run", fixture.name), &mut command)?;
    let native_stdout = native_execution
        .as_ref()
        .map(|output| output.stdout.clone())
        .unwrap_or_default();
    let jvm_stdout = jvm_execution.stdout.clone();
    let matched = process_passed(&jvm_execution)
        && native_execution.as_ref().is_some_and(process_passed)
        && native_stdout == jvm_stdout
        && native_stdout == fixture.expected;
    let error = if !process_passed(&compile) {
        Some("The native reference did not compile.".to_owned())
    } else if !process_passed(&jvm_execution) {
        Some("The JVM backend did not run the fixture.".to_owned())
    } else if !matched {
        Some("The JVM output differs from the native reference.".to_owned())
    } else {
        None
    };
    let outcome = if matched {
        Outcome::Pass
    } else if !process_passed(&compile) {
        Outcome::from_process(&compile)
    } else {
        Outcome::Unverified
    };
    Ok(CaseReport {
        name: fixture.name,
        expected: fixture.expected,
        native_stdout,
        jvm_stdout,
        matched,
        native_compile: Some(compile),
        native_execution,
        jvm_execution: Some(jvm_execution),
        error,
        outcome,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corpus_holds_the_default_conformance_fixtures() {
        assert_eq!(CASES.len(), 10);
        assert!(
            CASES
                .iter()
                .any(|case| case.name == "cross_crate_generics" && case.cross)
        );
        assert!(CASES.iter().all(|case| case.expected.ends_with('\n')));
    }

    #[test]
    fn the_backend_dylib_path_names_the_built_library() {
        let root = Path::new("/tmp/backend");
        assert_eq!(
            backend_dylib(root).err().map(|error| error.to_string()),
            Some("The JVM backend dylib is absent under /tmp/backend/target/release".to_owned())
        );
    }
}
