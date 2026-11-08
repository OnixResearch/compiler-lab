//! Copy the crate inputs that `include_str!` and `include_bytes!` name.
//!
//! The self-test probe and the coverage fixture each need the same set.
//! One list serves both, so a new asset cannot reach only one of them.

use anyhow::{Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Files that the crate reads from the repository root.
const FILES: [&str; 3] = ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml"];

/// Assets outside `src` and `tests` that the crate reads.
const ASSETS: [&str; 3] = [
    "nix/setup-riscv-proof.py",
    "nix/wasm-proof.nix",
    "nix/riscv-proof-current",
];

/// Copy `src`, `tests`, the root files, and the assets into `destination`.
pub(crate) fn copy(original: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination).with_context(|| format!("Create {}", destination.display()))?;
    for name in FILES {
        fs::copy(original.join(name), destination.join(name))
            .with_context(|| format!("Copy {name}"))?;
    }
    for directory in ["src", "tests"] {
        copy_tree(&original.join(directory), &destination.join(directory))?;
    }
    for asset in ASSETS {
        let source = original.join(asset);
        let target = destination.join(asset);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::symlink_metadata(&source)
            .with_context(|| format!("Read build input {}", source.display()))?
            .is_dir()
        {
            copy_tree(&source, &target)?;
        } else {
            fs::copy(&source, &target).with_context(|| format!("Copy {asset}"))?;
        }
    }
    Ok(())
}

fn copy_tree(original: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    let mut entries = fs::read_dir(original)
        .with_context(|| format!("Read {}", original.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path: PathBuf = entry.path();
        let target = destination.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            anyhow::bail!("Build input links are not supported: {}", path.display());
        }
        if kind.is_dir() {
            copy_tree(&path, &target)?;
        } else {
            fs::copy(&path, &target).with_context(|| format!("Copy {}", path.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `include_str!` and `include_bytes!` path must lie inside the copied set.
    #[test]
    fn every_included_asset_lies_inside_the_copy_set() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut missing = Vec::new();
        let mut scanned = 0_usize;
        for source in rust_sources(&root.join("src")) {
            let text = fs::read_to_string(&source).unwrap();
            let parent = source.parent().unwrap();
            for marker in ["include_str!(\"", "include_bytes!(\""] {
                for (start, _) in text.match_indices(marker) {
                    let rest = &text[start + marker.len()..];
                    let name = &rest[..rest.find('"').expect("The include closes its path")];
                    scanned += 1;
                    // Resolve `..` first. A lexical path such as `src/../docs` would name `src`.
                    let resolved = parent.join(name).canonicalize().unwrap();
                    let relative = resolved.strip_prefix(root).unwrap_or(&resolved);
                    if !inside(&relative.to_string_lossy()) {
                        missing.push(relative.display().to_string());
                    }
                }
            }
        }
        // A scan that found nothing would pass, so assert that it saw the crate assets.
        assert!(scanned > 100, "The include scan saw only {scanned} paths");
        assert!(
            missing.is_empty(),
            "These assets are not in the copy set: {missing:?}"
        );
    }

    fn inside(relative: &str) -> bool {
        FILES
            .iter()
            .chain(ASSETS.iter())
            .any(|name| relative == *name || relative.starts_with(&format!("{name}/")))
            || ["src/", "tests/"]
                .iter()
                .any(|name| relative.starts_with(name))
    }

    fn rust_sources(directory: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.extend(rust_sources(&path));
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
        found
    }
}
