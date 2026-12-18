//! Rebaseable `compiler-lab` scalar-64 IR miscompilation reductions encoded as
//! wire-compatible `mantle.vcs.commit-derivation.v1` chains with BLAKE3 early cutoff.
//!
//! Every reduced miscompilation case is stored as a replayable chain:
//! `(seed_derivation -> reduction_recipe_chain -> differential_oracle_gate)`.
//!
//! Rebasing onto a newer compiler revision replays the differential oracle
//! directly against the reduced scalar-64 IR case:
//! - If fixed (both reduced and seed cases match the reference model): records
//!   [`RebaseReproOutcome::ReproEliminated`].
//! - If still failing with the same failure signature and matching minimized IR
//!   BLAKE3 digest: hits early cutoff ([`RebaseReproOutcome::EarlyCutoffStillFailing`])
//!   in a single oracle evaluation without re-running full reduction.
//! - If the failure shifts (the previous reduced case passes while the seed still
//!   fails, or the failure signature changes so further reduction applies): replays
//!   bounded reduction and emits [`RebaseReproOutcome::ReReducedStillFailing`] with
//!   an updated chain digest.
//! - If any evaluation or reduction-step budget is exhausted: fails closed with
//!   [`RebaseReproOutcome::BudgetExhausted`].

use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::case::Case;
use crate::evaluator::{Operand, Step};

/// Canonical wire-compatible schema version for Mantle VCS commit derivations.
pub const COMMIT_DERIVATION_SCHEMA_V1: &str = "mantle.vcs.commit-derivation.v1";
/// Domain tag matching `kiln-adapter-mantle`'s `mantle.vcs.drv.v1` `drv_id` framing.
pub const COMMIT_DERIVATION_DRV_DOMAIN: &str = "mantle.vcs.drv.v1";
/// Domain tag separating canonical scalar-64 IR `Case` tree digests.
pub const SCALAR_CASE_TREE_DOMAIN_V1: &str = "compiler-lab.scalar-case.v1";
/// Domain tag separating reduction transform recipe digests.
pub const REDUCTION_RECIPE_DOMAIN_V1: &str = "compiler-lab.reduction-recipe.v1";
/// Domain tag separating complete repro derivation chain digests.
pub const COMPILER_REPRO_CHAIN_DOMAIN_V1: &str = "compiler-lab.repro-chain.v1";
/// Domain tag separating rebase differential oracle gate receipts.
pub const REBASE_GATE_RECEIPT_DOMAIN_V1: &str = "compiler-lab.rebase-gate.v1";
/// Canonical lowercase hex length of a BLAKE3 digest.
pub const BLAKE3_HEX_LEN: usize = 64;

/// Default maximum differential oracle evaluations during one bounded reduction pass.
pub const DEFAULT_MAX_REDUCTION_EVALUATIONS: u32 = 512;
/// Default maximum accepted reduction steps in one derivation chain.
pub const DEFAULT_MAX_REDUCTION_STEPS: usize = 64;

/// Returns `true` iff `value` is a canonical lowercase 64-character hex BLAKE3 digest.
#[must_use]
pub fn is_canonical_blake3_hex(value: &str) -> bool {
    value.len() == BLAKE3_HEX_LEN
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Strict evaluation and step budget for bounded reduction & rebase replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReductionBudget {
    pub max_evaluations: u32,
    pub max_reduction_steps: usize,
}

impl Default for ReductionBudget {
    fn default() -> Self {
        Self {
            max_evaluations: DEFAULT_MAX_REDUCTION_EVALUATIONS,
            max_reduction_steps: DEFAULT_MAX_REDUCTION_STEPS,
        }
    }
}

/// Deterministic differential oracle classification for one scalar-64 IR [`Case`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DifferentialOracleVerdict {
    /// Compiled output matches the pure scalar-64 reference model (`case.expected()`).
    MatchesModel,
    /// Compiled output diverged from the reference model.
    Miscompiled {
        backend: String,
        expected: Vec<u64>,
        observed: Vec<u64>,
        failure_signature: String,
    },
    /// Compiler backend panicked or failed compilation deterministically.
    CompilerCrash {
        backend: String,
        diagnostic: String,
        failure_signature: String,
    },
}

impl DifferentialOracleVerdict {
    /// Return the canonical failure signature when this verdict represents a defect.
    #[must_use]
    pub fn failure_signature(&self) -> Option<&str> {
        match self {
            Self::MatchesModel => None,
            Self::Miscompiled {
                failure_signature, ..
            }
            | Self::CompilerCrash {
                failure_signature, ..
            } => Some(failure_signature.as_str()),
        }
    }
}

/// Compare observed backend outputs against the pure scalar-64 reference evaluator
/// (`case.expected()`) to produce a deterministic [`DifferentialOracleVerdict`].
pub fn evaluate_against_model(
    backend: &str,
    case: &Case,
    observed: Vec<u64>,
) -> Result<DifferentialOracleVerdict> {
    case.validate()?;
    let expected = case.expected();
    if observed == expected {
        return Ok(DifferentialOracleVerdict::MatchesModel);
    }
    let failure_signature = format!("mismatch:{backend}");
    Ok(DifferentialOracleVerdict::Miscompiled {
        backend: backend.to_owned(),
        expected,
        observed,
        failure_signature,
    })
}

/// One deterministic, replayable, strictly size-decreasing reduction transformation
/// on a scalar-64 IR [`Case`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReductionTransform {
    RemoveInputs {
        start: usize,
        end: usize,
    },
    RemoveSteps {
        start: usize,
        end: usize,
    },
    ReduceInputWord {
        row: usize,
        column: usize,
        value: u64,
    },
    ReduceStepImmediate {
        step_index: usize,
        value: u64,
    },
    SimplifyStepOperandToMixed {
        step_index: usize,
    },
    NarrowScalarTo64Bit {
        step_index: usize,
    },
    ReplaceNarrowWithScalar {
        step_index: usize,
    },
    ReplaceBranchWithArm {
        step_index: usize,
        take_then: bool,
    },
    ReplaceLoopWithScalar {
        step_index: usize,
    },
    ReduceLoopLimit {
        step_index: usize,
        limit: u32,
    },
    ReplaceSwitchWithDefault {
        step_index: usize,
    },
}

