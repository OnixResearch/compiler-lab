//! Install kernel-checked sequence lemmas in an isolated Vermilion workspace.

use super::hash_file;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

const SUPPORT: &str = include_str!("repair_support/Sequence.lean");
const INTEGER: &str = include_str!("repair_support/Integer.lean");
const SMOKE: &str = include_str!("repair_support/Smoke.lean");
const PROOF_STRATEGY: &str = include_str!("repair_support/vermilion-opaque-first.patch");
const ADAPTER: &str = include_str!("repair_support/vermilion-stable-resolution.patch");
const NATIVE_EFFECTS: &str = include_str!("repair_support/vermilion-native-effects.patch");
const INTEGER_BOUNDS: &str = include_str!("repair_support/vermilion-integer-bounds.patch");
const SUPPORT_PATH: &str = "lean/Vermilion/RepairSupport.lean";
const INTEGER_PATH: &str = "lean/Vermilion/RepairInteger.lean";
const SMOKE_PATH: &str = ".vermilion/repair-support-smoke.lean";
const PROOF_STRATEGY_PATH: &str = ".vermilion/repair-proof-strategy.patch";
const ADAPTER_PATH: &str = ".vermilion/repair-stable-resolution.patch";
const NATIVE_EFFECTS_PATH: &str = ".vermilion/repair-native-effects.patch";
const INTEGER_BOUNDS_PATH: &str = ".vermilion/repair-integer-bounds.patch";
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
    pub integer_source: &'static str,
    pub integer_support: SourceEvidence,
    pub proof_strategy_source: &'static str,
    pub proof_strategy_patch: SourceEvidence,
    pub adapter_source: &'static str,
    pub adapter_patch: SourceEvidence,
    pub native_effects_source: &'static str,
    pub native_effects_patch: SourceEvidence,
    pub integer_bounds_source: &'static str,
    pub integer_bounds_patch: SourceEvidence,
    pub smoke: SourceEvidence,
    pub import_root: SourceEvidence,
    pub upstream_import_root_blake3: String,
    pub upstream_dependencies: Vec<SourceEvidence>,
    pub upstream_lemmas: &'static [&'static str],
    pub theorems: &'static [&'static str],
    pub smoke_command: &'static str,
}

/// Call this function before checker identity capture and any Lean build.
/// The caller supplies an isolated workspace with writable local build outputs.
pub(super) fn prepare(checker_root: &Path) -> Result<SupportEvidence> {
    let root = fs::canonicalize(checker_root).with_context(|| {
        format!(
            "The isolated checker workspace is absent at {}",
            checker_root.display()
        )
    })?;
    let obligations_path = writable_path(&root, OBLIGATIONS_PATH)?;
    let obligations = fs::read_to_string(&obligations_path).with_context(|| {
        format!(
            "Cannot read the Vermilion obligations import root {}",
            obligations_path.display()
        )
    })?;
    let upstream_obligations = obligations.strip_prefix(IMPORT).unwrap_or(&obligations);
    ensure!(
        upstream_obligations.starts_with("import Vermilion.Metadata\n"),
        "The Vermilion obligations import root has an incompatible format"
    );
    let upstream_dependencies = [
        "lean/Vermilion/Prelude.lean",
        "lean/Vermilion/Vstd/Seq.lean",
        "lean/Vermilion/Vstd/SeqLib.lean",
        "lean-toolchain",
        "lakefile.lean",
        "lake-manifest.json",
    ]
    .into_iter()
    .map(|path| evidence(&root, path))
    .collect::<Result<Vec<_>>>()?;

    install(&root, INTEGER_PATH, INTEGER)?;
    install(&root, SUPPORT_PATH, SUPPORT)?;
    install(&root, SMOKE_PATH, SMOKE)?;
    install(&root, PROOF_STRATEGY_PATH, PROOF_STRATEGY)?;
    install(&root, ADAPTER_PATH, ADAPTER)?;
    install(&root, NATIVE_EFFECTS_PATH, NATIVE_EFFECTS)?;
    install(&root, INTEGER_BOUNDS_PATH, INTEGER_BOUNDS)?;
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
        schema: 6,
        source: "src/validation/repair_support/Sequence.lean",
        support: evidence(&root, SUPPORT_PATH)?,
        integer_source: "src/validation/repair_support/Integer.lean",
        integer_support: evidence(&root, INTEGER_PATH)?,
        proof_strategy_source: "src/validation/repair_support/vermilion-opaque-first.patch",
        proof_strategy_patch: evidence(&root, PROOF_STRATEGY_PATH)?,
        adapter_source: "src/validation/repair_support/vermilion-stable-resolution.patch",
        adapter_patch: evidence(&root, ADAPTER_PATH)?,
        native_effects_source: "src/validation/repair_support/vermilion-native-effects.patch",
        native_effects_patch: evidence(&root, NATIVE_EFFECTS_PATH)?,
        integer_bounds_source: "src/validation/repair_support/vermilion-integer-bounds.patch",
        integer_bounds_patch: evidence(&root, INTEGER_BOUNDS_PATH)?,
        smoke: evidence(&root, SMOKE_PATH)?,
        import_root: evidence(&root, OBLIGATIONS_PATH)?,
        upstream_import_root_blake3: blake3::hash(upstream_obligations.as_bytes())
            .to_hex()
            .to_string(),
        upstream_dependencies,
        upstream_lemmas: &[
            "Vermilion.Seq.len_nonneg",
            "Vermilion.Seq.len_push",
            "Vermilion.Seq.index_push_last",
            "Vermilion.Seq.len_dropLast",
            "Vermilion.Seq.len_subrange",
            "Vermilion.Seq.index_subrange",
            "Vermilion.Seq.subrange_all",
            "Vermilion.Seq.subrange_push",
            "Vermilion.Seq.len_update",
            "Vermilion.Seq.index_update_same",
            "Vermilion.Seq.index_update_other",
            "List.take_take",
            "Nat.two_pow_pred_add_two_pow_pred",
            "Nat.pow_le_pow_right",
            "Int.emod_eq_of_lt",
            "Int.ediv_nonneg",
            "Int.ediv_le_self",
            "Int.add_emod_right",
        ],
        theorems: &[
            "Vermilion.Seq.len_pos_iff_ne_zero",
            "Vermilion.Seq.dropLast_subrange_zero_succ",
            "Vermilion.Seq.last_subrange_zero_succ",
            "Vermilion.Seq.last_push",
            "Vermilion.Seq.reflection_of_three_regions",
            "Vermilion.Seq.forall_index_push",
            "Vermilion.emod_ediv_emod_of_bounds",
            "Vermilion.sclip_of_inSignedRange",
            "Vermilion.inSignedRange_mono",
        ],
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
            "lean/Vermilion/Prelude.lean",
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
