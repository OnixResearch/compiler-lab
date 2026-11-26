//! Bounded ast-grep rule loading, scans, and single-edit application.
//!
//! The engine identity is the caller's executable. A rule identity binds its
//! file digest. A match keeps byte ranges, text, replacement bytes, and captures.

use super::{Session, hash_file};
use crate::process::ProcessStatus;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub(crate) struct Rule {
    pub id: String,
    pub path: PathBuf,
    pub blake3: String,
    pub language: String,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub(crate) struct Offset {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Match {
    pub range: Range,
    #[serde(default)]
    pub file: Option<PathBuf>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub replacement: Option<String>,
    #[serde(default, rename = "replacementOffsets")]
    pub replacement_offsets: Option<Offset>,
    #[serde(default, rename = "metaVariables")]
    pub meta_variables: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Range {
    #[serde(rename = "byteOffset")]
    pub byte_offset: Offset,
}

/// Load the `.yml` rules in one directory. Each rule must name an id and language.
pub(crate) fn load_rules(root: &Path) -> Result<Vec<Rule>> {
    ensure!(
        root.is_dir(),
        "The ast-grep rule directory is absent at {}",
        root.display()
    );
    let mut rules = Vec::new();
    for entry in fs::read_dir(root)
        .with_context(|| format!("Read the ast-grep rule directory at {}", root.display()))?
    {
        let path = entry?.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("yml") {
            continue;
        }
        let text = fs::read_to_string(&path)
            .with_context(|| format!("Read the ast-grep rule at {}", path.display()))?;
        let id = text
            .lines()
            .find_map(|line| line.strip_prefix("id:"))
            .map(|value| value.trim().trim_matches('"').to_owned())
            .with_context(|| format!("The ast-grep rule has no id: {}", path.display()))?;
        ensure!(!id.is_empty(), "An ast-grep rule id is empty");
        let language = text
            .lines()
            .find_map(|line| line.strip_prefix("language:"))
            .map(|value| value.trim().trim_matches('"').to_owned())
            .with_context(|| format!("The ast-grep rule has no language: {}", path.display()))?;
        ensure!(!language.is_empty(), "An ast-grep rule language is empty");
        ensure!(
            !rules.iter().any(|existing: &Rule| existing.id == id),
            "The ast-grep rule id repeats: {id}"
        );
        rules.push(Rule {
            id,
            blake3: hash_file(&path)?,
            path,
            language,
        });
    }
    rules.sort_by(|left, right| left.id.cmp(&right.id));
    ensure!(
        !rules.is_empty(),
        "No ast-grep rules exist under {}",
        root.display()
    );
    Ok(rules)
}

/// Scan one file or directory with one rule under the session bounds.
pub(crate) fn scan(
    session: &mut Session,
    exe: &Path,
    rule: &Path,
    source: &Path,
    label: &str,
) -> Result<Vec<Match>> {
    let mut command = Command::new(exe);
    command
        .args(["scan", "--rule"])
        .arg(rule)
        .args(["--json"])
        .arg(source);
    let output = session.run(&format!("ast-grep-{label}"), &mut command)?;
    if matches!(
        output.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit
    ) {
        bail!(
            "The ast-grep scan exceeded its budget for {}",
            source.display()
        );
    }
    ensure!(
        matches!(
            output.status,
            ProcessStatus::Success | ProcessStatus::Failure
        ),
        "The ast-grep scan failed: {}",
        output.stderr.lines().next().unwrap_or("no output")
    );
    let text = output.stdout.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(text)
        .with_context(|| format!("Decode ast-grep output for {}", source.display()))
}

/// Replace one checked byte range and keep the surrounding source bytes.
pub(crate) fn apply(source: &str, start: usize, end: usize, replacement: &str) -> Result<String> {
    ensure!(
        start <= end && end <= source.len(),
        "The ast-grep replacement range is outside the source"
    );
    ensure!(
        source.is_char_boundary(start) && source.is_char_boundary(end),
        "The ast-grep replacement range splits a UTF-8 character"
    );
    let mut updated = String::with_capacity(source.len() + replacement.len());
    updated.push_str(&source[..start]);
    updated.push_str(replacement);
    updated.push_str(&source[end..]);
    Ok(updated)
}