impl ReductionTransform {
    /// Apply this reduction transform purely to `case`, validating the resulting case.
    pub fn apply(&self, case: &Case) -> Result<Case> {
        case.validate()?;
        let mut next = case.clone();
        match *self {
            Self::RemoveInputs { start, end } => {
                ensure!(
                    start < end && end <= next.inputs.len(),
                    "invalid input range {start}..{end}"
                );
                ensure!(
                    next.inputs.len() - (end - start) >= 1,
                    "cannot remove all input rows"
                );
                next.inputs.drain(start..end);
            }
            Self::RemoveSteps { start, end } => {
                ensure!(
                    start < end && end <= next.steps.len(),
                    "invalid step range {start}..{end}"
                );
                next.steps.drain(start..end);
            }
            Self::ReduceInputWord { row, column, value } => {
                ensure!(
                    row < next.inputs.len() && column < 2,
                    "invalid input cell ({row}, {column})"
                );
                ensure!(
                    value < next.inputs[row][column],
                    "input word reduction must strictly decrease value"
                );
                next.inputs[row][column] = value;
            }
            Self::ReduceStepImmediate { step_index, value } => {
                let step = next
                    .steps
                    .get_mut(step_index)
                    .ok_or_else(|| anyhow::anyhow!("step index {step_index} out of bounds"))?;
                match step {
                    Step::Scalar { immediate, .. }
                    | Step::Branch { immediate, .. }
                    | Step::Loop { immediate, .. }
                    | Step::Narrow { immediate, .. } => {
                        ensure!(
                            value < *immediate,
                            "immediate reduction must strictly decrease value"
                        );
                        *immediate = value;
                    }
                    Step::Switch { default, .. } => {
                        ensure!(
                            value < default.1,
                            "switch default immediate reduction must strictly decrease value"
                        );
                        default.1 = value;
                    }
                    _ => bail!("step {step_index} does not carry an immediate"),
                }
            }
            Self::SimplifyStepOperandToMixed { step_index } => {
                let step = next
                    .steps
                    .get_mut(step_index)
                    .ok_or_else(|| anyhow::anyhow!("step index {step_index} out of bounds"))?;
                match step {
                    Step::Scalar { operand, .. }
                    | Step::Branch { operand, .. }
                    | Step::Loop { operand, .. }
                    | Step::Narrow { operand, .. } => {
                        ensure!(!operand.is_mixed(), "step operand is already mixed");
                        *operand = Operand::Mixed;
                    }
                    _ => bail!("step {step_index} does not carry an operand"),
                }
            }
            Self::NarrowScalarTo64Bit { step_index } => {
                let step = next
                    .steps
                    .get_mut(step_index)
                    .ok_or_else(|| anyhow::anyhow!("step index {step_index} out of bounds"))?;
                match step {
                    Step::Scalar { wide, .. } => {
                        ensure!(*wide, "scalar step is already 64-bit");
                        *wide = false;
                    }
                    _ => bail!("step {step_index} is not a scalar step"),
                }
            }
            Self::ReplaceNarrowWithScalar { step_index } => {
                let step = next
                    .steps
                    .get_mut(step_index)
                    .ok_or_else(|| anyhow::anyhow!("step index {step_index} out of bounds"))?;
                match *step {
                    Step::Narrow {
                        op,
                        immediate,
                        operand,
                        ..
                    } => {
                        *step = Step::Scalar {
                            op,
                            immediate,
                            operand,
                            wide: false,
                        };
                    }
                    _ => bail!("step {step_index} is not a narrow step"),
                }
            }
            Self::ReplaceBranchWithArm {
                step_index,
                take_then,
            } => {
                let step = next
                    .steps
                    .get_mut(step_index)
                    .ok_or_else(|| anyhow::anyhow!("step index {step_index} out of bounds"))?;
                match *step {
                    Step::Branch {
                        then_op,
                        else_op,
                        immediate,
                        operand,
                        ..
                    } => {
                        *step = Step::Scalar {
                            op: if take_then { then_op } else { else_op },
                            immediate,
                            operand,
                            wide: false,
                        };
                    }
                    _ => bail!("step {step_index} is not a branch step"),
                }
            }
            Self::ReplaceLoopWithScalar { step_index } => {
                let step = next
                    .steps
                    .get_mut(step_index)
                    .ok_or_else(|| anyhow::anyhow!("step index {step_index} out of bounds"))?;
                match *step {
                    Step::Loop {
                        op,
                        immediate,
                        operand,
                        ..
                    } => {
                        *step = Step::Scalar {
                            op,
                            immediate,
                            operand,
                            wide: false,
                        };
                    }
                    _ => bail!("step {step_index} is not a loop step"),
                }
            }
            Self::ReduceLoopLimit { step_index, limit } => {
                let step = next
                    .steps
                    .get_mut(step_index)
                    .ok_or_else(|| anyhow::anyhow!("step index {step_index} out of bounds"))?;
                match step {
                    Step::Loop {
                        limit: cur_limit, ..
                    } => {
                        ensure!(
                            limit < *cur_limit,
                            "loop limit reduction must strictly decrease limit"
                        );
                        *cur_limit = limit;
                    }
                    _ => bail!("step {step_index} is not a loop step"),
                }
            }
            Self::ReplaceSwitchWithDefault { step_index } => {
                let step = next
                    .steps
                    .get_mut(step_index)
                    .ok_or_else(|| anyhow::anyhow!("step index {step_index} out of bounds"))?;
                match *step {
                    Step::Switch { default, .. } => {
                        *step = Step::scalar(default.0, default.1);
                    }
                    _ => bail!("step {step_index} is not a switch step"),
                }
            }
        }
        next.validate()?;
        Ok(next)
    }

    /// Human-readable canonical description of this reduction step.
    #[must_use]
    pub fn describe(&self) -> String {
        match *self {
            Self::RemoveInputs { start, end } => format!("Remove inputs {start}..{end}"),
            Self::RemoveSteps { start, end } => format!("Remove steps {start}..{end}"),
            Self::ReduceInputWord { row, column, value } => {
                format!("Reduce input {row} column {column} to {value}")
            }
            Self::ReduceStepImmediate { step_index, value } => {
                format!("Reduce step {step_index} immediate to {value}")
            }
            Self::SimplifyStepOperandToMixed { step_index } => {
                format!("Simplify step {step_index} operand to mixed")
            }
            Self::NarrowScalarTo64Bit { step_index } => {
                format!("Compute step {step_index} in 64 bits")
            }
            Self::ReplaceNarrowWithScalar { step_index } => {
                format!("Replace narrow step {step_index} with scalar")
            }
            Self::ReplaceBranchWithArm {
                step_index,
                take_then,
            } => {
                let arm = if take_then { "then" } else { "else" };
                format!("Replace branch {step_index} with {arm} arm")
            }
            Self::ReplaceLoopWithScalar { step_index } => {
                format!("Replace loop {step_index} with scalar")
            }
            Self::ReduceLoopLimit { step_index, limit } => {
                format!("Reduce loop {step_index} limit to {limit}")
            }
            Self::ReplaceSwitchWithDefault { step_index } => {
                format!("Replace switch {step_index} with default scalar")
            }
        }
    }

    /// Compute the deterministic BLAKE3 recipe digest for this reduction step.
    pub fn recipe_digest(&self) -> Result<String> {
        let json = serde_json::to_vec(self)?;
        let mut framed = Vec::new();
        push_framed(&mut framed, REDUCTION_RECIPE_DOMAIN_V1.as_bytes())?;
        push_framed(&mut framed, &json)?;
        Ok(blake3::hash(&framed).to_hex().to_string())
    }
}

/// One replayable `mantle.vcs.commit-derivation.v1` step inside a reduction chain.
// r[impl derive.egglog.compiler_repro]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReductionStepRecipe {
    pub schema_version: String,
    pub step_index: usize,
    pub parent_tree_id: String,
    pub tree_id: String,
    pub recipe_digest: String,
    pub tool_closure_digest: String,
    pub drv_id: String,
    pub transform: ReductionTransform,
    pub description: String,
}

