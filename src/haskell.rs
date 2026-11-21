use crate::case::Case;
use crate::evaluator::{Condition, Operand, SLOTS, Step};
use crate::integer::Op;
use std::fmt::Write;

/// Helpers that only case schema 2 programs call. Every division keeps x on a trap input.
const OBSERVED_HELPERS: &str = "unsignedDiv :: Integral a => a -> a -> a\nunsignedDiv x r = if r == 0 then x else x `quot` r\n\nunsignedRem :: Integral a => a -> a -> a\nunsignedRem x r = if r == 0 then x else x `rem` r\n\nsignedDiv :: (Integral u, Integral s, Bounded s) => u -> s -> s -> u\nsignedDiv x left right = if right == 0 || (left == minBound && right == -1) then x else fromIntegral (left `quot` right)\n\nsignedRem :: (Integral u, Integral s, Bounded s) => u -> s -> s -> u\nsignedRem x left right = if right == 0 || (left == minBound && right == -1) then x else fromIntegral (left `rem` right)\n\nchecksum :: Word64 -> Word64 -> Word64\nchecksum h x = rotateL h 7 `xor` x\n\n";

/// Emit a standalone Haskell program with strict loop accumulators.
/// Buffer calls use immutable input words and return the scalar word before all output words.
/// Case schema 2 folds every accumulator into the checksum `h`.
pub fn source(case: &Case) -> String {
    case.validate().expect("Haskell source needs a valid case");
    let observed = case.observes_every_step();
    let mut source = String::from(
        "{-# LANGUAGE BangPatterns #-}\n\nimport Data.Bits\nimport Data.Int\nimport Data.List (foldl')\nimport Data.Word\n\nsignedValue :: Word64 -> Int64\nsignedValue = fromIntegral\n\nsignedLess :: Word64 -> Word64 -> Bool\nsignedLess left right = signedValue left < signedValue right\n\n",
    );
    if observed {
        source.push_str(OBSERVED_HELPERS);
    }
    if case.buffers.is_some() {
        source.push_str("generated :: Word64 -> Word64 -> [Word64] -> [Word64]\ngenerated input y inputWords =\n  let x0 = input\n");
    } else {
        source.push_str(
            "generated :: Word64 -> Word64 -> Word64\ngenerated input y =\n  let x0 = input\n",
        );
    }
    if observed {
        source.push_str("      h0 = 0\n");
    }
    let mut outputs = case
        .buffers
        .as_ref()
        .map_or_else(Vec::new, |buffers| vec!["0".to_owned(); buffers.output_len]);
    let mut slots: [String; SLOTS] = std::array::from_fn(|_| "(0 :: Word64)".to_owned());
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
            Step::Save { slot } => {
                slots[slot] = current.clone();
                current.clone()
            }
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => haskell_op(op, &current, &haskell_operand(operand, immediate, &slots)),
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
                operand,
                mask,
                ..
            } => {
                let rhs = haskell_operand(operand, immediate, &slots);
                let comparison = match condition {
                    Condition::Equal if mask == u64::MAX => {
                        format!("{current} == (y `xor` {pivot})")
                    }
                    Condition::Equal => {
                        format!("({current} .&. {mask}) == ((y `xor` {pivot}) .&. {mask})")
                    }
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
                operand,
            } => {
                let rhs = match operand {
                    Operand::Mixed => format!("y `xor` {immediate} `xor` index"),
                    _ => format!(
                        "({}) `xor` index",
                        haskell_operand(operand, immediate, &slots)
                    ),
                };
                let body = haskell_op(op, "value", &rhs);
                format!(
                    "foldl' (\\ !value index -> {body}) {current} (take (fromIntegral (y `mod` {limit})) [0..])",
                    limit = u64::from(limit) + 1
                )
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => haskell_narrow(
                op,
                bits,
                signed,
                &current,
                &haskell_operand(operand, immediate, &slots),
            ),
        };
        writeln!(source, "      {next} = {expression}").unwrap();
        if observed {
            writeln!(source, "      h{} = checksum h{index} {next}", index + 1).unwrap();
        }
        current = next;
    }
    let observed_word = if observed {
        format!("h{}", case.steps.len())
    } else {
        current
    };
    if case.buffers.is_some() {
        writeln!(
            source,
            "  in [{}]\n\ninputs :: [(Word64, Word64)]\ninputs = [",
            std::iter::once(format!("{observed_word} `xor` rotateL y 17"))
                .chain(outputs)
                .collect::<Vec<_>>()
                .join(", ")
        )
        .unwrap();
    } else {
        writeln!(
            source,
            "  in {observed_word} `xor` rotateL y 17\n\ninputs :: [(Word64, Word64)]\ninputs = ["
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

/// The right operand. `input` is the first argument, and slots hold the saved accumulators.
fn haskell_operand(operand: Operand, immediate: u64, slots: &[String; SLOTS]) -> String {
    match operand {
        Operand::Mixed => format!("y `xor` {immediate}"),
        Operand::Constant => format!("({immediate} :: Word64)"),
        Operand::Input => "y".to_owned(),
        Operand::First => "input".to_owned(),
        Operand::Saved(slot) => slots[slot].clone(),
    }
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
        Op::UnsignedDiv => format!("unsignedDiv {x} ({rhs})"),
        Op::UnsignedRem => format!("unsignedRem {x} ({rhs})"),
        Op::SignedDiv => format!("signedDiv {x} (signedValue {x}) (signedValue ({rhs}))"),
        Op::SignedRem => format!("signedRem {x} (signedValue {x}) (signedValue ({rhs}))"),
        Op::UnsignedMin => format!("min {x} ({rhs})"),
        Op::UnsignedMax => format!("max {x} ({rhs})"),
        Op::SignedMin => {
            format!("(fromIntegral (min (signedValue {x}) (signedValue ({rhs}))) :: Word64)")
        }
        Op::SignedMax => {
            format!("(fromIntegral (max (signedValue {x}) (signedValue ({rhs}))) :: Word64)")
        }
        Op::LeadingZeros => format!("(fromIntegral (countLeadingZeros {x}) :: Word64)"),
        Op::TrailingZeros => format!("(fromIntegral (countTrailingZeros {x}) :: Word64)"),
        Op::PopCount => format!("(fromIntegral (popCount {x}) :: Word64)"),
        Op::ByteSwap => format!("byteSwap64 {x}"),
    }
}

/// Apply one operation in the native `bits`-bit word type, then extend the result to Word64.
fn haskell_narrow(op: Op, bits: u32, signed: bool, x: &str, rhs: &str) -> String {
    let (unsigned_type, signed_type) = (format!("Word{bits}"), format!("Int{bits}"));
    let shift = bits - 1;
    let (left, right) = (
        format!("(fromIntegral n :: {signed_type})"),
        format!("(fromIntegral r :: {signed_type})"),
    );
    let value = match op {
        Op::Add => "n + r".to_owned(),
        Op::Sub => "n - r".to_owned(),
        Op::Mul => "n * r".to_owned(),
        Op::Xor => "n `xor` r".to_owned(),
        Op::And => "n .&. r".to_owned(),
        Op::Or => "n .|. r".to_owned(),
        Op::Shl => format!("shiftL n (fromIntegral (r .&. {shift}))"),
        Op::Shr => format!("shiftR n (fromIntegral (r .&. {shift}))"),
        Op::SignedShr => format!("fromIntegral (shiftR {left} (fromIntegral (r .&. {shift})))"),
        Op::RotateLeft => format!("rotateL n (fromIntegral (r .&. {shift}))"),
        Op::UnsignedDiv => "unsignedDiv n r".to_owned(),
        Op::UnsignedRem => "unsignedRem n r".to_owned(),
        Op::SignedDiv => format!("signedDiv n {left} {right}"),
        Op::SignedRem => format!("signedRem n {left} {right}"),
        Op::UnsignedMin => "min n r".to_owned(),
        Op::UnsignedMax => "max n r".to_owned(),
        Op::SignedMin => format!("fromIntegral (min {left} {right})"),
        Op::SignedMax => format!("fromIntegral (max {left} {right})"),
        Op::LeadingZeros => "fromIntegral (countLeadingZeros n)".to_owned(),
        Op::TrailingZeros => "fromIntegral (countTrailingZeros n)".to_owned(),
        Op::PopCount => "fromIntegral (popCount n)".to_owned(),
        Op::ByteSwap => match bits {
            8 => "n".to_owned(),
            _ => format!("byteSwap{bits} n"),
        },
    };
    let extend = if signed {
        format!("fromIntegral (fromIntegral value :: {signed_type}) :: Word64")
    } else {
        "fromIntegral value :: Word64".to_owned()
    };
    format!(
        "let {{ n = fromIntegral {x} :: {unsigned_type}; r = fromIntegral ({rhs}) :: {unsigned_type}; value = ({value}) :: {unsigned_type} }} in {extend}"
    )
}
