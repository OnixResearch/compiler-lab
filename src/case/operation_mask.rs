use super::{Case, GenerationProfile, Op, Random, Step};
use anyhow::{Result, ensure};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

const POLICY_VERSION: u32 = 1;

// Keep these names and their lexical order fixed for policy version 1.
const CATALOGUE_V1: [(&str, Op); 22] = [
    ("add", Op::Add),
    ("and", Op::And),
    ("byte_swap", Op::ByteSwap),
    ("leading_zeros", Op::LeadingZeros),
    ("mul", Op::Mul),
    ("or", Op::Or),
    ("pop_count", Op::PopCount),
    ("rotate_left", Op::RotateLeft),
    ("shl", Op::Shl),
    ("shr", Op::Shr),
    ("signed_div", Op::SignedDiv),
    ("signed_max", Op::SignedMax),
    ("signed_min", Op::SignedMin),
    ("signed_rem", Op::SignedRem),
    ("signed_shr", Op::SignedShr),
    ("sub", Op::Sub),
    ("trailing_zeros", Op::TrailingZeros),
    ("unsigned_div", Op::UnsignedDiv),
    ("unsigned_max", Op::UnsignedMax),
    ("unsigned_min", Op::UnsignedMin),
    ("unsigned_rem", Op::UnsignedRem),
    ("xor", Op::Xor),
];

/// A canonical, nonempty set of case operations. Use the digest to compare sets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OperationMask {
    policy_version: u32,
    operations: Vec<&'static str>,
    digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    mask_seed: Option<u64>,
    // This cache has no effect on the wire format, digest, or draw order.
    #[serde(skip)]
    membership: [bool; Op::ALL.len()],
}

impl OperationMask {
    /// Accept names in any order and match their case exactly.
    pub fn from_names(names: impl IntoIterator<Item = impl AsRef<str>>) -> Result<Self> {
        let mut operations = Vec::new();
        let mut membership = [false; Op::ALL.len()];
        for name in names {
            let name = name.as_ref();
            let index = CATALOGUE_V1
                .binary_search_by(|&(entry, _)| entry.cmp(name))
                .map_err(|_| anyhow::anyhow!("Unknown mask operation {name:?}"))?;
            let (canonical, op) = CATALOGUE_V1[index];
            ensure!(!membership[op as usize], "Duplicate mask operation {name:?}");
            membership[op as usize] = true;
            operations.push(canonical);
        }
        ensure!(!operations.is_empty(), "An operation mask must not be empty");
        operations.sort_unstable();
        let mut hash = Sha256::new();
        hash.update(b"operation-mask-v1\n");
        for name in &operations {
            hash.update(name.as_bytes());
            hash.update(b"\n");
        }
        Ok(Self {
            policy_version: POLICY_VERSION,
            operations,
            digest: format!("{:x}", hash.finalize()),
            mask_seed: None,
            membership,
        })
    }

    /// Draw exactly `count` operations without replacement from the version 1 catalogue.
    pub fn draw(seed: u64, count: usize) -> Result<Self> {
        ensure!(
            (1..=CATALOGUE_V1.len()).contains(&count),
            "Operation mask size must be 1..={}",
            CATALOGUE_V1.len()
        );
        let mut entries = CATALOGUE_V1;
        let mut random = Random(seed ^ 0x6f70_6d61_736b_7631);
        for index in 0..count {
            let bound = (entries.len() - index) as u64;
            let threshold = bound.wrapping_neg() % bound;
            let offset = loop {
                let word = random.next();
                if word >= threshold {
                    break (word % bound) as usize;
                }
            };
            entries.swap(index, index + offset);
        }
        let mut mask = Self::from_names(entries[..count].iter().map(|&(name, _)| name))?;
        mask.mask_seed = Some(seed);
        Ok(mask)
    }

    pub fn full() -> Self {
        Self::from_names(CATALOGUE_V1.iter().map(|&(name, _)| name))
            .expect("The version 1 catalogue is valid")
    }

    pub fn policy_version(&self) -> u32 {
        self.policy_version
    }

    pub fn names(&self) -> &[&'static str] {
        &self.operations
    }

    /// SHA-256 of `operation-mask-v1\n` and each sorted name followed by a newline.
    /// The digest excludes the seed so that an explicit list has the same identity.
    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub fn mask_seed(&self) -> Option<u64> {
        self.mask_seed
    }

    pub fn contains(&self, op: Op) -> bool {
        self.membership[op as usize]
    }

    pub(super) fn allows_step(&self, step: &Step) -> bool {
        match *step {
            Step::Scalar { op, .. } | Step::Loop { op, .. } | Step::Narrow { op, .. } => {
                self.contains(op)
            }
            Step::Branch { then_op, else_op, .. } => self.contains(then_op) && self.contains(else_op),
            Step::Switch { ref cases, default } => {
                self.contains(default.0) && cases.iter().all(|&(_, op, _)| self.contains(op))
            }
            Step::Save { .. } | Step::Load { .. } | Step::Store { .. } => true,
        }
    }

    /// Check the profile before the campaign starts.
    pub fn validate_profile(&self, profile: GenerationProfile) -> Result<()> {
        ensure!(
            profile == GenerationProfile::ScalarV2,
            "Operation masks require scalar-v2"
        );
        Ok(())
    }

    /// Check the case bounds and all operations, even on paths that no input takes.
    pub fn validate_case(&self, case: &Case) -> Result<()> {
        case.validate()?;
        for (index, step) in case.steps.iter().enumerate() {
            ensure!(
                self.allows_step(step),
                "Step {index} includes an operation outside mask {}",
                self.digest()
            );
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for OperationMask {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Record {
            policy_version: u32,
            operations: Vec<String>,
            digest: String,
            mask_seed: Option<u64>,
        }

        use serde::de::Error;
        let record = Record::deserialize(deserializer)?;
        if record.policy_version != POLICY_VERSION {
            return Err(D::Error::custom("Unsupported operation mask policy version"));
        }
        if record.operations.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(D::Error::custom("Operation mask names must be unique and sorted"));
        }
        let mut mask = Self::from_names(record.operations).map_err(D::Error::custom)?;
        if mask.digest != record.digest {
            return Err(D::Error::custom("Operation mask digest does not match its names"));
        }
        // A replay reads the recorded set. It does not repeat a draw.
        mask.mask_seed = record.mask_seed;
        Ok(mask)
    }
}

#[cfg(test)]
mod tests;