impl ReductionStepRecipe {
    /// Construct a validated reduction derivation step from `(parent_case -> next_case)`.
    pub fn build(
        step_index: usize,
        parent_tree_id: &str,
        tree_id: &str,
        tool_closure_digest: &str,
        transform: ReductionTransform,
    ) -> Result<Self> {
        validate_digest(parent_tree_id, "parent_tree_id")?;
        validate_digest(tree_id, "tree_id")?;
        validate_digest(tool_closure_digest, "tool_closure_digest")?;
        let recipe_digest = transform.recipe_digest()?;
        let drv_id = compute_mantle_drv_id(&[parent_tree_id], &recipe_digest, tool_closure_digest)?;
        let description = transform.describe();
        Ok(Self {
            schema_version: COMMIT_DERIVATION_SCHEMA_V1.to_owned(),
            step_index,
            parent_tree_id: parent_tree_id.to_owned(),
            tree_id: tree_id.to_owned(),
            recipe_digest,
            tool_closure_digest: tool_closure_digest.to_owned(),
            drv_id,
            transform,
            description,
        })
    }

    /// Re-anchor this reduction step onto a newer `tool_closure_digest` (compiler revision),
    /// keeping the exact transformation and input/output case digests intact.
    pub fn reanchor(&self, new_tool_closure_digest: &str) -> Result<Self> {
        Self::build(
            self.step_index,
            &self.parent_tree_id,
            &self.tree_id,
            new_tool_closure_digest,
            self.transform.clone(),
        )
    }
}

/// Complete replayable `(seed_derivation -> reduction_recipe_chain -> differential_oracle_gate)`
/// derivation record for a `compiler-lab` scalar-64 IR miscompilation.
// r[impl derive.egglog.compiler_repro]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerReproDerivationV1 {
    pub schema_version: String,
    pub compiler_revision_digest: String,
    pub backend: String,
    pub seed_case: Case,
    pub seed_tree_id: String,
    pub seed_drv_id: String,
    pub reduction_chain: Vec<ReductionStepRecipe>,
    pub reduced_case: Case,
    pub reduced_tree_id: String,
    pub failure_signature: String,
    pub chain_digest: String,
}

impl CompilerReproDerivationV1 {
    /// Record a new reduced miscompilation derivation chain by evaluating `seed_case`
    /// against `oracle` and running bounded deterministic reduction under `budget`.
    pub fn record<F>(
        compiler_revision_digest: &str,
        backend: &str,
        seed_case: Case,
        budget: ReductionBudget,
        mut oracle: F,
    ) -> Result<Self>
    where
        F: FnMut(&Case) -> Result<DifferentialOracleVerdict>,
    {
        validate_digest(compiler_revision_digest, "compiler_revision_digest")?;
        ensure!(!backend.trim().is_empty(), "backend name must be non-empty");
        seed_case.validate()?;
        ensure!(
            budget.max_evaluations > 0,
            "reduction budget max_evaluations must be positive"
        );

        let initial_verdict = oracle(&seed_case)?;
        let Some(target_sig) = initial_verdict.failure_signature().map(str::to_owned) else {
            bail!("seed case matched reference model; no miscompilation to record");
        };

        let remaining_budget = ReductionBudget {
            max_evaluations: budget.max_evaluations.saturating_sub(1),
            max_reduction_steps: budget.max_reduction_steps,
        };
        let reduction = reduce_case_bounded(
            &seed_case,
            compiler_revision_digest,
            &target_sig,
            0,
            remaining_budget,
            &mut oracle,
        )?;
        match reduction {
            BoundedReductionResult::LocalMinimum {
                reduced_case,
                steps,
                ..
            } => Self::assemble(
                compiler_revision_digest,
                backend,
                seed_case,
                steps,
                reduced_case,
                target_sig,
            ),
            BoundedReductionResult::BudgetExhausted { reason, .. } => {
                bail!("reduction budget exhausted while recording derivation: {reason}")
            }
        }
    }

    /// Assemble and cryptographically seal a derivation chain from its components.
    pub fn assemble(
        compiler_revision_digest: &str,
        backend: &str,
        seed_case: Case,
        reduction_chain: Vec<ReductionStepRecipe>,
        reduced_case: Case,
        failure_signature: String,
    ) -> Result<Self> {
        validate_digest(compiler_revision_digest, "compiler_revision_digest")?;
        ensure!(!backend.trim().is_empty(), "backend name must be non-empty");
        ensure!(
            !failure_signature.trim().is_empty(),
            "failure_signature must be non-empty"
        );
        seed_case.validate()?;
        reduced_case.validate()?;

        let seed_tree_id = case_tree_id(&seed_case)?;
        let seed_recipe_digest = seed_recipe_digest(&seed_case)?;
        let seed_drv_id =
            compute_mantle_drv_id(&[], &seed_recipe_digest, compiler_revision_digest)?;
        let reduced_tree_id = case_tree_id(&reduced_case)?;
        let chain_digest = compute_chain_digest(
            compiler_revision_digest,
            backend,
            &seed_tree_id,
            &seed_drv_id,
            &reduction_chain,
            &reduced_tree_id,
            &failure_signature,
        )?;

        let derivation = Self {
            schema_version: COMMIT_DERIVATION_SCHEMA_V1.to_owned(),
            compiler_revision_digest: compiler_revision_digest.to_owned(),
            backend: backend.to_owned(),
            seed_case,
            seed_tree_id,
            seed_drv_id,
            reduction_chain,
            reduced_case,
            reduced_tree_id,
            failure_signature,
            chain_digest,
        };
        derivation.verify()?;
        Ok(derivation)
    }

    /// Fail-closed verification: checks all BLAKE3 digests and replays every reduction
    /// step from `seed_case` to confirm deterministic reconstruction of `reduced_case`.
    pub fn verify(&self) -> Result<()> {
        ensure!(
            self.schema_version == COMMIT_DERIVATION_SCHEMA_V1,
            "invalid derivation schema '{}'; expected '{COMMIT_DERIVATION_SCHEMA_V1}'",
            self.schema_version
        );
        validate_digest(&self.compiler_revision_digest, "compiler_revision_digest")?;
        validate_digest(&self.seed_tree_id, "seed_tree_id")?;
        validate_digest(&self.seed_drv_id, "seed_drv_id")?;
        validate_digest(&self.reduced_tree_id, "reduced_tree_id")?;
        validate_digest(&self.chain_digest, "chain_digest")?;
        ensure!(
            !self.backend.trim().is_empty(),
            "backend name must be non-empty"
        );
        ensure!(
            !self.failure_signature.trim().is_empty(),
            "failure_signature must be non-empty"
        );

        self.seed_case.validate()?;
        self.reduced_case.validate()?;

        let expected_seed_tree = case_tree_id(&self.seed_case)?;
        ensure!(
            self.seed_tree_id == expected_seed_tree,
            "seed_tree_id mismatch: expected {expected_seed_tree}, got {}",
            self.seed_tree_id
        );
        let expected_seed_drv = compute_mantle_drv_id(
            &[],
            &seed_recipe_digest(&self.seed_case)?,
            &self.compiler_revision_digest,
        )?;
        ensure!(
            self.seed_drv_id == expected_seed_drv,
            "seed_drv_id mismatch: expected {expected_seed_drv}, got {}",
            self.seed_drv_id
        );

        let mut current_case = self.seed_case.clone();
        let mut current_tree = self.seed_tree_id.clone();

        for (idx, step) in self.reduction_chain.iter().enumerate() {
            ensure!(
                step.schema_version == COMMIT_DERIVATION_SCHEMA_V1,
                "reduction step {idx} has invalid schema '{}'",
                step.schema_version
            );
            ensure!(
                step.step_index == idx,
                "reduction step index mismatch: expected {idx}, got {}",
                step.step_index
            );
            ensure!(
                step.parent_tree_id == current_tree,
                "broken reduction chain at step {idx}: parent_tree_id {} != {current_tree}",
                step.parent_tree_id
            );
            ensure!(
                step.tool_closure_digest == self.compiler_revision_digest,
                "reduction step {idx} tool_closure_digest does not match compiler_revision_digest"
            );
            let expected_recipe = step.transform.recipe_digest()?;
            ensure!(
                step.recipe_digest == expected_recipe,
                "reduction step {idx} recipe_digest mismatch"
            );
            let expected_drv = compute_mantle_drv_id(
                &[&step.parent_tree_id],
                &step.recipe_digest,
                &step.tool_closure_digest,
            )?;
            ensure!(
                step.drv_id == expected_drv,
                "reduction step {idx} drv_id mismatch"
            );
            let next_case = step.transform.apply(&current_case)?;
            let next_tree = case_tree_id(&next_case)?;
            ensure!(
                step.tree_id == next_tree,
                "reduction step {idx} tree_id mismatch: expected {next_tree}, got {}",
                step.tree_id
            );
            current_case = next_case;
            current_tree = next_tree;
        }

        ensure!(
            current_case == self.reduced_case,
            "replayed reduction chain does not match stored reduced_case"
        );
        ensure!(
            current_tree == self.reduced_tree_id,
            "reduced_tree_id mismatch: expected {current_tree}, got {}",
            self.reduced_tree_id
        );

        let expected_chain = compute_chain_digest(
            &self.compiler_revision_digest,
            &self.backend,
            &self.seed_tree_id,
            &self.seed_drv_id,
            &self.reduction_chain,
            &self.reduced_tree_id,
            &self.failure_signature,
        )?;
        ensure!(
            self.chain_digest == expected_chain,
            "chain_digest mismatch: expected {expected_chain}, got {}",
            self.chain_digest
        );
        Ok(())
    }
}

