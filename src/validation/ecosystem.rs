//! Thin adapters for the Verus and Vermilion ecosystems.
//!
//! These commands drive pinned external runners. They do not encode proofs or
//! duplicate a verifier.

use super::{CommonOptions, Outcome, Session, hash_file, process_passed, tools};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(subcommand)]
    pub action: Action,
}

#[derive(Subcommand, Debug, Clone)]
pub enum Action {
    /// Run the Vermilion Verus against Lean verdict differential.
    Verdicts {
        /// Vermilion checkout that contains scripts/run_differential.py.
        #[arg(long)]
        vermilion_root: PathBuf,
        /// Python interpreter.
        #[arg(long, default_value = "python3")]
        python: String,
        /// Differential script relative to the Vermilion checkout.
        #[arg(long, default_value = "scripts/run_differential.py")]
        script: PathBuf,
        /// Vermilion emission mode.
        #[arg(long, default_value = "per-function")]
        emit_mode: String,
    },
    /// Run a verus-spec-check Cargo property harness.
    Specs {
        /// verus-spec-check project that contains Cargo.toml.
        #[arg(long)]
        spec_check: PathBuf,
        /// Cargo binary.
        #[arg(long, default_value = "cargo")]
        cargo: String,
    },
    /// Type-check a Rust corpus with a pinned Verus front end.
    Corpus {
        #[arg(long)]
        corpus: PathBuf,
        /// Verus binary. The command searches PATH when this option is absent.
        #[arg(long)]
        verus: Option<PathBuf>,
        /// Use the Verus standard library.
        #[arg(long)]
        vstd: bool,
        /// Maximum sources to check.
        #[arg(long, default_value_t = 64, value_parser = clap::value_parser!(u32).range(1..=1024))]
        limit: u32,
    },
}

#[derive(Debug, Serialize)]
struct RunnerReport {
    schema: u32,
    outcome: Outcome,
    runner: String,
    resolved: Option<String>,
    identity_blake3: Option<String>,
    exit_code: Option<i32>,
    detail: String,
}

#[derive(Debug, Serialize)]
struct CorpusSource {
    source: String,
    accepted: bool,
    exit_code: Option<i32>,
    diagnostic: Option<String>,
}

#[derive(Debug, Serialize)]
struct CorpusReport {
    schema: u32,
    outcome: Outcome,
    verus_version: String,
    verus_blake3: String,
    sources: Vec<CorpusSource>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write(
        "request.json",
        &serde_json::json!({
            "out": options.common.out,
            "toolchain": options.common.toolchain,
            "action": format!("{:?}", options.action),
            "timeout_ms": options.common.timeout_ms,
        }),
    )?;
    match options.action {
        Action::Verdicts {
            vermilion_root,
            python,
            script,
            emit_mode,
        } => verdicts(&mut session, &vermilion_root, &python, &script, &emit_mode),
        Action::Specs { spec_check, cargo } => specs(&mut session, &spec_check, &cargo),
        Action::Corpus {
            corpus,
            verus,
            vstd,
            limit,
        } => verus_corpus(&mut session, &corpus, verus.as_deref(), vstd, limit),
    }
}

fn unavailable(session: &Session, runner: &str, detail: &str) -> Result<bool> {
    session.finish(
        &RunnerReport {
            schema: 1,
            outcome: Outcome::Unavailable,
            runner: runner.to_owned(),
            resolved: None,
            identity_blake3: None,
            exit_code: None,
            detail: super::sentence(detail.to_owned()),
        },
        false,
    )
}

