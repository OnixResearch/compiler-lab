//! Shared source-closure helpers for the external RTL lanes.
//!
//! Each lane copies the supplied closure into its own run directory and
//! records one digest per file. A retained replay checks those digests.

use super::{Session, hash_file};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct BundleFile {
    pub role: String,
    pub candidate_index: usize,
    pub name: String,
    pub sha256: String,
}

/// A role name with a space before its candidate number.
fn role_label(role: &str) -> String {
    match role.strip_prefix("candidate") {
        Some(index) if !index.is_empty() => format!("candidate {index}"),
        _ => role.to_owned(),
    }
}

/// Copy one source closure into the run directory.
pub(super) fn source_copy(
    session: &mut Session,
    role: &str,
    paths: &[PathBuf],
) -> Result<Vec<PathBuf>> {
    let mut copies = Vec::with_capacity(paths.len());
    for (index, path) in paths.iter().enumerate() {
        ensure!(
            !path.as_os_str().is_empty(),
            "A {role} source path is empty"
        );
        ensure!(
            path.is_file(),
            "The {} source is not a file at {}",
            role_label(role),
            path.display()
        );
        let bytes = fs::read(path)
            .with_context(|| format!("Read the {role} source at {}", path.display()))?;
        let name = format!("{role}-{index:04}.v");
        let relative = format!("source/{role}/{name}");
        fs::create_dir_all(session.root.join("source").join(role))?;
        fs::write(session.root.join(&relative), &bytes)?;
        copies.push(session.root.join(relative));
    }
    ensure!(!copies.is_empty(), "The {role} source closure is absent");
    Ok(copies)
}

/// Record the digest of each retained source file for one role.
pub(super) fn retained_files(
    root: &Path,
    role: &str,
    candidate_index: usize,
    paths: &[PathBuf],
) -> Result<Vec<BundleFile>> {
    let mut files = Vec::with_capacity(paths.len());
    for index in 0..paths.len() {
        let name = format!("{role}-{index:04}.v");
        let relative = format!("source/{role}/{name}");
        let actual = root.join(&relative);
        ensure!(
            actual.is_file(),
            "The retained {role} source is absent at {}",
            actual.display()
        );
        files.push(BundleFile {
            role: role.to_owned(),
            candidate_index,
            name,
            sha256: hash_file(&actual)?,
        });
    }
    Ok(files)
}

/// Reject a retained source file whose bytes differ from its digest.
pub(super) fn verify_retained(root: &Path, files: &[BundleFile]) -> Result<()> {
    for file in files {
        let path = root.join("source").join(&file.role).join(&file.name);
        ensure!(
            hash_file(&path)? == file.sha256,
            "The retained source {} differs from its recorded digest",
            path.display()
        );
    }
    Ok(())
}

/// Digest one declared binding object as canonical JSON.
pub(super) fn binding(value: &impl Serialize) -> Result<String> {
    let mut digest = Sha256::new();
    digest.update(serde_json::to_vec(value)?);
    Ok(format!("{:x}", digest.finalize()))
}