/// Deterministic outcome of rebasing a [`CompilerReproDerivationV1`] onto a newer
/// compiler revision.
// r[impl derive.egglog.compiler_repro]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RebaseReproOutcome {
    /// Replaying the differential oracle confirms the miscompilation is fixed on the newer compiler revision.
    ReproEliminated {
        new_compiler_revision_digest: String,
        previous_chain_digest: String,
        reduced_tree_id: String,
        oracle_evaluations: u32,
        gate_receipt_digest: String,
    },
    /// Reduced case still reproduces the same defect and its minimized IR BLAKE3 digest matches:
    /// hits early cutoff without re-running full reduction.
    EarlyCutoffStillFailing {
        new_compiler_revision_digest: String,
        previous_chain_digest: String,
        rebased_derivation: CompilerReproDerivationV1,
        reduced_tree_id: String,
        oracle_evaluations: u32,
        gate_receipt_digest: String,
    },
    /// Defect persists on the newer compiler revision, and the minimized IR shifted; bounded
    /// reduction replayed cleanly and emitted an updated derivation chain digest.
    ReReducedStillFailing {
        new_compiler_revision_digest: String,
        previous_chain_digest: String,
        previous_reduced_tree_id: String,
        rebased_derivation: CompilerReproDerivationV1,
        oracle_evaluations: u32,
        gate_receipt_digest: String,
    },
    /// Evaluation or reduction-step budget was exhausted before reaching a verified outcome; fail closed.
    BudgetExhausted {
        new_compiler_revision_digest: String,
        previous_chain_digest: String,
        budget: ReductionBudget,
        evaluations_used: u32,
        reason: String,
    },
}