fn verdicts(
    session: &mut Session,
    root: &Path,
    python: &str,
    script: &Path,
    emit_mode: &str,
) -> Result<bool> {
    ensure!(!emit_mode.is_empty(), "The emission mode is empty");
    let script = root.join(script);
    if !script.is_file() {
        return unavailable(
            session,
            "vermilion-differential",
            &format!(
                "The differential script does not exist at {}",
                script.display()
            ),
        );
    }
    let python = match tools::locate(None, python) {
        Ok(python) => python,
        Err(error) => {
            return unavailable(session, "vermilion-differential", &format!("{error:#}"));
        }
    };
    let identity = hash_file(&script)?;
    let mut command = Command::new(&python);
    command
        .current_dir(root)
        .arg(&script)
        .args(["--emit-mode", emit_mode]);
    let output = session.run("vermilion-differential", &mut command)?;
    let outcome = if process_passed(&output) {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    session.finish(
        &RunnerReport {
            schema: 1,
            outcome,
            runner: "vermilion-differential".to_owned(),
            resolved: Some(script.display().to_string()),
            identity_blake3: Some(identity),
            exit_code: output.exit_code,
            detail: last_line(&output.stderr, &output.stdout),
        },
        outcome == Outcome::Pass,
    )
}

fn specs(session: &mut Session, root: &Path, cargo: &str) -> Result<bool> {
    let manifest = root.join("Cargo.toml");
    if !manifest.is_file() {
        return unavailable(
            session,
            "verus-spec-check",
            &format!("The spec harness has no manifest at {}", manifest.display()),
        );
    }
    let cargo = match tools::locate(None, cargo) {
        Ok(cargo) => cargo,
        Err(error) => {
            return unavailable(session, "verus-spec-check", &format!("{error:#}"));
        }
    };
    let mut command = Command::new(&cargo);
    command.current_dir(root).arg("test");
    let output = session.run("verus-spec-check", &mut command)?;
    let outcome = if process_passed(&output) {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    session.finish(
        &RunnerReport {
            schema: 1,
            outcome,
            runner: "verus-spec-check".to_owned(),
            resolved: Some(manifest.display().to_string()),
            identity_blake3: Some(hash_file(&manifest)?),
            exit_code: output.exit_code,
            detail: last_line(&output.stderr, &output.stdout),
        },
        outcome == Outcome::Pass,
    )
}

fn verus_corpus(
    session: &mut Session,
    corpus: &Path,
    verus: Option<&Path>,
    vstd: bool,
    limit: u32,
) -> Result<bool> {
    let verus = match tools::locate(verus, "verus") {
        Ok(verus) => verus,
        Err(error) => {
            return unavailable(session, "verus-corpus", &format!("{error:#}"));
        }
    };
    let raw_version = tools::version(session, "verus", &verus)?;
    let version = super::snapshots::parse_verus_version("probed", &raw_version)?;
    let mut sources = Vec::new();
    collect_sources(corpus, &mut sources)?;
    sources.sort();
    sources.truncate(limit as usize);
    ensure!(!sources.is_empty(), "The Verus corpus has no Rust sources");
    let mut entries = Vec::with_capacity(sources.len());
    let mut accepted = 0;
    for (index, source) in sources.iter().enumerate() {
        let mut command = Command::new(&verus);
        command.args(["--no-verify", "--crate-type=lib"]);
        if !vstd {
            command.args(["--no-vstd", "--cfg", "verus_no_vstd"]);
        }
        command.arg(source);
        let output = session.run(&format!("verus-corpus-{index:04}"), &mut command)?;
        let passed = process_passed(&output);
        if passed {
            accepted += 1;
        }
        entries.push(CorpusSource {
            source: source.display().to_string(),
            accepted: passed,
            exit_code: output.exit_code,
            diagnostic: (!passed).then(|| first_line(&output.stderr)),
        });
    }
    let passed = accepted == entries.len();
    let outcome = if passed { Outcome::Pass } else { Outcome::Fail };
    session.write(
        "corpus.json",
        &CorpusReport {
            schema: 1,
            outcome,
            verus_version: version,
            verus_blake3: hash_file(&verus)?,
            sources: entries,
        },
    )?;
    session.finish(
        &serde_json::json!({
            "schema": 1,
            "outcome": outcome,
            "corpus": "corpus.json",
            "source_count": sources.len(),
            "accepted": accepted,
        }),
        passed,
    )
}

pub(crate) fn collect_sources(directory: &Path, sources: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(directory)
        .with_context(|| format!("Read the Verus corpus at {}", directory.display()))?
    {
        let path = entry?.path();
        if path.is_dir() {
            let skip = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| matches!(name, "target" | ".git" | "generated"));
            if !skip {
                collect_sources(&path, sources)?;
            }
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            sources.push(path);
        }
    }
    Ok(())
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no diagnostic")
        .to_owned()
}

fn last_line(stderr: &str, stdout: &str) -> String {
    stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("no output")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corpus_collection_skips_generated_and_target() {
        let fixture =
            std::env::temp_dir().join(format!("compiler-lab-corpus-{}", std::process::id()));
        let _ = fs::remove_dir_all(&fixture);
        fs::create_dir_all(fixture.join("src")).expect("fixture");
        fs::create_dir_all(fixture.join("target")).expect("fixture");
        fs::write(fixture.join("src/probe.rs"), "").expect("fixture");
        fs::write(fixture.join("target/ignored.rs"), "").expect("fixture");
        let mut sources = Vec::new();
        collect_sources(&fixture, &mut sources).expect("walk corpus");
        assert_eq!(sources.len(), 1);
        assert!(sources[0].ends_with("src/probe.rs"));
        fs::remove_dir_all(fixture).expect("cleanup");
    }
}
