use crate::case::Case;
use crate::case_contract::Contract;
use crate::evaluator::{Condition, Operand, Step};
use crate::integer::Op;
use anyhow::{Context, Result, ensure};
use quote::{ToTokens, quote};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

pub(super) const ENTRY: &str = "compiler_lab_probe";
const ATTRS: &str = "#[unsafe(no_mangle)]\n#[inline(never)]\n";
const ARGS: &str = "pub extern \"C\" fn compiler_lab_probe(x: u64, y: u64)";
const ROTATION: &str = "((y << 17u32) | (y >> 47u32))";
const PARITY: &str = "(((x ^ y) ^ ((y << 17u32) | (y >> 47u32))) & 1u64)";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Variant {
    Original,
    RejectedSource,
    DifferentSource,
    DifferentSpecification,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sources {
    pub verus: String,
    pub rust: String,
    pub specification_samples: Vec<u64>,
    pub contract: Option<Contract>,
    pub correspondence: Vec<Span>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Span {
    pub verus_start: usize,
    pub verus_end: usize,
    pub rust_start: usize,
    pub rust_end: usize,
}

pub(super) fn parity_case(case: &Case) -> bool {
    matches!(
        case.steps.as_slice(),
        [Step::Scalar {
            op: Op::Xor,
            immediate: 0,
            operand: Operand::Mixed,
            wide: false,
        }]
    )
}

#[derive(Clone, Copy)]
enum Restatement {
    Parity,
    Range,
    False,
}

fn restatement(contract: &Contract) -> Result<Restatement> {
    ensure!(
        contract.precondition == "\\x y:int64. T",
        "The Verus artifact profile cannot restate this contract precondition"
    );
    match contract.predicate.as_str() {
        "\\x y r:int64. bit 0 r <=> ~(bit 0 (word_xor x y) <=> bit 0 (word_rol y 17))" => {
            Ok(Restatement::Parity)
        }
        "\\x y r:int64. val r < 18446744073709551616" => Ok(Restatement::Range),
        "\\x y r:int64. F" => Ok(Restatement::False),
        _ => anyhow::bail!("The Verus artifact profile cannot restate this contract predicate"),
    }
}

fn selected_contract(case: &Case) -> Result<Option<Contract>> {
    let contract = match &case.contract {
        Some(contract) => Some(contract.clone()),
        None if parity_case(case) => Some(serde_json::from_str(include_str!("xor-parity.json"))?),
        None => None,
    };
    if let Some(contract) = &contract {
        restatement(contract)?;
    }
    Ok(contract)
}

pub(super) fn emit(case: &Case, variant: Variant) -> Result<Sources> {
    case.validate()?;
    anyhow::ensure!(
        case.schema == crate::case::SCHEMA,
        "The Verus artifact profile models case schema {} only",
        crate::case::SCHEMA
    );
    anyhow::ensure!(
        case.buffers.is_none(),
        "The Verus artifact profile accepts scalar arguments only"
    );
    let selected = selected_contract(case)?;
    let contract = if variant == Variant::Original {
        selected
    } else {
        None
    };
    let property = contract.as_ref().map(restatement).transpose()?;
    let parity_contract = matches!(property, Some(Restatement::Parity));
    let mut computation = String::from("    let v0 = x;\n");
    let mut current = 0usize;
    for step in &case.steps {
        match *step {
            Step::Scalar { op, immediate, .. } => {
                let expression =
                    operation(op, &format!("v{current}"), &format!("(y ^ {immediate}u64)"));
                current += 1;
                writeln!(computation, "    let v{current} = {expression};")?;
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
                ..
            } => {
                let x = format!("v{current}");
                let rhs = format!("(y ^ {immediate}u64)");
                let pivot = format!("(y ^ {pivot}u64)");
                let test = match condition {
                    Condition::Equal => format!("{x} == {pivot}"),
                    Condition::UnsignedLess => format!("{x} < {pivot}"),
                    Condition::SignedLess => format!("({x} as i64) < ({pivot} as i64)"),
                };
                current += 1;
                writeln!(
                    computation,
                    "    let v{current} = if {test} {{ {} }} else {{ {} }};",
                    operation(then_op, &x, &rhs),
                    operation(else_op, &x, &rhs)
                )?;
            }
            Step::Switch { ref cases, default } => {
                let x = format!("v{current}");
                let mut expression = operation(default.0, &x, &format!("(y ^ {}u64)", default.1));
                for &(label, op, immediate) in cases.iter().rev() {
                    expression = format!(
                        "if {x} == {label}u64 {{ {} }} else {{ {expression} }}",
                        operation(op, &x, &format!("(y ^ {immediate}u64)"))
                    );
                }
                current += 1;
                writeln!(computation, "    let v{current} = {expression};")?;
            }
            Step::Loop {
                limit,
                op,
                immediate,
                ..
            } => {
                for index in 0..limit {
                    let x = format!("v{current}");
                    let rhs = format!("(y ^ {immediate}u64 ^ {index}u64)");
                    current += 1;
                    writeln!(
                        computation,
                        "    let v{current} = if {index}u64 < y % {}u64 {{ {} }} else {{ {x} }};",
                        u64::from(limit) + 1,
                        operation(op, &x, &rhs)
                    )?;
                }
            }
            Step::Load { .. } | Step::Store { .. } => {
                anyhow::bail!("The Verus artifact profile accepts scalar arguments only");
            }
            Step::Save { .. } | Step::Narrow { .. } => {
                anyhow::bail!("The Verus artifact profile accepts case schema 1 steps only");
            }
        }
    }
    let tail = format!("v{current} ^ {ROTATION}");
    let wrong_spec = variant == Variant::DifferentSpecification;
    let wrong_body = variant != Variant::Original;
    let spec_tail = if wrong_spec {
        format!("({tail}) ^ 1u64")
    } else {
        tail.clone()
    };
    let body_tail = if wrong_body {
        format!("({tail}) ^ 1u64")
    } else {
        tail
    };
    let specification = format!(
        "pub open spec fn lab_spec(x: u64, y: u64) -> u64 {{\n{computation}    {spec_tail}\n}}\n"
    );
    let before_ghost = format!("{{\n{computation}    let result = {body_tail};\n");
    let ghost = if parity_contract {
        format!(
            "    proof {{\n        assert(((((x ^ (y ^ 0u64)) ^ {ROTATION})) & 1u64) == {PARITY}) by (bit_vector);\n    }}\n"
        )
    } else {
        String::new()
    };
    let after_ghost = "    result\n}\n";
    let mut postconditions = String::from("    ensures result == lab_spec(x, y),\n");
    match property {
        Some(Restatement::Parity) => {
            writeln!(postconditions, "        (result & 1u64) == {PARITY},")?
        }
        Some(Restatement::Range) => {
            postconditions.push_str("        (result as int) < 18446744073709551616,\n")
        }
        Some(Restatement::False) => postconditions.push_str("        false,\n"),
        None => {}
    }
    let samples: Vec<u64> = case
        .expected()
        .into_iter()
        .map(|value| value ^ u64::from(wrong_spec))
        .collect();
    let mut sample_proof = String::from("proof fn lab_samples() {\n");
    for ([x, y], result) in case.inputs.iter().zip(&samples) {
        writeln!(
            sample_proof,
            "    assert(lab_spec({x}u64, {y}u64) == {result}u64) by (compute);"
        )?;
    }
    sample_proof.push_str("}\n");
    let mut verus = format!("use vstd::prelude::*;\nverus! {{\n{specification}");
    let mut rust = String::from("#![no_std]\n");
    let mut correspondence = Vec::new();
    copy_segment(
        &mut verus,
        &mut rust,
        &mut correspondence,
        &format!("{ATTRS}{ARGS}"),
    );
    verus.push_str(" -> (result: u64)\n");
    verus.push_str(&postconditions);
    rust.push_str(" -> u64\n");
    copy_segment(&mut verus, &mut rust, &mut correspondence, &before_ghost);
    verus.push_str(&ghost);
    copy_segment(&mut verus, &mut rust, &mut correspondence, after_ghost);
    verus.push_str(&sample_proof);
    verus.push_str("}\n");
    let result = Sources {
        verus,
        rust,
        specification_samples: samples,
        contract,
        correspondence,
    };
    check_correspondence(&result)?;
    Ok(result)
}

fn copy_segment(verus: &mut String, rust: &mut String, spans: &mut Vec<Span>, text: &str) {
    spans.push(Span {
        verus_start: verus.len(),
        verus_end: verus.len() + text.len(),
        rust_start: rust.len(),
        rust_end: rust.len() + text.len(),
    });
    verus.push_str(text);
    rust.push_str(text);
}

pub(super) fn check_correspondence(source: &Sources) -> Result<()> {
    ensure!(
        source.correspondence.len() == 3,
        "The source map shape differs"
    );
    let mut erased = String::from("#![no_std]\n");
    for (index, span) in source.correspondence.iter().enumerate() {
        let verified = source
            .verus
            .get(span.verus_start..span.verus_end)
            .context("The Verus source span is invalid")?;
        let compiled = source
            .rust
            .get(span.rust_start..span.rust_end)
            .context("The Rust source span is invalid")?;
        ensure!(verified == compiled, "The executable source bytes differ");
        erased.push_str(verified);
        if index == 0 {
            erased.push_str(" -> u64\n");
        }
    }
    ensure!(
        erased == source.rust,
        "Ghost erasure does not reproduce the complete Rust source"
    );
    let parsed = syn::parse_file(&erased).context("The erased source is not Rust")?;
    ensure!(parsed.items.len() == 1, "The erased source has extra items");
    let syn::Item::Fn(function) = &parsed.items[0] else {
        anyhow::bail!("The erased item is not a function")
    };
    ensure!(
        function.sig.ident == ENTRY && function.sig.abi.is_some(),
        "The probe ABI differs"
    );
    let verified =
        verus_syn::parse_file(&source.verus).context("The verified source is not Verus")?;
    ensure!(
        verified.items.len() == 2,
        "The verified source has extra or missing items"
    );
    let verus_syn::Item::Macro(item) = &verified.items[1] else {
        anyhow::bail!("The Verus macro is absent")
    };
    ensure!(
        item.mac.path.is_ident("verus"),
        "The verified source uses a different macro"
    );
    let inner: verus_syn::File = verus_syn::parse2(item.mac.tokens.clone())?;
    let functions: Vec<_> = inner
        .items
        .iter()
        .filter_map(|item| match item {
            verus_syn::Item::Fn(function) if function.sig.ident == ENTRY => Some(function),
            _ => None,
        })
        .collect();
    ensure!(functions.len() == 1, "The verified probe is not unique");
    ensure!(
        functions[0].sig.inputs.to_token_stream().to_string()
            == function.sig.inputs.to_token_stream().to_string(),
        "The verified argument types differ"
    );
    let verified_attrs = &functions[0].attrs;
    let compiled_attrs = &function.attrs;
    ensure!(
        quote!(#(#verified_attrs)*).to_string() == quote!(#(#compiled_attrs)*).to_string(),
        "The verified function attributes differ"
    );
    Ok(())
}

fn operation(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("{x}.wrapping_add({rhs})"),
        Op::Sub => format!("{x}.wrapping_sub({rhs})"),
        Op::Mul => format!("{x}.wrapping_mul({rhs})"),
        Op::Xor => format!("{x} ^ {rhs}"),
        Op::And => format!("{x} & {rhs}"),
        Op::Or => format!("{x} | {rhs}"),
        Op::Shl => format!("{x} << (({rhs} & 63u64) as u32)"),
        Op::Shr => format!("{x} >> (({rhs} & 63u64) as u32)"),
        Op::SignedShr => format!("(({x} as i64) >> (({rhs} & 63u64) as u32)) as u64"),
        Op::RotateLeft => format!(
            "({x} << (({rhs} & 63u64) as u32)) | ({x} >> ((0u64.wrapping_sub({rhs}) & 63u64) as u32))"
        ),
        _ => unreachable!("The Verus artifact profile accepts case schema 1 operations only"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_map_covers_the_complete_executable_function() {
        let case: Case = serde_json::from_str(include_str!("xor.json")).unwrap();
        let mut source = emit(&case, Variant::Original).unwrap();
        source.rust = source.rust.replace("let result = v1", "let result = v0");
        assert!(check_correspondence(&source).is_err());
    }
    #[test]
    fn wrong_specification_has_a_distinct_sample_path() {
        let case: Case = serde_json::from_str(include_str!("xor.json")).unwrap();
        let source = emit(&case, Variant::DifferentSpecification).unwrap();
        assert_ne!(source.specification_samples, case.expected());
    }
    #[test]
    fn unsupported_attached_contracts_fail_before_source_admission() {
        let mut case: Case = serde_json::from_str(include_str!("xor.json")).unwrap();
        let mut contract: Contract = serde_json::from_str(include_str!("xor-parity.json")).unwrap();
        contract.predicate = "\\x y r:int64. val r < 10".into();
        case.contract = Some(contract.clone());
        assert!(emit(&case, Variant::Original).is_err());
        contract.predicate = "\\x y r:int64. F".into();
        contract.precondition = "\\x y:int64. x = word 0".into();
        case.contract = Some(contract);
        assert!(emit(&case, Variant::Original).is_err());
    }
}
