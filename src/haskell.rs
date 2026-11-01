use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

/// Emit a standalone Haskell program with strict loop accumulators.
/// Buffer calls use immutable input words and return the scalar word before all output words.
pub fn source(case: &Case) -> String {
    case.validate().expect("Haskell source needs a valid case");
    let mut source = String::from(
        "{-# LANGUAGE BangPatterns #-}\n\nimport Data.Bits\nimport Data.Int\nimport Data.List (foldl')\nimport Data.Word\n\nsignedValue :: Word64 -> Int64\nsignedValue = fromIntegral\n\nsignedLess :: Word64 -> Word64 -> Bool\nsignedLess left right = signedValue left < signedValue right\n\n",
    );
    if case.buffers.is_some() {
        source.push_str("generated :: Word64 -> Word64 -> [Word64] -> [Word64]\ngenerated input y inputWords =\n  let x0 = input\n");
    } else {
        source.push_str(
            "generated :: Word64 -> Word64 -> Word64\ngenerated input y =\n  let x0 = input\n",
        );
    }
    let mut outputs = case
        .buffers
        .as_ref()
        .map_or_else(Vec::new, |buffers| vec!["0".to_owned(); buffers.output_len]);
    let mut current = "x0".to_owned();
    for (index, step) in case.steps.iter().enumerate() {
        let next = format!("x{}", index + 1);
        if let Step::Store { index: slot } = *step {
            let output = format!("output{index}");
            writeln!(source, "      {output} = {current}").unwrap();
            outputs[slot] = output;
        }
        let expression = match *step {
            Step::Load { index } => format!("inputWords !! {index}"),
            Step::Store { .. } => current.clone(),
            Step::Scalar { op, immediate } => {
                haskell_op(op, &current, &format!("y `xor` {immediate}"))
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let rhs = format!("y `xor` {immediate}");
                let comparison = match condition {
                    Condition::Equal => format!("{current} == (y `xor` {pivot})"),
                    Condition::UnsignedLess => format!("{current} < (y `xor` {pivot})"),
                    Condition::SignedLess => {
                        format!("signedLess {current} (y `xor` {pivot})")
                    }
                };
                format!(
                    "if {comparison} then {} else {}",
                    haskell_op(then_op, &current, &rhs),
                    haskell_op(else_op, &current, &rhs)
                )
            }
            Step::Switch {
                ref cases,
                default: (op, immediate),
            } => {
                let mut expression = format!("case {current} of {{ ");
                for &(label, op, immediate) in cases {
                    write!(
                        expression,
                        "{label} -> {}; ",
                        haskell_op(op, &current, &format!("y `xor` {immediate}"))
                    )
                    .unwrap();
                }
                write!(
                    expression,
                    "_ -> {} }}",
                    haskell_op(op, &current, &format!("y `xor` {immediate}"))
                )
                .unwrap();
                expression
            }
            Step::Loop {
                limit,
                op,
                immediate,
            } => {
                let body = haskell_op(op, "value", &format!("y `xor` {immediate} `xor` index"));
                format!(
                    "foldl' (\\ !value index -> {body}) {current} (take (fromIntegral (y `mod` {limit})) [0..])",
                    limit = u64::from(limit) + 1
                )
            }
        };
        writeln!(source, "      {next} = {expression}").unwrap();
        current = next;
    }
    if case.buffers.is_some() {
        writeln!(
            source,
            "  in [{}]\n\ninputs :: [(Word64, Word64)]\ninputs = [",
            std::iter::once(format!("{current} `xor` rotateL y 17"))
                .chain(outputs)
                .collect::<Vec<_>>()
                .join(", ")
        )
        .unwrap();
    } else {
        writeln!(
            source,
            "  in {current} `xor` rotateL y 17\n\ninputs :: [(Word64, Word64)]\ninputs = ["
        )
        .unwrap();
    }
    for (index, [a, b]) in case.inputs.iter().enumerate() {
        let separator = if index + 1 == case.inputs.len() {
            ""
        } else {
            ","
        };
        writeln!(source, "  ({a}, {b}){separator}").unwrap();
    }
    if let Some(buffers) = &case.buffers {
        writeln!(source, "  ]\n\ninputWords :: [Word64]\ninputWords = [{}]\n\nmain :: IO ()\nmain = mapM_ (\\(a, b) -> mapM_ print (generated a b inputWords)) inputs",
            buffers.input.iter().map(u64::to_string).collect::<Vec<_>>().join(", ")).unwrap();
    } else {
        source.push_str("  ]\n\nmain :: IO ()\nmain = mapM_ (print . uncurry generated) inputs\n");
    }
    source
}

fn haskell_op(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("{x} + ({rhs})"),
        Op::Sub => format!("{x} - ({rhs})"),
        Op::Mul => format!("{x} * ({rhs})"),
        Op::Xor => format!("{x} `xor` ({rhs})"),
        Op::And => format!("{x} .&. ({rhs})"),
        Op::Or => format!("{x} .|. ({rhs})"),
        Op::Shl => format!("shiftL {x} (fromIntegral (({rhs}) .&. 63))"),
        Op::Shr => format!("shiftR {x} (fromIntegral (({rhs}) .&. 63))"),
        Op::SignedShr => {
            format!("fromIntegral (shiftR (signedValue {x}) (fromIntegral (({rhs}) .&. 63)))")
        }
        Op::RotateLeft => format!("rotateL {x} (fromIntegral (({rhs}) .&. 63))"),
    }
}
