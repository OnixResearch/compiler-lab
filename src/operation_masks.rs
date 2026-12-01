use anyhow::{Context, Result, ensure};
use clap::Args;
use compiler_lab::case::{
    Case, GenerationProfile, OperationMask, generate_with_mask, generate_with_profile,
    mutate, mutate_with_mask,
};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

const BINDING: &str = "operation-mask.json";

/// The shared mask options for `generate`, `run`, and `guided`.
#[derive(Args)]
pub(crate) struct Options {
    /// Select a comma-separated list from the versioned operation catalogue.
    #[arg(long, value_delimiter = ',', conflicts_with = "mask_seed")]
    operations: Vec<String>,
    /// Draw a subset with this unsigned seed.
    #[arg(long, requires = "mask_count")]
    mask_seed: Option<u64>,
    /// Select the number of operations in the drawn subset.
    #[arg(long, requires = "mask_seed")]
    mask_count: Option<usize>,
}

impl Options {
    /// Build the mask and reject a profile that cannot use it.
    pub(crate) fn select(self, profile: GenerationProfile) -> Result<Option<OperationMask>> {
        let mask = match (self.mask_seed, self.mask_count) {
            (Some(seed), Some(count)) => Some(OperationMask::draw(seed, count)?),
            (None, None) if self.operations.is_empty() => None,
            (None, None) => Some(OperationMask::from_names(self.operations)?),
            _ => anyhow::bail!("Supply the mask seed and count together"),
        };
        if let Some(mask) = &mask {
            mask.validate_profile(profile)?;
        }
        Ok(mask)
    }
}

/// Generate one case. A set mask never falls back to the unmasked generator.
pub(crate) fn generate(
    seed: u64,
    size: usize,
    profile: GenerationProfile,
    mask: Option<&OperationMask>,
) -> Result<Case> {
    match mask {
        Some(mask) => generate_with_mask(seed, size, profile, mask),
        None => Ok(generate_with_profile(seed, size, profile)),
    }
}

/// Mutate one case. A set mask never falls back to the unmasked mutator.
pub(crate) fn mutate_case(parent: &Case, seed: u64, mask: Option<&OperationMask>) -> Result<Case> {
    match mask {
        Some(mask) => mutate_with_mask(parent, seed, mask),
        None => mutate(parent, seed),
    }
}

/// The versioned identity of one masked trial.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    policy_version: u32,
    mask_sha256: String,
    trial_blake3: String,
}

impl Binding {
    pub(crate) fn mask_sha256(&self) -> &str {
        &self.mask_sha256
    }

    pub(crate) fn trial_blake3(&self) -> &str {
        &self.trial_blake3
    }
}

/// Bind the exact case bytes to the frozen mask.
pub(crate) fn bind(case: &Case, mask: &OperationMask) -> Result<Binding> {
    mask.validate_case(case)?;
    let mut hash = blake3::Hasher::new();
    hash.update(b"operation-mask-trial-v1\n");
    hash.update(mask.digest().as_bytes());
    hash.update(&serde_json::to_vec(case)?);
    Ok(Binding {
        policy_version: mask.policy_version(),
        mask_sha256: mask.digest().to_owned(),
        trial_blake3: hash.finalize().to_hex().to_string(),
    })
}

/// Write the binding beside a retained case and configuration.
pub(crate) fn save(directory: &Path, case: &Case, mask: Option<&OperationMask>) -> Result<()> {
    if let Some(mask) = mask {
        crate::lab::write_json(&directory.join(BINDING), &bind(case, mask)?)?;
    }
    Ok(())
}

/// Check that the saved binding matches the case and the selected mask.
pub(crate) fn validate(directory: &Path, case: &Case, mask: Option<&OperationMask>) -> Result<()> {
    let path = directory.join(BINDING);
    let Some(mask) = mask else {
        ensure!(
            !path.try_exists()?,
            "The operation mask is absent from the saved configuration"
        );
        return Ok(());
    };
    let bytes = fs::read(&path).with_context(|| {
        format!(
            "The saved operation mask binding is absent at {}",
            path.display()
        )
    })?;
    let saved: Binding =
        serde_json::from_slice(&bytes).context("Read the saved operation mask identity")?;
    ensure!(
        saved == bind(case, mask)?,
        "The saved case bytes, operation mask, or policy version differ"
    );
    Ok(())
}
