use super::*;
use compiler_lab::case::{GenerationProfile, generate_with_profile};
use compiler_lab::evaluator::{Machine, Operand as ScalarOperand, Step as ScalarStep};
use compiler_lab::integer::Op as ScalarOp;
use sha2::{Digest, Sha256};
use std::fmt::Write;
use wide::{Op, Operand, Step, Word};

const HIGH_LIMB: &[u8] = include_bytes!("../../validation/integer_widths/high-limb.json");
const ORIGINAL: &[u8] = include_bytes!("../../validation/integer_widths/reduction-original.json");
const REDUCED: &[u8] = include_bytes!("../../validation/integer_widths/reduction-reduced.json");
const SCALAR_SEEDS: &[u8] = include_bytes!("../../validation/integer_widths/scalar-seeds.json");

#[test]
fn native_narrow_matrix() -> Result<()> {
    // Each tuple contains the fixed zero- and sign-extended answers for the
    // sign transition, the negative shift input, and its arithmetic shift by one.
    let widths = [
        (8, [0x80, 0xffff_ffff_ffff_ff80], [0x81, 0xffff_ffff_ffff_ff81], [0xc0, 0xffff_ffff_ffff_ffc0], 0x40),
        (16, [0x8000, 0xffff_ffff_ffff_8000], [0x8001, 0xffff_ffff_ffff_8001], [0xc000, 0xffff_ffff_ffff_c000], 0x4000),
        (32, [0x8000_0000, 0xffff_ffff_8000_0000], [0x8000_0001, 0xffff_ffff_8000_0001], [0xc000_0000, 0xffff_ffff_c000_0000], 0x4000_0000),
    ];
    let y = 0x8000_0000_0000_0001;
    let result_mask = 0x0000_0000_0003_0000; // rotl(y, 17)
    let upper = 0x5a5a_5a5a_0000_0000;
    let mut source = String::new();
    let mut driver = String::from("fn main() {\n");
    let mut checks = Vec::new();
    for (bits, boundary, negative, asr_one, lsr_one) in widths {
        let cases = [
            (ScalarOp::Add, boundary[0] - 1, 1, boundary),
            (ScalarOp::Shl, negative[0], u64::from(bits), negative),
            (ScalarOp::Shl, negative[0], u64::from(bits + 1), [2, 2]),
            (ScalarOp::Shr, negative[0], u64::from(bits), negative),
            (ScalarOp::Shr, negative[0], u64::from(bits + 1), [lsr_one; 2]),
            (ScalarOp::SignedShr, negative[0], u64::from(bits), negative),
            (ScalarOp::SignedShr, negative[0], u64::from(bits + 1), asr_one),
        ];
        for (op, x, rhs, answers) in cases {
            for (mode, accumulator) in answers.into_iter().enumerate() {
                let signed = mode == 1;
                let x = x | upper;
                let expected = accumulator ^ result_mask;
                let mut case = ScalarCase {
                    schema: OBSERVED_SCHEMA,
                    seed: 0,
                    inputs: vec![[x, y]],
                    steps: vec![ScalarStep::Narrow { op, bits, signed, immediate: rhs | upper, operand: ScalarOperand::Constant }],
                    buffers: None,
                    contract: None,
                };
                case.validate()?;
                let mut machine = Machine::new(x, y);
                machine.execute(&case.steps[0], &[], &mut []);
                let label = format!("{bits}-bit {op:?} rhs={rhs} signed={signed}");
                assert_eq!(machine.x, accumulator, "{label}");
                assert_eq!(case.expected(), [expected], "{label} checksum");
                let mut add_probe = |case: &ScalarCase, expected, label: String| {
                    let entry = format!("cell_{}", checks.len());
                    source.push_str(&case.to_rust_probe(&entry));
                    writeln!(driver, "    println!(\"{{}}\", {entry}(std::hint::black_box({x}u64), std::hint::black_box({y}u64)));").unwrap();
                    checks.push((expected, label));
                };
                add_probe(&case, expected, label.clone());
                if op == ScalarOp::Add {
                    // This control uses the native zero extension for both modes.
                    let ScalarStep::Narrow { signed: sign, .. } = &mut case.steps[0] else { unreachable!() };
                    *sign = false;
                    let wrong = boundary[0] ^ result_mask;
                    assert_eq!(wrong != expected, signed, "{label} control polarity");
                    add_probe(&case, wrong, format!("{label} wrong-extension control"));
                }
            }
        }
    }
    driver.push_str("}\n");
    source.push_str(&driver);
    let stdout = native::Tool::resolve("rustc")?.run(&source)?;
    for (actual, (expected, label)) in parse_values(&stdout, checks.len())?.into_iter().zip(checks) {
        assert_eq!(actual, expected, "{label}");
    }
    Ok(())
}

const fn word(hi: u64, lo: u64) -> Word {
    Word { hi, lo }
}

