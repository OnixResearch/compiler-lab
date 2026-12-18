//! Separate public feedback from private, entropy-derived score inputs.
use super::{digest, semantic_identity};
use crate::case::{Case, MAX_INPUTS};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Partition {
    pub schema: u32,
    pub semantic_identity: String,
    pub feedback_identity: String,
    pub scored_identity: String,
    pub attempt_budget: u32,
    pub feedback_budget: u32,
    pub feedback_policy: String,
    pub selection: String,
}

pub fn identity(cases: &[Case]) -> Result<String> {
    Ok(digest(&serde_json::to_vec(cases)?))
}

impl Partition {
    pub fn create(
        feedback: Vec<Case>,
        attempt_budget: u32,
        feedback_budget: u32,
    ) -> Result<Export> {
        let mut entropy = fs::File::open("/dev/urandom")?;
        Self::create_with_entropy(feedback, attempt_budget, feedback_budget, &mut entropy)
    }

    fn create_with_entropy(
        feedback: Vec<Case>,
        attempt_budget: u32,
        feedback_budget: u32,
        entropy: &mut impl Read,
    ) -> Result<Export> {
        ensure!(attempt_budget > 0, "The attempt budget must exceed zero");
        ensure!(!feedback.is_empty(), "The feedback set is empty");
        let semantic_id = semantic_identity(&feedback[0])?;
        let forbidden: BTreeSet<_> = feedback
            .iter()
            .flat_map(|case| case.inputs.iter().copied())
            .collect();
        let mut scored = Vec::with_capacity(feedback.len());
        let mut entropy_bytes = [0u8; 16 * MAX_INPUTS];
        for case in &feedback {
            case.validate()?;
            ensure!(
                semantic_identity(case)? == semantic_id,
                "The feedback programs differ"
            );
            let mut private = Case {
                schema: case.schema,
                seed: case.seed,
                inputs: Vec::with_capacity(MAX_INPUTS),
                steps: case.steps.clone(),
                buffers: case.buffers.clone(),
                contract: case.contract.clone(),
            };
            let mut seen = BTreeSet::new();
            while private.inputs.len() < MAX_INPUTS {
                entropy.read_exact(&mut entropy_bytes)?;
                for bytes in entropy_bytes.as_chunks::<16>().0 {
                    let pair = [
                        u64::from_le_bytes(bytes[..8].try_into()?),
                        u64::from_le_bytes(bytes[8..].try_into()?),
                    ];
                    if !forbidden.contains(&pair) && seen.insert(pair) {
                        private.inputs.push(pair);
                        if private.inputs.len() == MAX_INPUTS {
                            break;
                        }
                    }
                }
            }
            private.validate()?;
            scored.push(private);
        }
        let partition = Self {
            schema: 1, semantic_identity: semantic_id,
            feedback_identity: identity(&feedback)?, scored_identity: identity(&scored)?,
            attempt_budget, feedback_budget,
            feedback_policy: "Evaluator counterexamples on feedback inputs only. One call per submitted check. No proof on feedback attempts.".into(),
            selection: "Freeze the final submission before the first scored execution. Score the first and final submissions only.".into(),
        };
        Ok(Export {
            partition,
            feedback,
            scored,
        })
    }

    pub fn identity(&self) -> Result<String> {
        Ok(digest(&serde_json::to_vec(self)?))
    }

    pub fn validate_cases(&self, cases: &[Case], scored: bool) -> Result<()> {
        ensure!(
            self.schema == 1 && self.attempt_budget > 0,
            "The comparison policy is invalid"
        );
        ensure!(!cases.is_empty(), "The input set is empty");
        for case in cases {
            case.validate()?;
            ensure!(
                semantic_identity(case)? == self.semantic_identity,
                "The input program differs"
            );
        }
        let expected_identity = if scored {
            &self.scored_identity
        } else {
            &self.feedback_identity
        };
        ensure!(
            &identity(cases)? == expected_identity,
            "The input identity differs"
        );
        Ok(())
    }
}

pub struct Export {
    pub partition: Partition,
    pub feedback: Vec<Case>,
    pub scored: Vec<Case>,
}

impl Export {
    pub fn write(&self, root: &Path) -> Result<()> {
        fs::write(
            root.join("comparison.json"),
            serde_json::to_vec_pretty(&self.partition)?,
        )?;
        fs::write(
            root.join("feedback.json"),
            serde_json::to_vec_pretty(&self.feedback)?,
        )?;
        let private = root.join("evaluator");
        fs::create_dir(&private)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&private, fs::Permissions::from_mode(0o700))?;
        }
        let scored = private.join("scored.json");
        fs::write(&scored, serde_json::to_vec_pretty(&self.scored)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&scored, fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scored_inputs_exclude_collisions_and_bind_the_partition() {
        let case = crate::case::generate(48, 3);
        let excluded = case.inputs[0];
        let mut bytes = Vec::with_capacity(16 * 3 * MAX_INPUTS);
        for index in 0..3 * MAX_INPUTS {
            let pair = if index < 2 {
                excluded
            } else {
                let value = 900_000_000_000_000_000 + (index / 2) as u64;
                [value, value + 1]
            };
            bytes.extend_from_slice(&pair[0].to_le_bytes());
            bytes.extend_from_slice(&pair[1].to_le_bytes());
        }
        let mut entropy = std::io::Cursor::new(bytes);
        let export =
            Partition::create_with_entropy(vec![case.clone()], 2, 1, &mut entropy).unwrap();
        let scored = &export.scored[0].inputs;
        assert_eq!(scored.len(), MAX_INPUTS);
        assert_eq!(scored.iter().collect::<BTreeSet<_>>().len(), MAX_INPUTS);
        assert!(scored.iter().all(|pair| !case.inputs.contains(pair)));
        export
            .partition
            .validate_cases(&export.scored, true)
            .unwrap();
        let mut changed = export.scored.clone();
        changed[0].inputs[0] = excluded;
        assert!(export.partition.validate_cases(&changed, true).is_err());
    }
}