/// Rebase a verified [`CompilerReproDerivationV1`] onto `new_compiler_revision_digest`.
///
/// 1. Replays `oracle` directly against `derivation.reduced_case`.
/// 2. If `MatchesModel`: checks `derivation.seed_case` (when distinct); if also fixed,
///    records [`RebaseReproOutcome::ReproEliminated`]; if `seed_case` still fails, replays
///    bounded reduction from `seed_case` and emits [`RebaseReproOutcome::ReReducedStillFailing`].
/// 3. If still failing on `derivation.reduced_case`:
///    - When the failure signature matches and `case_tree_id(&reduced_case) == derivation.reduced_tree_id`,
///      hits early cutoff ([`RebaseReproOutcome::EarlyCutoffStillFailing`]) in 1 oracle call
///      without re-running full reduction.
///    - When the failure signature shifted, replays bounded reduction from `reduced_case`; if the
///      minimized IR changes, emits [`RebaseReproOutcome::ReReducedStillFailing`], otherwise
///      [`RebaseReproOutcome::EarlyCutoffStillFailing`].
/// 4. Fails closed with [`RebaseReproOutcome::BudgetExhausted`] whenever `budget` is exceeded.
// r[impl derive.egglog.compiler_repro]
pub fn rebase_repro_derivation<F>(
    derivation: &CompilerReproDerivationV1,
    new_compiler_revision_digest: &str,
    budget: ReductionBudget,
    mut oracle: F,
) -> Result<RebaseReproOutcome>
where
    F: FnMut(&Case) -> Result<DifferentialOracleVerdict>,
{
    derivation.verify()?;
    validate_digest(new_compiler_revision_digest, "new_compiler_revision_digest")?;

    if budget.max_evaluations == 0 {
        return Ok(RebaseReproOutcome::BudgetExhausted {
            new_compiler_revision_digest: new_compiler_revision_digest.to_owned(),
            previous_chain_digest: derivation.chain_digest.clone(),
            budget,
            evaluations_used: 0,
            reason: "max_evaluations is zero".to_owned(),
        });
    }

    let mut evaluations_used: u32 = 1;
    let reduced_verdict = oracle(&derivation.reduced_case)?;

    match reduced_verdict.failure_signature() {
        None => {
            // Reduced case now matches the reference model!
            if derivation.seed_tree_id == derivation.reduced_tree_id {
                let gate_receipt_digest = compute_gate_receipt_digest(
                    "repro_eliminated",
                    new_compiler_revision_digest,
                    &derivation.chain_digest,
                    &derivation.reduced_tree_id,
                    evaluations_used,
                )?;
                return Ok(RebaseReproOutcome::ReproEliminated {
                    new_compiler_revision_digest: new_compiler_revision_digest.to_owned(),
                    previous_chain_digest: derivation.chain_digest.clone(),
                    reduced_tree_id: derivation.reduced_tree_id.clone(),
                    oracle_evaluations: evaluations_used,
                    gate_receipt_digest,
                });
            }

            // Confirm seed_case is also fixed (or detect minimized-IR shift!).
            if evaluations_used >= budget.max_evaluations {
                return Ok(RebaseReproOutcome::BudgetExhausted {
                    new_compiler_revision_digest: new_compiler_revision_digest.to_owned(),
                    previous_chain_digest: derivation.chain_digest.clone(),
                    budget,
                    evaluations_used,
                    reason: "evaluation budget exhausted before verifying seed case".to_owned(),
                });
            }
            evaluations_used = evaluations_used.saturating_add(1);
            let seed_verdict = oracle(&derivation.seed_case)?;
            let Some(new_sig) = seed_verdict.failure_signature().map(str::to_owned) else {
                let gate_receipt_digest = compute_gate_receipt_digest(
                    "repro_eliminated",
                    new_compiler_revision_digest,
                    &derivation.chain_digest,
                    &derivation.reduced_tree_id,
                    evaluations_used,
                )?;
                return Ok(RebaseReproOutcome::ReproEliminated {
                    new_compiler_revision_digest: new_compiler_revision_digest.to_owned(),
                    previous_chain_digest: derivation.chain_digest.clone(),
                    reduced_tree_id: derivation.reduced_tree_id.clone(),
                    oracle_evaluations: evaluations_used,
                    gate_receipt_digest,
                });
            };

            // Seed case still fails while previous reduced case passed -> minimized IR shifted!
            let remaining = ReductionBudget {
                max_evaluations: budget.max_evaluations.saturating_sub(evaluations_used),
                max_reduction_steps: budget.max_reduction_steps,
            };
            match reduce_case_bounded(
                &derivation.seed_case,
                new_compiler_revision_digest,
                &new_sig,
                0,
                remaining,
                &mut oracle,
            )? {
                BoundedReductionResult::BudgetExhausted {
                    evaluations_used: sub_evals,
                    reason,
                } => Ok(RebaseReproOutcome::BudgetExhausted {
                    new_compiler_revision_digest: new_compiler_revision_digest.to_owned(),
                    previous_chain_digest: derivation.chain_digest.clone(),
                    budget,
                    evaluations_used: evaluations_used.saturating_add(sub_evals),
                    reason,
                }),
                BoundedReductionResult::LocalMinimum {
                    reduced_case,
                    steps,
                    evaluations_used: sub_evals,
                } => {
                    evaluations_used = evaluations_used.saturating_add(sub_evals);
                    let rebased_derivation = CompilerReproDerivationV1::assemble(
                        new_compiler_revision_digest,
                        &derivation.backend,
                        derivation.seed_case.clone(),
                        steps,
                        reduced_case,
                        new_sig,
                    )?;
                    let gate_receipt_digest = compute_gate_receipt_digest(
                        "re_reduced_still_failing",
                        new_compiler_revision_digest,
                        &derivation.chain_digest,
                        &rebased_derivation.chain_digest,
                        evaluations_used,
                    )?;
                    Ok(RebaseReproOutcome::ReReducedStillFailing {
                        new_compiler_revision_digest: new_compiler_revision_digest.to_owned(),
                        previous_chain_digest: derivation.chain_digest.clone(),
                        previous_reduced_tree_id: derivation.reduced_tree_id.clone(),
                        rebased_derivation,
                        oracle_evaluations: evaluations_used,
                        gate_receipt_digest,
                    })
                }
            }
        }
        Some(observed_sig) => {
            let observed_sig = observed_sig.to_owned();
            let current_reduced_tree_id = case_tree_id(&derivation.reduced_case)?;

            // Re-anchor existing reduction chain steps onto the newer compiler revision.
            let mut reanchored_steps = Vec::with_capacity(derivation.reduction_chain.len());
            for step in &derivation.reduction_chain {
                reanchored_steps.push(step.reanchor(new_compiler_revision_digest)?);
            }

            if observed_sig == derivation.failure_signature
                && current_reduced_tree_id == derivation.reduced_tree_id
            {
                // Early cutoff: minimized IR BLAKE3 digest & failure signature match!
                let rebased_derivation = CompilerReproDerivationV1::assemble(
                    new_compiler_revision_digest,
                    &derivation.backend,
                    derivation.seed_case.clone(),
                    reanchored_steps,
                    derivation.reduced_case.clone(),
                    observed_sig,
                )?;
                let gate_receipt_digest = compute_gate_receipt_digest(
                    "early_cutoff_still_failing",
                    new_compiler_revision_digest,
                    &derivation.chain_digest,
                    &rebased_derivation.chain_digest,
                    evaluations_used,
                )?;
                return Ok(RebaseReproOutcome::EarlyCutoffStillFailing {
                    new_compiler_revision_digest: new_compiler_revision_digest.to_owned(),
                    previous_chain_digest: derivation.chain_digest.clone(),
                    reduced_tree_id: rebased_derivation.reduced_tree_id.clone(),
                    rebased_derivation,
                    oracle_evaluations: evaluations_used,
                    gate_receipt_digest,
                });
            }

            // Failure signature shifted on the reduced case -> check if minimized IR shrinks further!
            let remaining = ReductionBudget {
                max_evaluations: budget.max_evaluations.saturating_sub(evaluations_used),
                max_reduction_steps: budget.max_reduction_steps,
            };
            let start_step_index = reanchored_steps.len();
            match reduce_case_bounded(
                &derivation.reduced_case,
                new_compiler_revision_digest,
                &observed_sig,
                start_step_index,
                remaining,
                &mut oracle,
            )? {
                BoundedReductionResult::BudgetExhausted {
                    evaluations_used: sub_evals,
                    reason,
                } => Ok(RebaseReproOutcome::BudgetExhausted {
                    new_compiler_revision_digest: new_compiler_revision_digest.to_owned(),
                    previous_chain_digest: derivation.chain_digest.clone(),
                    budget,
                    evaluations_used: evaluations_used.saturating_add(sub_evals),
                    reason,
                }),
                BoundedReductionResult::LocalMinimum {
                    reduced_case,
                    steps: extra_steps,
                    evaluations_used: sub_evals,
                } => {
                    evaluations_used = evaluations_used.saturating_add(sub_evals);
                    reanchored_steps.extend(extra_steps);
                    let rebased_derivation = CompilerReproDerivationV1::assemble(
                        new_compiler_revision_digest,
                        &derivation.backend,
                        derivation.seed_case.clone(),
                        reanchored_steps,
                        reduced_case,
                        observed_sig,
                    )?;
                    if rebased_derivation.reduced_tree_id == derivation.reduced_tree_id {
                        let gate_receipt_digest = compute_gate_receipt_digest(
                            "early_cutoff_still_failing",
                            new_compiler_revision_digest,
                            &derivation.chain_digest,
                            &rebased_derivation.chain_digest,
                            evaluations_used,
                        )?;
                        Ok(RebaseReproOutcome::EarlyCutoffStillFailing {
                            new_compiler_revision_digest: new_compiler_revision_digest.to_owned(),
                            previous_chain_digest: derivation.chain_digest.clone(),
                            reduced_tree_id: rebased_derivation.reduced_tree_id.clone(),
                            rebased_derivation,
                            oracle_evaluations: evaluations_used,
                            gate_receipt_digest,
                        })
                    } else {
                        let gate_receipt_digest = compute_gate_receipt_digest(
                            "re_reduced_still_failing",
                            new_compiler_revision_digest,
                            &derivation.chain_digest,
                            &rebased_derivation.chain_digest,
                            evaluations_used,
                        )?;
                        Ok(RebaseReproOutcome::ReReducedStillFailing {
                            new_compiler_revision_digest: new_compiler_revision_digest.to_owned(),
                            previous_chain_digest: derivation.chain_digest.clone(),
                            previous_reduced_tree_id: derivation.reduced_tree_id.clone(),
                            rebased_derivation,
                            oracle_evaluations: evaluations_used,
                            gate_receipt_digest,
                        })
                    }
                }
            }
        }
    }
}

/// Compute a canonical domain-separated BLAKE3 `tree_id` for a scalar-64 IR [`Case`].
pub fn case_tree_id(case: &Case) -> Result<String> {
    case.validate()?;
    let json = serde_json::to_vec(case)?;
    let mut framed = Vec::new();
    push_framed(&mut framed, SCALAR_CASE_TREE_DOMAIN_V1.as_bytes())?;
    push_framed(&mut framed, &json)?;
    Ok(blake3::hash(&framed).to_hex().to_string())
}

