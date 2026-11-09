//! Identity probes for the reused Aeneas toolchain binaries.

use super::{CommonOptions, Outcome, Session, hash_file};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Charon binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub charon: Option<PathBuf>,
    /// Eurydice binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub eurydice: Option<PathBuf>,
    /// Aeneas binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub aeneas: Option<PathBuf>,
    /// Scylla binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub scylla: Option<PathBuf>,
    /// Verus binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub verus: Option<PathBuf>,
    /// Vermilion checkout. The command records its path.
    #[arg(long)]
    pub vermilion: Option<PathBuf>,
    /// Lean binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub lean: Option<PathBuf>,
    /// Lake binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub lake: Option<PathBuf>,
    /// Z3 binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub z3: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct ToolReport {
    name: String,
    requested: String,
    resolved: Option<String>,
    available: bool,
    version: Option<String>,
    blake3: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    tools: Vec<ToolReport>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write(
        "request.json",
        &serde_json::json!({
            "out": options.common.out,
            "timeout_ms": options.common.timeout_ms,
            "charon": options.charon,
            "eurydice": options.eurydice,
            "aeneas": options.aeneas,
            "scylla": options.scylla,
            "verus": options.verus,
            "vermilion": options.vermilion,
            "lean": options.lean,
            "lake": options.lake,
            "z3": options.z3,
        }),
    )?;
    let mut tools = Vec::new();
    for (name, explicit) in [
        ("charon", options.charon),
        ("eurydice", options.eurydice),
        ("aeneas", options.aeneas),
        ("scylla", options.scylla),
        ("verus", options.verus),
        ("vermilion", options.vermilion.clone()),
        ("lean", options.lean),
        ("lake", options.lake),
        ("z3", options.z3),
    ] {
        if name == "vermilion" {
            tools.push(probe_checkout("vermilion", options.vermilion.as_deref()));
        } else {
            tools.push(probe(&mut session, name, explicit.as_deref()));
        }
    }
    let outcome = if tools.iter().all(|tool| tool.available) {
        Outcome::Pass
    } else {
        Outcome::Unavailable
    };
    let passed = outcome == Outcome::Pass;
    session.finish(
        &Report {
            schema: 1,
            outcome,
            tools,
        },
        passed,
    )
}

pub(crate) fn locate(explicit: Option<&Path>, name: &str) -> Result<PathBuf> {
    if let Some(path) = explicit {
        ensure!(
            path.is_file(),
            "{}",
            if path.exists() {
                format!(
                    "The {name} binary is not a regular file at {}",
                    path.display()
                )
            } else {
                format!("The {name} binary does not exist at {}", path.display())
            }
        );
        return Ok(path.to_path_buf());
    }
    let path = env::var_os("PATH").context("PATH is empty")?;
    for directory in env::split_paths(&path) {
        let candidate = directory.join(name);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    anyhow::bail!("The {name} binary is not on PATH and needs an explicit path")
}

pub(crate) fn version(session: &mut Session, name: &str, binary: &Path) -> Result<String> {
    let mut command = Command::new(binary);
    command.arg(if name == "aeneas" {
        "-version"
    } else {
        "--version"
    });
    let mut output = session.run(&format!("{name}-version"), &mut command)?;
    if !super::process_passed(&output) {
        let mut fallback = Command::new(binary);
        fallback.arg("version");
        output = session.run(&format!("{name}-version-fallback"), &mut fallback)?;
        ensure!(super::process_passed(&output), "The {name} version failed");
    }
    let version = output
        .stdout
        .lines()
        .chain(output.stderr.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join(" | ");
    ensure!(!version.is_empty(), "The {name} version is empty");
    Ok(version)
}

fn probe_checkout(name: &str, explicit: Option<&Path>) -> ToolReport {
    let requested = explicit
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| format!("checkout:{name}"));
    match explicit {
        Some(path) if path.is_dir() => ToolReport {
            name: name.to_owned(),
            requested,
            resolved: Some(path.display().to_string()),
            available: true,
            version: Some("checkout".to_owned()),
            blake3: None,
            error: None,
        },
        Some(_) => ToolReport {
            name: name.to_owned(),
            resolved: None,
            available: false,
            version: None,
            blake3: None,
            error: Some(format!(
                "The {name} checkout is not a directory at {requested}"
            )),
            requested,
        },
        None => ToolReport {
            name: name.to_owned(),
            requested,
            resolved: None,
            available: false,
            version: None,
            blake3: None,
            error: Some(format!("The {name} checkout is absent. Use --{name}")),
        },
    }
}

fn probe(session: &mut Session, name: &str, explicit: Option<&Path>) -> ToolReport {
    let requested = explicit
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| format!("PATH:{name}"));
    let resolved = match locate(explicit, name) {
        Ok(path) => path,
        Err(error) => {
            return ToolReport {
                name: name.to_owned(),
                requested,
                resolved: None,
                available: false,
                version: None,
                blake3: None,
                error: Some(format!("{error:#}")),
            };
        }
    };
    let blake3 = match hash_file(&resolved) {
        Ok(hash) => hash,
        Err(error) => {
            return ToolReport {
                name: name.to_owned(),
                requested,
                resolved: Some(resolved.display().to_string()),
                available: false,
                version: None,
                blake3: None,
                error: Some(format!("{error:#}")),
            };
        }
    };
    match version(session, name, &resolved) {
        Ok(version) => ToolReport {
            name: name.to_owned(),
            requested,
            resolved: Some(resolved.display().to_string()),
            available: true,
            version: Some(version),
            blake3: Some(blake3),
            error: None,
        },
        Err(error) => ToolReport {
            name: name.to_owned(),
            requested,
            resolved: Some(resolved.display().to_string()),
            available: true,
            version: None,
            blake3: Some(blake3),
            error: Some(format!("Version probe failed: {error:#}")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_missing_binary_is_unavailable() {
        let missing = Path::new("/definitely/not/a/compiler-lab-tool");
        assert!(locate(Some(missing), "charon").is_err());
    }

    #[test]
    fn path_search_returns_a_file() {
        let path = locate(None, "sh").expect("sh is on PATH");
        assert!(path.is_file());
    }
}
