//! Install kernel-checked sequence lemmas in an isolated Vermilion workspace.

use super::hash_file;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

const SUPPORT: &str = include_str!("repair_support/Sequence.lean");
const SMOKE: &str = include_str!("repair_support/Smoke.lean");
const SUPPORT_PATH: &str = "lean/Vermilion/RepairSupport.lean";
const SMOKE_PATH: &str = ".vermilion/repair-support-smoke.lean";
const OBLIGATIONS_PATH: &str = "lean/Vermilion/Obligations.lean";
const IMPORT: &str = "import Vermilion.RepairSupport\n";

#[derive(Debug, Serialize)]
pub(super) struct SourceEvidence {
    pub path: PathBuf,
    pub blake3: String,
}

#[derive(Debug, Serialize)]
pub(super) struct SupportEvidence {
    pub schema: u32,
    pub source: &'static str,
    pub support: SourceEvidence,
    pub smoke: SourceEvidence,
    pub import_root: SourceEvidence,
    pub upstream_import_root_blake3: String,
    pub upstream_dependencies: Vec<SourceEvidence>,
    pub upstream_lemmas: [&'static str; 2],
    pub theorems: [&'static str; 1],
    pub smoke_command: &'static str,
}

/// Call this function before checker identity capture and any Lean build.
/// The caller supplies an isolated workspace with writable local build outputs.
pub(super) fn prepare(checker_root: &Path) -> Result<SupportEvidence> {
    let root = fs::canonicalize(checker_root).context("Resolve the isolated checker workspace")?;
    let obligations_path = writable_path(&root, OBLIGATIONS_PATH)?;
    let obligations = fs::read_to_string(&obligations_path)
        .context("Read the Vermilion obligations import root")?;
    let upstream_obligations = obligations.strip_prefix(IMPORT).unwrap_or(&obligations);
    ensure!(
        upstream_obligations.starts_with("import Vermilion.Metadata\n"),
        "The Vermilion obligations import root has an incompatible format"
    );
    let upstream_dependencies = [
        "lean/Vermilion/Vstd/Seq.lean",
        "lean/Vermilion/Vstd/SeqLib.lean",
        "lean-toolchain",
        "lakefile.lean",
        "lake-manifest.json",
    ]
    .into_iter()
    .map(|path| evidence(&root, path))
    .collect::<Result<Vec<_>>>()?;

    install(&root, SUPPORT_PATH, SUPPORT)?;
    install(&root, SMOKE_PATH, SMOKE)?;
    if !obligations.starts_with(IMPORT) {
        fs::write(&obligations_path, format!("{IMPORT}{obligations}"))
            .context("Install the reusable Lean support import")?;
    }

    // The runner caches build freshness and absolute workspace import paths.
    for relative in [".vermilion/lake-build-stamp", ".vermilion/lean-path"] {
        let cache = writable_path(&root, relative)?;
        if cache.exists() {
            fs::remove_file(cache).context("Invalidate the isolated Lean workspace cache")?;
        }
    }

    Ok(SupportEvidence {
        schema: 1,
        source: "src/validation/repair_support/Sequence.lean",
        support: evidence(&root, SUPPORT_PATH)?,
        smoke: evidence(&root, SMOKE_PATH)?,
        import_root: evidence(&root, OBLIGATIONS_PATH)?,
        upstream_import_root_blake3: blake3::hash(upstream_obligations.as_bytes())
            .to_hex()
            .to_string(),
        upstream_dependencies,
        upstream_lemmas: ["Vermilion.Seq.len_nonneg", "Vermilion.Seq.len_dropLast"],
        theorems: ["Vermilion.Seq.len_pos_iff_ne_zero"],
        smoke_command: "lake build Vermilion.Obligations && lake env lean .vermilion/repair-support-smoke.lean",
    })
}

fn evidence(root: &Path, relative: &str) -> Result<SourceEvidence> {
    Ok(SourceEvidence {
        path: PathBuf::from(relative),
        blake3: hash_file(&root.join(relative))?,
    })
}

fn install(root: &Path, relative: &str, source: &str) -> Result<()> {
    let path = writable_path(root, relative)?;
    if path.exists() {
        ensure!(
            fs::read(&path)? == source.as_bytes(),
            "A different support source exists at {}",
            path.display()
        );
        return Ok(());
    }
    fs::create_dir_all(path.parent().context("The support source has no parent")?)?;
    fs::write(&path, source).with_context(|| format!("Install Lean support at {}", path.display()))
}

fn writable_path(root: &Path, relative: &str) -> Result<PathBuf> {
    let mut path = root.to_path_buf();
    for component in Path::new(relative).components() {
        ensure!(
            matches!(component, std::path::Component::Normal(_)),
            "The support path must be relative"
        );
        path.push(component);
        match fs::symlink_metadata(&path) {
            Ok(metadata) => ensure!(
                !metadata.file_type().is_symlink(),
                "The writable support path must not contain symlinks: {}",
                path.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("Read the support path metadata"),
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker() -> tempfile::TempDir {
        let directory = tempfile::tempdir().unwrap();
        for path in [
            "lean/Vermilion/Vstd/Seq.lean",
            "lean/Vermilion/Vstd/SeqLib.lean",
            "lean-toolchain",
            "lakefile.lean",
            "lake-manifest.json",
        ] {
            let destination = directory.path().join(path);
            fs::create_dir_all(destination.parent().unwrap()).unwrap();
            fs::write(destination, "fixture\n").unwrap();
        }
        fs::write(
            directory.path().join(OBLIGATIONS_PATH),
            "import Vermilion.Metadata\nimport Vermilion.Types\n",
        )
        .unwrap();
        directory
    }

    #[test]
    fn preparation_is_idempotent_and_invalidates_workspace_caches() {
        let directory = checker();
        let first = prepare(directory.path()).unwrap();
        let stamp = directory.path().join(".vermilion/lake-build-stamp");
        fs::write(&stamp, "").unwrap();
        let lean_path = directory.path().join(".vermilion/lean-path");
        fs::write(&lean_path, "/shared/checker/.lake/build/lib/lean").unwrap();
        let second = prepare(directory.path()).unwrap();
        assert!(!stamp.exists());
        assert!(!lean_path.exists());
        assert_eq!(first.support.blake3, second.support.blake3);
        assert_eq!(first.import_root.blake3, second.import_root.blake3);
        assert_eq!(
            first.upstream_import_root_blake3,
            second.upstream_import_root_blake3
        );
        let root = fs::read_to_string(directory.path().join(OBLIGATIONS_PATH)).unwrap();
        assert_eq!(root.matches(IMPORT).count(), 1);
    }

    #[test]
    fn preparation_rejects_a_conflicting_support_source() {
        let directory = checker();
        fs::write(directory.path().join(SUPPORT_PATH), "different\n").unwrap();
        assert!(prepare(directory.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn preparation_rejects_a_shared_lean_directory() {
        let directory = checker();
        let shared = tempfile::tempdir().unwrap();
        fs::rename(directory.path().join("lean"), shared.path().join("lean")).unwrap();
        std::os::unix::fs::symlink(shared.path().join("lean"), directory.path().join("lean"))
            .unwrap();
        assert!(prepare(directory.path()).is_err());
    }
}