/// Wire-compatible `mantle.vcs.drv.v1` BLAKE3 `drv_id` computation (matching `kiln-adapter-mantle`).
pub fn compute_mantle_drv_id(
    parent_tree_ids: &[&str],
    recipe_digest: &str,
    tool_closure_digest: &str,
) -> Result<String> {
    for parent in parent_tree_ids {
        validate_digest(parent, "parent_tree_id")?;
    }
    validate_digest(recipe_digest, "recipe_digest")?;
    validate_digest(tool_closure_digest, "tool_closure_digest")?;

    let parent_count = u32::try_from(parent_tree_ids.len())?;
    let mut framed = Vec::new();
    push_framed(&mut framed, COMMIT_DERIVATION_DRV_DOMAIN.as_bytes())?;
    push_framed(&mut framed, &parent_count.to_be_bytes())?;
    for parent in parent_tree_ids {
        push_framed(&mut framed, parent.as_bytes())?;
    }
    push_framed(&mut framed, recipe_digest.as_bytes())?;
    push_framed(&mut framed, tool_closure_digest.as_bytes())?;
    push_framed(&mut framed, b"hermetic_recipe")?;
    Ok(blake3::hash(&framed).to_hex().to_string())
}

// ---------------------------------------------------------------------------
// Bounded deterministic reduction search & canonical framing helpers
// ---------------------------------------------------------------------------

enum BoundedReductionResult {
    LocalMinimum {
        reduced_case: Case,
        steps: Vec<ReductionStepRecipe>,
        evaluations_used: u32,
    },
    BudgetExhausted {
        evaluations_used: u32,
        reason: String,
    },
}

fn reduce_case_bounded<F>(
    start_case: &Case,
    tool_closure_digest: &str,
    target_signature: &str,
    start_step_index: usize,
    budget: ReductionBudget,
    oracle: &mut F,
) -> Result<BoundedReductionResult>
where
    F: FnMut(&Case) -> Result<DifferentialOracleVerdict>,
{
    let mut current = start_case.clone();
    let mut current_tree = case_tree_id(&current)?;
    let mut accepted_steps: Vec<ReductionStepRecipe> = Vec::new();
    let mut evaluations_used: u32 = 0;

    loop {
        let candidates = candidate_transforms(&current);
        let mut accepted_next: Option<(Case, ReductionTransform)> = None;

        for transform in candidates {
            if evaluations_used >= budget.max_evaluations {
                return Ok(BoundedReductionResult::BudgetExhausted {
                    evaluations_used,
                    reason: format!(
                        "evaluation limit {} exhausted before local minimum",
                        budget.max_evaluations
                    ),
                });
            }
            let Ok(candidate) = transform.apply(&current) else {
                continue;
            };
            evaluations_used = evaluations_used.saturating_add(1);
            let verdict = oracle(&candidate)?;
            if verdict.failure_signature() == Some(target_signature) {
                accepted_next = Some((candidate, transform));
                break;
            }
        }

        let Some((next_case, transform)) = accepted_next else {
            return Ok(BoundedReductionResult::LocalMinimum {
                reduced_case: current,
                steps: accepted_steps,
                evaluations_used,
            });
        };

        if accepted_steps.len() >= budget.max_reduction_steps {
            return Ok(BoundedReductionResult::BudgetExhausted {
                evaluations_used,
                reason: format!(
                    "reduction step limit {} exhausted before local minimum",
                    budget.max_reduction_steps
                ),
            });
        }

        let next_tree = case_tree_id(&next_case)?;
        let step_index = start_step_index.saturating_add(accepted_steps.len());
        let step_recipe = ReductionStepRecipe::build(
            step_index,
            &current_tree,
            &next_tree,
            tool_closure_digest,
            transform,
        )?;
        accepted_steps.push(step_recipe);
        current = next_case;
        current_tree = next_tree;
    }
}

fn smaller_integers(value: u64) -> Vec<u64> {
    let mut values = vec![0, 1, value / 2];
    for bit in 0..64 {
        if value & (1_u64 << bit) != 0 {
            values.push(value & !(1_u64 << bit));
        }
    }
    values.retain(|&candidate| candidate < value);
    values.sort_unstable();
    values.dedup();
    values
}

fn candidate_transforms(case: &Case) -> Vec<ReductionTransform> {
    let mut out = Vec::new();

    // 1. Remove contiguous input chunks (retaining at least 1 row).
    let input_len = case.inputs.len();
    let mut chunk = input_len;
    while chunk != 0 {
        if chunk < input_len {
            for start in 0..=input_len - chunk {
                out.push(ReductionTransform::RemoveInputs {
                    start,
                    end: start + chunk,
                });
            }
        }
        chunk = if chunk == 1 { 0 } else { chunk.div_ceil(2) };
    }

    // 2. Remove contiguous step chunks (full, repeated half, single).
    let step_len = case.steps.len();
    let mut chunk = step_len;
    while chunk != 0 {
        for start in 0..=step_len - chunk {
            out.push(ReductionTransform::RemoveSteps {
                start,
                end: start + chunk,
            });
        }
        chunk = if chunk == 1 { 0 } else { chunk.div_ceil(2) };
    }

    // 3. Simplify individual steps (structural then immediates).
    for (step_index, step) in case.steps.iter().enumerate() {
        match *step {
            Step::Scalar {
                immediate,
                operand,
                wide,
                ..
            } => {
                if wide {
                    out.push(ReductionTransform::NarrowScalarTo64Bit { step_index });
                }
                if !operand.is_mixed() {
                    out.push(ReductionTransform::SimplifyStepOperandToMixed { step_index });
                }
                for value in smaller_integers(immediate) {
                    out.push(ReductionTransform::ReduceStepImmediate { step_index, value });
                }
            }
            Step::Narrow {
                immediate, operand, ..
            } => {
                out.push(ReductionTransform::ReplaceNarrowWithScalar { step_index });
                if !operand.is_mixed() {
                    out.push(ReductionTransform::SimplifyStepOperandToMixed { step_index });
                }
                for value in smaller_integers(immediate) {
                    out.push(ReductionTransform::ReduceStepImmediate { step_index, value });
                }
            }
            Step::Branch {
                immediate, operand, ..
            } => {
                out.push(ReductionTransform::ReplaceBranchWithArm {
                    step_index,
                    take_then: true,
                });
                out.push(ReductionTransform::ReplaceBranchWithArm {
                    step_index,
                    take_then: false,
                });
                if !operand.is_mixed() {
                    out.push(ReductionTransform::SimplifyStepOperandToMixed { step_index });
                }
                for value in smaller_integers(immediate) {
                    out.push(ReductionTransform::ReduceStepImmediate { step_index, value });
                }
            }
            Step::Loop {
                limit,
                immediate,
                operand,
                ..
            } => {
                out.push(ReductionTransform::ReplaceLoopWithScalar { step_index });
                for smaller_limit in 0..limit {
                    out.push(ReductionTransform::ReduceLoopLimit {
                        step_index,
                        limit: smaller_limit,
                    });
                }
                if !operand.is_mixed() {
                    out.push(ReductionTransform::SimplifyStepOperandToMixed { step_index });
                }
                for value in smaller_integers(immediate) {
                    out.push(ReductionTransform::ReduceStepImmediate { step_index, value });
                }
            }
            Step::Switch { default, .. } => {
                out.push(ReductionTransform::ReplaceSwitchWithDefault { step_index });
                for value in smaller_integers(default.1) {
                    out.push(ReductionTransform::ReduceStepImmediate { step_index, value });
                }
            }
            Step::Load { .. } | Step::Store { .. } | Step::Save { .. } => {}
        }
    }

    // 4. Reduce input word magnitudes.
    for (row, pair) in case.inputs.iter().enumerate() {
        for (column, &word) in pair.iter().enumerate() {
            for value in smaller_integers(word) {
                out.push(ReductionTransform::ReduceInputWord { row, column, value });
            }
        }
    }

    out
}