const INPUT: Operand = Operand::Input;
const SAVED: Operand = Operand::Saved { slot: 0 };
const ZERO: Word = word(0, 0);
const ONE: Word = word(0, 1);
const MAX: u64 = u64::MAX;

fn wide_answers(tool: &native::Tool, inputs: Vec<[Word; 2]>, steps: Vec<Step>, answers: &[Word]) -> Result<()> {
    let case = wide::Case { schema: wide::SCHEMA, seed: 0, inputs, steps };
    case.validate()?;
    assert_eq!(case.inputs.iter().map(|&input| case.interpret(input)).collect::<Vec<_>>(), answers);
    let bytes = serde_json::to_vec(&case)?;
    let Case::Wide(decoded) = Case::decode(&bytes, Backend::NativeRust, Control::None)? else { unreachable!() };
    assert_eq!(case, decoded);
    let stdout = tool.run(&case.rust_source(false))?;
    assert_eq!(wide::decode_output(&stdout, case.inputs.len())?, answers);
    Ok(())
}

#[test]
fn native_limb_shift_carry_borrow_and_save() -> Result<()> {
    let tool = native::Tool::resolve("rustc")?;
    wide_answers(
        &tool,
        vec![[word(2, MAX), ONE], [word(2, MAX), word(9, 1)], [word(MAX, MAX), ONE]],
        vec![
            Step::Apply { op: Op::Add, rhs: INPUT },
            Step::Save { slot: 0 },
            Step::Apply { op: Op::Xor, rhs: SAVED },
            Step::Apply { op: Op::Add, rhs: SAVED },
        ],
        &[word(3, 0), word(12, 0), ZERO],
    )?;
    wide_answers(
        &tool,
        vec![[ZERO, ONE], [word(7, 0), word(2, 1)], [word(7, 3), word(2, 1)]],
        vec![Step::Apply { op: Op::Sub, rhs: INPUT }],
        &[word(MAX, MAX), word(4, MAX), word(5, 2)],
    )?;
    wide_answers(
        &tool,
        [0, 1, 63, 64, 127, 128, 129].into_iter().map(|count| [word(1, 3), word(MAX, count)]).collect(),
        vec![Step::Apply { op: Op::Shl, rhs: INPUT }],
        &[word(1, 3), word(2, 6), word(0x8000_0000_0000_0001, 1 << 63), word(3, 0), word(1 << 63, 0), word(1, 3), word(2, 6)],
    )
}

#[test]
fn native_high_input_and_output_loss() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let low = 0x0123_4567_89ab_cdef;
    let correct = [word(1, low), word(2, low)];
    for (name, control) in [("correct", Control::None), ("input", Control::DropHighInput), ("output", Control::DropHighOutput)] {
        let bundle = dir.path().join(name);
        let report = check(HIGH_LIMB, &bundle, Backend::NativeRust, "rustc", control)?;
        let Observation::Wide { expected, observed, differences, stdout } = report.observation else { unreachable!() };
        assert_eq!(expected, correct);
        assert_eq!(wide::decode_output(&stdout, 2)?, if control == Control::DropHighInput { [word(0, low); 2] } else { correct });
        if control == Control::None {
            assert!(differences.is_empty());
            assert_eq!(observed, correct);
        } else {
            assert_eq!(observed, [word(0, low); 2]);
            assert_eq!(differences, [
                Difference { row: 0, input: [correct[0], ZERO], limb: Limb::Hi, expected: correct[0], observed: word(0, low) },
                Difference { row: 1, input: [correct[1], ZERO], limb: Limb::Hi, expected: correct[1], observed: word(0, low) },
            ]);
        }
    }
    Ok(())
}

#[test]
fn native_saved_reduction_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let original = dir.path().join("original");
    let reduced = dir.path().join("reduced");
    let start = check(ORIGINAL, &original, Backend::NativeRust, "rustc", Control::DropHighOutput)?;
    let expected_diff = Difference { row: 1, input: [word(2, MAX), ZERO], limb: Limb::Hi, expected: word(4, 0), observed: ZERO };
    assert_eq!(start.observation.differences(), [expected_diff]);
    // Reduction replays the original and compiles every trial.
    let end = reduce(&original, &reduced)?;
    assert_eq!(fs::read(reduced.join("case.json"))?, REDUCED);
    assert_eq!(fs::read(reduced.join("parent-case.json"))?, ORIGINAL);
    assert_eq!(end.word_bits, 128);
    assert_eq!(end.case_schema, wide::SCHEMA);
    assert_eq!(end.control, start.control);
    assert_eq!(end.lane, start.lane);
    assert_eq!(end.runner_blake3, start.runner_blake3);
    assert_ne!(end.case_blake3, start.case_blake3);
    assert_ne!(end.source_blake3, start.source_blake3);
    assert_eq!(end.reduction, Some(Reduction {
        parent_case_blake3: start.case_blake3,
        parent_source_blake3: start.source_blake3,
        kept_steps: vec![1],
        witness: expected_diff,
    }));
    assert_eq!(replay(&reduced)?.1, end);
    let manifest_path = reduced.join("manifest.json");
    let manifest_bytes = fs::read(&manifest_path)?;
    let mut changed: serde_json::Value = serde_json::from_slice(&manifest_bytes)?;
    changed["reduction"]["witness"]["limb"] = serde_json::json!("lo");
    fs::write(&manifest_path, serde_json::to_vec(&changed)?)?;
    assert!(replay(&reduced).unwrap_err().to_string().contains("reduction witness differs"));
    fs::write(&manifest_path, manifest_bytes)?;
    // Even a byte change that leaves case interpretation intact must fail replay.
    fs::write(reduced.join("case.json"), [REDUCED, b"\n"].concat())?;
    assert!(replay(&reduced).unwrap_err().to_string().contains("case bytes differ"));
    Ok(())
}

