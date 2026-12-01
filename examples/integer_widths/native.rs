use anyhow::{Context, Result, ensure};
use compiler_lab::process::{ProcessStatus, run_command_with_capture_budget};
use compiler_lab::validation::{find_tool, hash_file};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

pub const FLAGS: &[&str] = &["--edition=2024", "--crate-name=integer_width_case", "-Copt-level=3"];
const TIMEOUT: Duration = Duration::from_secs(30);
const CAPTURE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub requested: String,
    path: PathBuf,
    resolved: PathBuf,
    blake3: String,
    version: String,
}

impl Tool {
    pub fn resolve(requested: &str) -> Result<Self> {
        let path = std::path::absolute(find_tool(requested)?)?;
        let version = capture(Command::new(&path).arg("-vV")).context("identify native Rust compiler")?;
        Ok(Self {
            requested: requested.to_owned(),
            resolved: fs::canonicalize(&path)?,
            blake3: hash_file(&path)?,
            path,
            version,
        })
    }

    pub fn run(&self, source: &str) -> Result<String> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("case.rs");
        let binary = directory.path().join(format!("case{}", std::env::consts::EXE_SUFFIX));
        fs::write(&path, source)?;
        capture(Command::new(&self.path).args(FLAGS).arg(path).arg("-o").arg(&binary))
            .context("compile native Rust case")?;
        capture(&mut Command::new(binary)).context("execute native Rust case")
    }
}

fn capture(command: &mut Command) -> Result<String> {
    let mut budget = CAPTURE_BYTES;
    let (output, truncated) = run_command_with_capture_budget(command, TIMEOUT, &mut budget)?;
    ensure!(!truncated, "native process output exceeds capture limit");
    ensure!(output.status == ProcessStatus::Success, "native process failed: {:?}\n{}", output.status, output.stderr);
    ensure!(output.stdout_utf8 != Some(false), "native process output is not UTF-8");
    Ok(output.stdout)
}
