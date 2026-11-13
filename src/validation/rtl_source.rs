//! Shared retained-file helpers for the external RTL lanes.
//!
//! Each lane copies the supplied source closure into its run directory.
//! Replay and comparison check retained paths and file digests.

use super::{Session, hash_file};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Component, Path, PathBuf};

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

/// A canonical bundle root for retained-file reads.
pub(super) struct BundleRoot {
    root: PathBuf,
}

impl BundleRoot {
    pub(super) fn new(root: &Path) -> Result<Self> {
        let root = root
            .canonicalize()
            .with_context(|| format!("Resolve the retained bundle {}", root.display()))?;
        Ok(Self { root })
    }

    pub(super) fn file(&self, relative: impl AsRef<Path>) -> Result<PathBuf> {
        let relative = relative.as_ref();
        ensure!(
            !relative.as_os_str().is_empty()
                && relative
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
            "The retained path {} is not a normal relative file path.",
            relative.display()
        );
        let path = self.root.join(relative);
        let resolved = path
            .canonicalize()
            .with_context(|| format!("Resolve the retained file {}", path.display()))?;
        ensure!(
            resolved.starts_with(&self.root),
            "The retained file {} resolves outside its bundle {}.",
            path.display(),
            self.root.display()
        );
        ensure!(
            resolved.is_file(),
            "The retained path {} is not a file.",
            path.display()
        );
        Ok(resolved)
    }

    pub(super) fn verify_file(&self, relative: impl AsRef<Path>, expected: &str) -> Result<()> {
        let path = self.file(relative)?;
        ensure!(
            hash_file(&path)? == expected,
            "The retained file {} differs from its recorded digest",
            path.display()
        );
        Ok(())
    }

    pub(super) fn verify_sources(
        &self,
        reference: &[BundleFile],
        candidate: &[BundleFile],
    ) -> Result<()> {
        ensure!(
            !reference.is_empty(),
            "The retained reference source inventory is empty."
        );
        for file in reference.iter().chain(candidate) {
            self.verify_file(
                Path::new("source").join(&file.role).join(&file.name),
                &file.sha256,
            )?;
        }
        Ok(())
    }
}

/// Digest one declared binding object as canonical JSON.
pub(super) fn binding(value: &impl Serialize) -> Result<String> {
    let mut digest = Sha256::new();
    digest.update(serde_json::to_vec(value)?);
    Ok(format!("{:x}", digest.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_paths_cannot_name_parent_or_absolute_files() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("bundle");
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("nested")).unwrap();
        fs::write(root.join("inside.v"), "module inside; endmodule\n").unwrap();
        fs::write(
            directory.path().join("outside.v"),
            "module outside; endmodule\n",
        )
        .unwrap();
        let bundle = BundleRoot::new(&root).unwrap();
        for path in [
            PathBuf::new(),
            PathBuf::from("../outside.v"),
            PathBuf::from("nested/../inside.v"),
            root.join("inside.v"),
        ] {
            assert!(bundle.file(&path).is_err(), "{}", path.display());
        }
    }
}
