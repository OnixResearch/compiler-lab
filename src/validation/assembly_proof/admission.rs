pub(super) use crate::case_contract::{Contract, Tactic};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Supplement {
    pub schema: u32,
    pub generation: serde_json::Value,
    #[serde(default)]
    pub lemmas: Vec<Lemma>,
    #[serde(default)]
    pub stages: BTreeMap<String, Vec<Tactic>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lemma {
    pub statement: String,
    pub proof: Vec<Tactic>,
}

const RULES: &[&str] = &[
    "lab_case",
    "lab_spec",
    "lab_recursive_spec",
    "lab_eval",
    "lab_steps",
    "lab_step",
    "lab_operation",
    "lab_test",
    "lab_iter",
    "lab_scan",
    "lab_switch",
    "LAB_LOOP_EXACT",
    "LAB_LOOP_EXACT_PAIR",
    "LAB_SCAN_FULL",
    "LAB_SCAN_SATURATED",
    "lab_spec_equivalence",
    "lab_recursive_equivalence",
    "lab_rotation_rule",
    "lab_signed_comparison",
    "lab_pre",
    "lab_contract",
    "LET_DEF",
    "LET_END_DEF",
    "DIMINDEX_64",
    "VAL_BOUND",
    "VAL_WORD",
    "LAB_FST_COND",
    "LAB_SND_COND",
    "FST",
    "SND",
    "PAIRWISE",
    "WORD_VAL",
    "WORD_XOR_0",
    "WORD_AND_0",
    "WORD_OR_0",
    "WORD_ADD_0",
    "WORD_SUB_0",
    "WORD_SUB_LZERO",
    "WORD_MUL",
    "WORD_ROL_ROR_GEN",
    "WORD_ROR_COMPOSE",
    "WORD_ROL_COMPOSE",
    "WORD_JROL_JROR",
    "word_jrol",
    "word_jror",
    "word_jshl",
    "word_jshr",
    "word_jushr",
    "BIT_WORD_XOR",
    "BIT_WORD_XOR_ALT",
    "BIT_WORD_AND",
    "BIT_WORD_OR",
    "BIT_WORD_0",
    "BIT_WORD_ROL",
    "BIT_WORD_ROR",
    "BIT_WORD_SHL",
    "BIT_WORD_USHR",
    "WORD_EQ_BITS",
    "VAL_WORD_AND_MASK_WORD",
    "MOD_LT",
    "MOD_MOD_REFL",
    "ADD_CLAUSES",
    "MULT_CLAUSES",
    "ARITH",
];

pub(super) fn term(text: &str) -> Result<()> {
    ensure!(
        !text.is_empty() && text.len() <= 8192,
        "The HOL term size is invalid"
    );
    ensure!(
        text.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_ '()[]\\/!.?:<>=~&+*-%,\n\r\t".contains(&c)),
        "The HOL term contains a forbidden character"
    );
    ensure!(
        !text.contains("(*") && !text.contains("*)"),
        "HOL comments are not permitted"
    );
    Ok(())
}

fn tactics(proof: &[Tactic], lemma_count: usize) -> Result<()> {
    ensure!(proof.len() <= 64, "The tactic count exceeds its bound");
    for tactic in proof {
        match tactic {
            Tactic::Rewrite { rules }
            | Tactic::AsmRewrite { rules }
            | Tactic::Simp { rules }
            | Tactic::AsmSimp { rules }
            | Tactic::Meson { rules }
            | Tactic::AsmMeson { rules } => {
                ensure!(rules.len() <= 32, "The rewrite list exceeds its bound");
                for rule in rules {
                    let lemma = rule
                        .strip_prefix("lab_supplement_lemma_")
                        .and_then(|index| index.parse::<usize>().ok())
                        .filter(|index| *index < lemma_count)
                        .is_some_and(|index| rule == &format!("lab_supplement_lemma_{index}"));
                    ensure!(
                        RULES.contains(&rule.as_str()) || lemma,
                        "The theorem name is not permitted: {rule}"
                    );
                }
            }
            Tactic::Cases { term: value } => term(value)?,
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn validate(contract: Option<&Contract>, supplement: Option<&Supplement>) -> Result<()> {
    let count = supplement.map_or(0, |value| value.lemmas.len());
    if let Some(contract) = contract {
        term(&contract.precondition)?;
        term(&contract.predicate)?;
        tactics(&contract.proof, count)?;
    }
    if let Some(supplement) = supplement {
        ensure!(supplement.schema == 1, "The supplement schema differs");
        ensure!(count <= 16, "The lemma count exceeds its bound");
        ensure!(
            serde_json::to_vec(&supplement.generation)?.len() <= 16384,
            "The generation metadata exceeds its bound"
        );
        for (index, lemma) in supplement.lemmas.iter().enumerate() {
            term(&lemma.statement)?;
            tactics(&lemma.proof, index)?;
        }
        for (stage, proof) in &supplement.stages {
            ensure!(
                matches!(
                    stage.as_str(),
                    "machine-final" | "contract" | "specification" | "recursive-specification"
                ),
                "The supplement stage is not permitted: {stage}"
            );
            tactics(proof, count)?;
        }
    }
    Ok(())
}

pub(super) fn sequence(proof: &[Tactic]) -> String {
    if proof.is_empty() {
        return "ALL_TAC".into();
    }
    proof
        .iter()
        .map(|tactic| match tactic {
            Tactic::Rewrite { rules } => format!("REWRITE_TAC[{}]", rules.join(";")),
            Tactic::AsmRewrite { rules } => format!("ASM_REWRITE_TAC[{}]", rules.join(";")),
            Tactic::Simp { rules } => format!("SIMP_TAC[{}]", rules.join(";")),
            Tactic::AsmSimp { rules } => format!("ASM_SIMP_TAC[{}]", rules.join(";")),
            Tactic::Meson { rules } => format!("MESON_TAC[{}]", rules.join(";")),
            Tactic::AsmMeson { rules } => format!("ASM_MESON_TAC[{}]", rules.join(";")),
            Tactic::WordBitwise => "WORD_BITWISE_TAC".into(),
            Tactic::WordArithmetic => "WORD_ARITH_TAC".into(),
            Tactic::Arithmetic => "ARITH_TAC".into(),
            Tactic::AsmArithmetic => "ASM_ARITH_TAC".into(),
            Tactic::Contained => "CONTAINED_TAC".into(),
            Tactic::DischargeMemoryInbounds => "DISCHARGE_CONCRETE_MEMACCESS_INBOUNDS_TAC".into(),
            Tactic::Reduce => {
                "(CONV_TAC (WORD_REDUCE_CONV THENC NUM_REDUCE_CONV) THEN REWRITE_TAC[])".into()
            }
            Tactic::Gen => "REPEAT GEN_TAC".into(),
            Tactic::Strip => "REPEAT STRIP_TAC".into(),
            Tactic::Conj => "REPEAT CONJ_TAC".into(),
            Tactic::Induct => "INDUCT_TAC".into(),
            Tactic::Cases { term } => format!("ASM_CASES_TAC `{term}`"),
        })
        .collect::<Vec<_>>()
        .join(" THEN ")
}

pub(super) fn stage(supplement: Option<&Supplement>, name: &str) -> String {
    sequence(
        supplement
            .and_then(|value| value.stages.get(name))
            .map_or(&[], Vec::as_slice),
    )
}

pub(super) fn lemmas(supplement: Option<&Supplement>) -> String {
    let mut result = String::new();
    if let Some(supplement) = supplement {
        for (index, lemma) in supplement.lemmas.iter().enumerate() {
            writeln!(result, "let lab_supplement_lemma_{index} = prove (`{}`, lab_retain_goal \"supplement-lemma-{index}\" THEN TRY({}) THEN lab_retain_goal \"unclosed-supplement-lemma-{index}\");;",
                lemma.statement, sequence(&lemma.proof)).unwrap();
            writeln!(result, "let _ = if hyp lab_supplement_lemma_{index} <> [] then failwith \"Unexpected lemma hypothesis\";;").unwrap();
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hol_terms_cannot_escape_the_quote() {
        for text in [
            "`;; new_axiom `F",
            "\"",
            "(* hidden *)",
            "x; exit 0",
            "x\u{0}",
        ] {
            assert!(term(text).is_err());
        }
        assert!(term("\\x y r:int64. bit 0 r <=> ~(bit 0 x <=> bit 0 y)").is_ok());
    }

    #[test]
    fn containment_tactics_are_the_only_memory_vocabulary() {
        for (name, expected) in [
            (serde_json::json!({"tactic": "contained"}), "CONTAINED_TAC"),
            (
                serde_json::json!({"tactic": "discharge_memory_inbounds"}),
                "DISCHARGE_CONCRETE_MEMACCESS_INBOUNDS_TAC",
            ),
        ] {
            let tactic: Tactic = serde_json::from_value(name).unwrap();
            assert_eq!(sequence(&[tactic]), expected);
        }
        for tactic in [
            "contained",
            "contained_tac",
            "discharge_memory_inbounds_tac",
        ] {
            let parsed = serde_json::from_value::<Tactic>(serde_json::json!({"tactic": tactic}));
            assert_eq!(parsed.is_ok(), tactic == "contained", "{tactic}");
        }
    }

    #[test]
    fn raw_ocaml_and_mutation_commands_are_not_tactics() {
        for tactic in [
            "new_axiom",
            "new_definition",
            "claim",
            "specification",
            "exit",
        ] {
            assert!(
                serde_json::from_value::<Tactic>(serde_json::json!({"tactic": tactic})).is_err()
            );
        }
        assert!(
            tactics(
                &[Tactic::Rewrite {
                    rules: vec!["new_axiom `T`".into()]
                }],
                0
            )
            .is_err()
        );
        assert!(
            tactics(
                &[Tactic::Rewrite {
                    rules: vec!["lab_supplement_lemma_0".into()]
                }],
                0
            )
            .is_err()
        );
    }
}