fn seed_recipe_digest(seed_case: &Case) -> Result<String> {
    let mut framed = Vec::new();
    push_framed(&mut framed, b"compiler-lab.seed-recipe.v1")?;
    push_framed(&mut framed, &seed_case.schema.to_be_bytes())?;
    push_framed(&mut framed, &seed_case.seed.to_be_bytes())?;
    Ok(blake3::hash(&framed).to_hex().to_string())
}

fn compute_chain_digest(
    compiler_revision_digest: &str,
    backend: &str,
    seed_tree_id: &str,
    seed_drv_id: &str,
    reduction_chain: &[ReductionStepRecipe],
    reduced_tree_id: &str,
    failure_signature: &str,
) -> Result<String> {
    let mut framed = Vec::new();
    push_framed(&mut framed, COMPILER_REPRO_CHAIN_DOMAIN_V1.as_bytes())?;
    push_framed(&mut framed, COMMIT_DERIVATION_SCHEMA_V1.as_bytes())?;
    push_framed(&mut framed, compiler_revision_digest.as_bytes())?;
    push_framed(&mut framed, backend.as_bytes())?;
    push_framed(&mut framed, seed_tree_id.as_bytes())?;
    push_framed(&mut framed, seed_drv_id.as_bytes())?;
    let step_count = u32::try_from(reduction_chain.len())?;
    push_framed(&mut framed, &step_count.to_be_bytes())?;
    for step in reduction_chain {
        push_framed(&mut framed, step.drv_id.as_bytes())?;
        push_framed(&mut framed, step.tree_id.as_bytes())?;
    }
    push_framed(&mut framed, reduced_tree_id.as_bytes())?;
    push_framed(&mut framed, failure_signature.as_bytes())?;
    Ok(blake3::hash(&framed).to_hex().to_string())
}

fn compute_gate_receipt_digest(
    outcome_tag: &str,
    new_compiler_revision_digest: &str,
    previous_chain_digest: &str,
    result_digest: &str,
    oracle_evaluations: u32,
) -> Result<String> {
    let mut framed = Vec::new();
    push_framed(&mut framed, REBASE_GATE_RECEIPT_DOMAIN_V1.as_bytes())?;
    push_framed(&mut framed, outcome_tag.as_bytes())?;
    push_framed(&mut framed, new_compiler_revision_digest.as_bytes())?;
    push_framed(&mut framed, previous_chain_digest.as_bytes())?;
    push_framed(&mut framed, result_digest.as_bytes())?;
    push_framed(&mut framed, &oracle_evaluations.to_be_bytes())?;
    Ok(blake3::hash(&framed).to_hex().to_string())
}

fn push_framed(buffer: &mut Vec<u8>, bytes: &[u8]) -> Result<()> {
    let len = u32::try_from(bytes.len())?;
    buffer.extend_from_slice(&len.to_be_bytes());
    buffer.extend_from_slice(bytes);
    Ok(())
}