#[derive(Deserialize)]
struct Seed {
    schema: u32,
    seed: u64,
    size: usize,
    rows: usize,
    case_sha256: String,
    expected_sha256: String,
}

#[test]
fn native_old_seed_map_and_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let sha256 = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let seeds: Vec<Seed> = serde_json::from_slice(SCALAR_SEEDS)?;
    for seed in seeds {
        let profile = match seed.schema {
            SCALAR_SCHEMA => GenerationProfile::Scalar,
            OBSERVED_SCHEMA => GenerationProfile::ScalarV2,
            _ => unreachable!(),
        };
        let case = generate_with_profile(seed.seed, seed.size, profile);
        let bytes = serde_json::to_vec(&case)?;
        assert_eq!(sha256(bytes.as_slice()), seed.case_sha256);
        assert_eq!(sha256(serde_json::to_vec(&case.expected())?.as_slice()), seed.expected_sha256);
        assert_eq!(case.output_stride(), 1);
        assert_eq!(case.inputs.len(), seed.rows);
        let bundle = dir.path().join(profile.id());
        let manifest = check(&bytes, &bundle, Backend::NativeRust, "rustc", Control::None)?;
        assert_eq!(manifest.case_schema, seed.schema);
        assert_eq!(manifest.word_bits, 64);
        assert!(!manifest.observation.differs());
        assert_eq!(replay(&bundle)?.1, manifest);
    }
    Ok(())
}

#[test]
fn strict_limb_codec_and_width_gate() -> Result<()> {
    let value = word(MAX, 0x0123_4567_89ab_cdef);
    let json = r#"{"hi":"ffffffffffffffff","lo":"0123456789abcdef"}"#;
    assert_eq!(serde_json::to_string(&value)?, json);
    assert_eq!(serde_json::from_str::<Word>(json)?, value);
    assert_eq!(serde_json::from_str::<Word>(r#"{"lo":"0123456789abcdef","hi":"ffffffffffffffff"}"#)?, value);
    for malformed in [
        r#"["ffffffffffffffff","0123456789abcdef"]"#,
        r#"{"hi":0,"lo":"0123456789abcdef"}"#,
        r#"{"hi":"0123456789abcdef"}"#,
        r#"{"hi":"FFFFFFFFFFFFFFFF","lo":"0123456789abcdef"}"#,
        r#"{"hi":"ffffffffffffffff","lo":"123456789abcdef"}"#,
        r#"{"hi":"ffffffffffffffff","hi":"ffffffffffffffff","lo":"0123456789abcdef"}"#,
    ] {
        assert!(serde_json::from_str::<Word>(malformed).is_err(), "{malformed}");
    }
    let exact = "ffffffffffffffff 0123456789abcdef\n";
    assert_eq!(wide::decode_output(exact, 1)?, [value]);
    for malformed in [
        "",
        "0123456789abcdef\n",
        "ffffffffffffffff 0123456789abcdef",
        "ffffffffffffffff  0123456789abcdef\n",
        "ffffffffffffffff 0123456789abcdef\n\n",
        "ffffffffffffffff 0123456789abcdef ffffffffffffffff\n",
    ] {
        assert!(wide::decode_output(malformed, 1).is_err(), "{malformed:?}");
    }
    assert!(Case::decode(HIGH_LIMB, Backend::ScalarModel, Control::None).unwrap_err().to_string().contains("unsupported"));
    // The capability gate runs before the lane-specific case decoder.
    assert!(Case::decode(br#"{"schema":3}"#, Backend::ScalarModel, Control::None).unwrap_err().to_string().contains("unsupported"));
    assert!(Case::decode(br#"{"schema":3}"#, Backend::NativeRust, Control::None).is_err());
    let Case::Wide(mut case) = Case::decode(HIGH_LIMB, Backend::NativeRust, Control::None)? else { unreachable!() };
    case.steps.push(Step::Apply { op: Op::Add, rhs: Operand::Saved { slot: 4 } });
    assert!(case.validate().is_err());
    Ok(())
}