fn validate_digest(value: &str, field: &str) -> Result<()> {
    ensure!(
        is_canonical_blake3_hex(value),
        "field '{field}' must be a canonical lowercase 64-hex BLAKE3 digest"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::SCHEMA;
    use crate::evaluator::Condition;
    use crate::integer::Op;

    fn rev_digest(tag: &str) -> String {
        blake3::hash(tag.as_bytes()).to_hex().to_string()
    }

    fn sample_seed_case() -> Case {
        Case {
            schema: SCHEMA,
            seed: 42,
            inputs: vec![[10, 3], [25, 7], [99, 11]],
            steps: vec![
                Step::scalar(Op::Add, 12),
                Step::branch(Condition::UnsignedLess, 8, Op::Xor, Op::Sub, 5),
                Step::scalar(Op::Mul, 9),
                Step::scalar(Op::RotateLeft, 4),
            ],
            buffers: None,
            contract: None,
        }
    }

    /// Simulated compiler backend that miscompiles whenever the program contains `Op::Mul`
    /// (corrupting the first output word by XORing 0xDEAD).
    fn buggy_mul_oracle(case: &Case) -> Result<DifferentialOracleVerdict> {
        let has_mul = case.steps.iter().any(|s| {
            matches!(
                s,
                Step::Scalar { op: Op::Mul, .. }
                    | Step::Branch {
                        then_op: Op::Mul,
                        ..
                    }
                    | Step::Branch {
                        else_op: Op::Mul,
                        ..
                    }
            )
        });
        let mut observed = case.expected();
        if has_mul && let Some(first) = observed.first_mut() {
            *first ^= 0xDEAD;
        }
        evaluate_against_model("clif-opt", case, observed)
    }

    #[test]
    fn record_verify_and_deterministic_blake3_derivation_chain_hashing() {
        let rev1 = rev_digest("cranelift-rev-1");
        let seed = sample_seed_case();
        let budget = ReductionBudget::default();

        let drv1 =
            CompilerReproDerivationV1::record(&rev1, "clif-opt", seed.clone(), budget, buggy_mul_oracle)
                .expect("recording miscompilation derivation succeeds");
        let drv2 =
            CompilerReproDerivationV1::record(&rev1, "clif-opt", seed, budget, buggy_mul_oracle)
                .expect("repeated recording succeeds deterministically");

        assert_eq!(drv1.schema_version, COMMIT_DERIVATION_SCHEMA_V1);
        assert_eq!(drv1.chain_digest, drv2.chain_digest);
        assert_eq!(drv1.reduced_tree_id, drv2.reduced_tree_id);
        assert_eq!(drv1.reduced_case, drv2.reduced_case);
        assert!(drv1.verify().is_ok());

        // Reduced to a single input row [0, 0] and a single `Step::Scalar { op: Op::Mul, immediate: 0, .. }`!
        assert_eq!(drv1.reduced_case.inputs, vec![[0, 0]]);
        assert_eq!(drv1.reduced_case.steps, vec![Step::scalar(Op::Mul, 0)]);
        assert!(!drv1.reduction_chain.is_empty());

        // Negative: tampering with reduced_tree_id or chain_digest fails verification closed.
        let mut tampered = drv1.clone();
        tampered.reduced_tree_id = rev_digest("tampered");
        assert!(tampered.verify().is_err());

        let mut tampered_chain = drv1;
        tampered_chain.chain_digest = rev_digest("tampered-chain");
        assert!(tampered_chain.verify().is_err());
    }

    #[test]
    fn rebase_onto_fixed_compiler_revision_records_repro_eliminated() {
        let rev1 = rev_digest("cranelift-rev-1");
        let rev2 = rev_digest("cranelift-rev-2-fixed");
        let drv = CompilerReproDerivationV1::record(
            &rev1,
            "clif-opt",
            sample_seed_case(),
            ReductionBudget::default(),
            buggy_mul_oracle,
        )
        .expect("record derivation");

        let fixed_oracle = |case: &Case| evaluate_against_model("clif-opt", case, case.expected());
        let outcome =
            rebase_repro_derivation(&drv, &rev2, ReductionBudget::default(), fixed_oracle)
                .expect("rebase succeeds");

        match outcome {
            RebaseReproOutcome::ReproEliminated {
                new_compiler_revision_digest,
                previous_chain_digest,
                reduced_tree_id,
                oracle_evaluations,
                gate_receipt_digest,
            } => {
                assert_eq!(new_compiler_revision_digest, rev2);
                assert_eq!(previous_chain_digest, drv.chain_digest);
                assert_eq!(reduced_tree_id, drv.reduced_tree_id);
                assert_eq!(oracle_evaluations, 2); // reduced_case + seed_case verification
                assert!(is_canonical_blake3_hex(&gate_receipt_digest));
            }
            other => panic!("expected ReproEliminated, got {other:?}"),
        }
    }

    #[test]
    fn rebase_onto_still_failing_compiler_hits_early_cutoff_without_full_reduction() {
        let rev1 = rev_digest("cranelift-rev-1");
        let rev2 = rev_digest("cranelift-rev-2-still-buggy");
        let drv = CompilerReproDerivationV1::record(
            &rev1,
            "clif-opt",
            sample_seed_case(),
            ReductionBudget::default(),
            buggy_mul_oracle,
        )
        .expect("record derivation");

        let mut eval_counter = 0_u32;
        let outcome = rebase_repro_derivation(&drv, &rev2, ReductionBudget::default(), |case| {
            eval_counter += 1;
            buggy_mul_oracle(case)
        })
        .expect("rebase succeeds");

        match outcome {
            RebaseReproOutcome::EarlyCutoffStillFailing {
                new_compiler_revision_digest,
                previous_chain_digest,
                rebased_derivation,
                reduced_tree_id,
                oracle_evaluations,
                gate_receipt_digest,
            } => {
                assert_eq!(new_compiler_revision_digest, rev2);
                assert_eq!(previous_chain_digest, drv.chain_digest);
                assert_eq!(reduced_tree_id, drv.reduced_tree_id);
                assert_eq!(rebased_derivation.reduced_tree_id, drv.reduced_tree_id);
                assert_eq!(rebased_derivation.compiler_revision_digest, rev2);
                assert_ne!(rebased_derivation.chain_digest, drv.chain_digest);
                assert!(rebased_derivation.verify().is_ok());
                // Proves early cutoff executed ONLY 1 oracle call and skipped full reduction!
                assert_eq!(oracle_evaluations, 1);
                assert_eq!(eval_counter, 1);
                assert!(is_canonical_blake3_hex(&gate_receipt_digest));
            }
            other => panic!("expected EarlyCutoffStillFailing, got {other:?}"),
        }
    }

    #[test]
    fn rebase_when_minimized_ir_shifts_reruns_bounded_reduction_and_updates_chain_digest() {
        let rev1 = rev_digest("cranelift-rev-1");
        let rev2 = rev_digest("cranelift-rev-2-shifted-to-rotl");
        let drv = CompilerReproDerivationV1::record(
            &rev1,
            "clif-opt",
            sample_seed_case(),
            ReductionBudget::default(),
            buggy_mul_oracle,
        )
        .expect("record derivation");

        // On rev2, the `Op::Mul` bug is fixed (so old reduced_case passes!),
        // but `Op::RotateLeft` now miscompiles on the seed case -> minimized IR shifts!
        let shifted_oracle = |case: &Case| -> Result<DifferentialOracleVerdict> {
            let has_rotl = case
                .steps
                .iter()
                .any(|s| matches!(s, Step::Scalar { op: Op::RotateLeft, .. }));
            let mut observed = case.expected();
            if has_rotl && let Some(first) = observed.first_mut() {
                *first ^= 0xBEEF;
            }
            evaluate_against_model("clif-opt", case, observed)
        };

        let outcome =
            rebase_repro_derivation(&drv, &rev2, ReductionBudget::default(), shifted_oracle)
                .expect("rebase succeeds");

        match outcome {
            RebaseReproOutcome::ReReducedStillFailing {
                new_compiler_revision_digest,
                previous_chain_digest,
                previous_reduced_tree_id,
                rebased_derivation,
                oracle_evaluations,
                gate_receipt_digest,
            } => {
                assert_eq!(new_compiler_revision_digest, rev2);
                assert_eq!(previous_chain_digest, drv.chain_digest);
                assert_eq!(previous_reduced_tree_id, drv.reduced_tree_id);
                assert_ne!(rebased_derivation.reduced_tree_id, drv.reduced_tree_id);
                assert_ne!(rebased_derivation.chain_digest, drv.chain_digest);
                assert_eq!(
                    rebased_derivation.reduced_case.steps,
                    vec![Step::scalar(Op::RotateLeft, 0)]
                );
                assert_eq!(rebased_derivation.reduced_case.inputs, vec![[0, 0]]);
                assert!(rebased_derivation.verify().is_ok());
                assert!(oracle_evaluations > 2);
                assert!(is_canonical_blake3_hex(&gate_receipt_digest));
            }
            other => panic!("expected ReReducedStillFailing, got {other:?}"),
        }
    }

    #[test]
    fn rebase_and_reduction_budget_exhaustion_fails_closed() {
        let rev1 = rev_digest("cranelift-rev-1");
        let rev2 = rev_digest("cranelift-rev-2-shifted");
        let drv = CompilerReproDerivationV1::record(
            &rev1,
            "clif-opt",
            sample_seed_case(),
            ReductionBudget::default(),
            buggy_mul_oracle,
        )
        .expect("record derivation");

        let shifted_oracle = |case: &Case| -> Result<DifferentialOracleVerdict> {
            let has_rotl = case
                .steps
                .iter()
                .any(|s| matches!(s, Step::Scalar { op: Op::RotateLeft, .. }));
            let mut observed = case.expected();
            if has_rotl && let Some(first) = observed.first_mut() {
                *first ^= 0xBEEF;
            }
            evaluate_against_model("clif-opt", case, observed)
        };

        // 1. Zero evaluation budget fails closed immediately.
        let zero_budget = ReductionBudget {
            max_evaluations: 0,
            max_reduction_steps: 16,
        };
        let out_zero =
            rebase_repro_derivation(&drv, &rev2, zero_budget, shifted_oracle).expect("returns ok");
        assert!(matches!(
            out_zero,
            RebaseReproOutcome::BudgetExhausted {
                evaluations_used: 0,
                ..
            }
        ));

        // 2. Tiny evaluation budget during re-reduction fails closed instead of returning partial reduction.
        let tiny_eval_budget = ReductionBudget {
            max_evaluations: 3,
            max_reduction_steps: 64,
        };
        let out_eval = rebase_repro_derivation(&drv, &rev2, tiny_eval_budget, shifted_oracle)
            .expect("returns ok");
        assert!(matches!(
            out_eval,
            RebaseReproOutcome::BudgetExhausted { .. }
        ));

        // 3. Tiny reduction step cap fails closed instead of returning non-minimal case.
        let tiny_step_budget = ReductionBudget {
            max_evaluations: 512,
            max_reduction_steps: 1,
        };
        let out_step = rebase_repro_derivation(&drv, &rev2, tiny_step_budget, shifted_oracle)
            .expect("returns ok");
        assert!(matches!(
            out_step,
            RebaseReproOutcome::BudgetExhausted { .. }
        ));
    }
}
