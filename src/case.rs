use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

pub const SCHEMA: u32 = 1;
pub const MAX_STEPS: usize = 256;
pub const MAX_INPUTS: usize = 128;
pub const MAX_LOOP_LIMIT: u32 = 32;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Add,
    Sub,
    Mul,
    Xor,
    And,
    Or,
    Shl,
    Shr,
    SignedShr,
    RotateLeft,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    Equal,
    UnsignedLess,
    SignedLess,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Scalar {
        op: Op,
        immediate: u64,
    },
    Branch {
        condition: Condition,
        pivot: u64,
        then_op: Op,
        else_op: Op,
        immediate: u64,
    },
    Loop {
        limit: u32,
        op: Op,
        immediate: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub schema: u32,
    pub seed: u64,
    pub inputs: Vec<[u64; 2]>,
    pub steps: Vec<Step>,
}

impl Case {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == SCHEMA,
            "unsupported case schema {}",
            self.schema
        );
        ensure!(
            !self.inputs.is_empty() && self.inputs.len() <= MAX_INPUTS,
            "case input count must be 1..={MAX_INPUTS}"
        );
        ensure!(
            self.steps.len() <= MAX_STEPS,
            "case exceeds {MAX_STEPS} steps"
        );
        for (index, step) in self.steps.iter().enumerate() {
            if let Step::Loop { limit, .. } = step {
                ensure!(
                    *limit <= MAX_LOOP_LIMIT,
                    "loop {index} exceeds {MAX_LOOP_LIMIT} iterations"
                );
            }
        }
        Ok(())
    }

    /// The caller must supply a valid case.
    pub fn expected(&self) -> Vec<u64> {
        self.validate().expect("model needs a valid case");
        self.inputs
            .iter()
            .map(|&[a, b]| self.evaluate(a, b))
            .collect()
    }

    fn evaluate(&self, mut x: u64, y: u64) -> u64 {
        for step in &self.steps {
            match *step {
                Step::Scalar { op, immediate } => {
                    x = model_op(op, x, y ^ immediate);
                }
                Step::Branch {
                    condition,
                    pivot,
                    then_op,
                    else_op,
                    immediate,
                } => {
                    let rhs = y ^ pivot;
                    let take_then = match condition {
                        Condition::Equal => x == rhs,
                        Condition::UnsignedLess => x < rhs,
                        Condition::SignedLess => (x as i64) < (rhs as i64),
                    };
                    x = model_op(if take_then { then_op } else { else_op }, x, y ^ immediate);
                }
                Step::Loop {
                    limit,
                    op,
                    immediate,
                } => {
                    let count = y % (u64::from(limit) + 1);
                    for index in 0..count {
                        x = model_op(op, x, y ^ immediate ^ index);
                    }
                }
            }
        }
        x ^ y.rotate_left(17)
    }

    /// The caller must supply a valid case.
    pub fn to_rust(&self) -> String {
        self.validate().expect("Rust source needs a valid case");
        let mut source =
            String::from("#[inline(never)]\nfn generated(mut x: u64, y: u64) -> u64 {\n");
        self.append_rust_steps(&mut source);
        source.push_str(
            "    x ^ y.rotate_left(17)\n}\n\nfn main() {\n    let inputs: &[[u64; 2]] = &[\n",
        );
        for [a, b] in &self.inputs {
            writeln!(source, "        [{a}u64, {b}u64],").unwrap();
        }
        source.push_str("    ];\n    for &[a, b] in inputs {\n        println!(\"{}\", generated(std::hint::black_box(a), std::hint::black_box(b)));\n    }\n}\n");
        source
    }

    /// Emit one exported probe function for the external translation pipeline.
    ///
    /// The caller must supply a valid case and a Rust identifier.
    pub fn to_rust_probe(&self, entry: &str) -> String {
        self.validate().expect("Rust probe needs a valid case");
        assert!(
            !entry.is_empty()
                && entry
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '_'),
            "Rust probe entry needs an identifier"
        );
        let mut source = format!(
            "#[inline(never)]\npub extern \"C\" fn {entry}(mut x: u64, y: u64) -> u64 {{\n"
        );
        self.append_rust_steps(&mut source);
        source.push_str("    x ^ y.rotate_left(17)\n}\n");
        source
    }

    fn append_rust_steps(&self, source: &mut String) {
        for step in &self.steps {
            match *step {
                Step::Scalar { op, immediate } => {
                    writeln!(
                        source,
                        "    x = {};",
                        rust_op(op, "x", &format!("y ^ {immediate}u64"))
                    )
                    .unwrap();
                }
                Step::Branch {
                    condition,
                    pivot,
                    then_op,
                    else_op,
                    immediate,
                } => {
                    let rhs = format!("y ^ {immediate}u64");
                    let comparison = match condition {
                        Condition::Equal => format!("x == (y ^ {pivot}u64)"),
                        Condition::UnsignedLess => format!("x < (y ^ {pivot}u64)"),
                        Condition::SignedLess => format!("(x as i64) < ((y ^ {pivot}u64) as i64)"),
                    };
                    writeln!(
                        source,
                        "    x = if {comparison} {{ {} }} else {{ {} }};",
                        rust_op(then_op, "x", &rhs),
                        rust_op(else_op, "x", &rhs)
                    )
                    .unwrap();
                }
                Step::Loop {
                    limit,
                    op,
                    immediate,
                } => {
                    writeln!(
                        source,
                        "    for index in 0u64..(y % {}u64) {{",
                        u64::from(limit) + 1
                    )
                    .unwrap();
                    writeln!(
                        source,
                        "        x = {};",
                        rust_op(op, "x", &format!("y ^ {immediate}u64 ^ index"))
                    )
                    .unwrap();
                    source.push_str("    }\n");
                }
            }
        }
    }

    pub fn to_clif(&self) -> Result<String> {
        let function = crate::engine::build_function(self, crate::engine::frontend_config()?)?;
        Ok(function.display().to_string())
    }

    /// The caller must supply a valid case.
    pub fn to_c(&self) -> String {
        self.validate().expect("C source needs a valid case");
        let mut source = String::from(
            "#include <inttypes.h>\n#include <stdint.h>\n#include <stdio.h>\n\nstatic uint64_t rotl64(uint64_t value, uint32_t shift) {\n    return (value << shift) | (value >> ((64u - shift) & 63u));\n}\n\nstatic uint64_t generated(uint64_t x, uint64_t y) {\n",
        );
        for step in &self.steps {
            match *step {
                Step::Scalar { op, immediate } => {
                    writeln!(
                        source,
                        "    x = {};",
                        c_op(op, "x", &format!("y ^ {}u", immediate))
                    )
                    .unwrap();
                }
                Step::Branch {
                    condition,
                    pivot,
                    then_op,
                    else_op,
                    immediate,
                } => {
                    let rhs = format!("y ^ {}u", immediate);
                    let comparison = match condition {
                        Condition::Equal => format!("x == (y ^ {}u)", pivot),
                        Condition::UnsignedLess => format!("x < (y ^ {}u)", pivot),
                        Condition::SignedLess => {
                            format!("((int64_t)x) < ((int64_t)(y ^ {}u))", pivot)
                        }
                    };
                    writeln!(
                        source,
                        "    if ({comparison}) {{ x = {}; }} else {{ x = {}; }}",
                        c_op(then_op, "x", &rhs),
                        c_op(else_op, "x", &rhs)
                    )
                    .unwrap();
                }
                Step::Loop {
                    limit,
                    op,
                    immediate,
                } => {
                    writeln!(
                        source,
                        "    for (uint64_t index = 0; index < (y % {}u); ++index) {{",
                        u64::from(limit) + 1
                    )
                    .unwrap();
                    writeln!(
                        source,
                        "        x = {};",
                        c_op(op, "x", &format!("y ^ {}u ^ index", immediate))
                    )
                    .unwrap();
                    source.push_str("    }\n");
                }
            }
        }
        source.push_str("    return x ^ rotl64(y, 17);\n}\n\nint main(void) {\n");
        writeln!(source, "    const uint64_t inputs[][2] = {{").unwrap();
        for [a, b] in &self.inputs {
            writeln!(source, "        {{{a}u, {b}u}},").unwrap();
        }
        source.push_str("    };\n    for (size_t index = 0; index < sizeof(inputs) / sizeof(inputs[0]); ++index) {\n        printf(\"%\" PRIu64 \"\\n\", generated(inputs[index][0], inputs[index][1]));\n    }\n    return 0;\n}\n");
        source
    }
}

fn model_op(op: Op, x: u64, rhs: u64) -> u64 {
    let shift = (rhs & 63) as u32;
    match op {
        Op::Add => x.wrapping_add(rhs),
        Op::Sub => x.wrapping_sub(rhs),
        Op::Mul => x.wrapping_mul(rhs),
        Op::Xor => x ^ rhs,
        Op::And => x & rhs,
        Op::Or => x | rhs,
        Op::Shl => x.wrapping_shl(shift),
        Op::Shr => x.wrapping_shr(shift),
        Op::SignedShr => (x as i64).wrapping_shr(shift) as u64,
        Op::RotateLeft => x.rotate_left(shift),
    }
}

fn c_op(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("{x} + ({rhs})"),
        Op::Sub => format!("{x} - ({rhs})"),
        Op::Mul => format!("{x} * ({rhs})"),
        Op::Xor => format!("{x} ^ ({rhs})"),
        Op::And => format!("{x} & ({rhs})"),
        Op::Or => format!("{x} | ({rhs})"),
        Op::Shl => format!("{x} << (({rhs}) & 63u)"),
        Op::Shr => format!("{x} >> (({rhs}) & 63u)"),
        Op::SignedShr => format!("(uint64_t)((int64_t){x} >> (({rhs}) & 63u))"),
        Op::RotateLeft => format!("rotl64({x}, (uint32_t)(({rhs}) & 63u))"),
    }
}

fn rust_op(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("{x}.wrapping_add({rhs})"),
        Op::Sub => format!("{x}.wrapping_sub({rhs})"),
        Op::Mul => format!("{x}.wrapping_mul({rhs})"),
        Op::Xor => format!("{x} ^ ({rhs})"),
        Op::And => format!("{x} & ({rhs})"),
        Op::Or => format!("{x} | ({rhs})"),
        Op::Shl => format!("{x}.wrapping_shl((({rhs}) & 63) as u32)"),
        Op::Shr => format!("{x}.wrapping_shr((({rhs}) & 63) as u32)"),
        Op::SignedShr => format!("({x} as i64).wrapping_shr((({rhs}) & 63) as u32) as u64"),
        Op::RotateLeft => format!("{x}.rotate_left((({rhs}) & 63) as u32)"),
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        x ^ (x >> 31)
    }

    fn op(&mut self) -> Op {
        const OPS: [Op; 10] = [
            Op::Add,
            Op::Sub,
            Op::Mul,
            Op::Xor,
            Op::And,
            Op::Or,
            Op::Shl,
            Op::Shr,
            Op::SignedShr,
            Op::RotateLeft,
        ];
        OPS[(self.next() % OPS.len() as u64) as usize]
    }

    fn step(&mut self, kind: u64) -> Step {
        match kind {
            0 => Step::Scalar {
                op: self.op(),
                immediate: self.next(),
            },
            1 => Step::Branch {
                condition: match self.next() % 3 {
                    0 => Condition::Equal,
                    1 => Condition::UnsignedLess,
                    _ => Condition::SignedLess,
                },
                pivot: self.next(),
                then_op: self.op(),
                else_op: self.op(),
                immediate: self.next(),
            },
            _ => Step::Loop {
                limit: 1 + (self.next() % u64::from(MAX_LOOP_LIMIT)) as u32,
                op: self.op(),
                immediate: self.next(),
            },
        }
    }

    fn any_step(&mut self) -> Step {
        let kind = self.next() % 3;
        self.step(kind)
    }
}

/// Sizes below three become three. Sizes above MAX_STEPS become MAX_STEPS.
pub fn generate(seed: u64, size: usize) -> Case {
    let mut random = Random(seed);
    let count = size.clamp(3, MAX_STEPS);
    let mut steps = Vec::with_capacity(count);
    for index in 0..count {
        let kind = if index < 3 {
            index as u64
        } else {
            random.next() % 3
        };
        steps.push(random.step(kind));
    }
    let boundaries = [
        0,
        1,
        63,
        64,
        65,
        u64::MAX,
        1 << 63,
        (1 << 63) - 1,
        0xaaaa_aaaa_aaaa_aaaa,
        0x5555_5555_5555_5555,
    ];
    let mut inputs = Vec::with_capacity(boundaries.len() * boundaries.len() + 16);
    for a in boundaries {
        for b in boundaries {
            inputs.push([a, b]);
        }
    }
    for _ in 0..16 {
        inputs.push([random.next(), random.next()]);
    }
    Case {
        schema: SCHEMA,
        seed,
        inputs,
        steps,
    }
}

/// Change a valid case without exceeding its resource limits.
pub fn mutate(parent: &Case, seed: u64) -> Result<Case> {
    parent.validate()?;
    let mut random = Random(seed ^ parent.seed.rotate_left(13));
    let mut result = parent.clone();
    result.seed = seed;
    match random.next() % 6 {
        0 => {
            let step = random.any_step();
            if result.steps.is_empty() {
                result.steps.push(step);
            } else {
                let index = random.next() as usize % result.steps.len();
                result.steps[index] = step;
            }
        }
        1 => {
            let step = random.any_step();
            if result.steps.len() < MAX_STEPS {
                let index = random.next() as usize % (result.steps.len() + 1);
                result.steps.insert(index, step);
            } else {
                let index = random.next() as usize % result.steps.len();
                result.steps[index] = step;
            }
        }
        2 if !result.steps.is_empty() => {
            let index = random.next() as usize % result.steps.len();
            result.steps.remove(index);
        }
        3 if result.steps.len() > 1 => {
            let first = random.next() as usize % result.steps.len();
            let second = random.next() as usize % result.steps.len();
            result.steps.swap(first, second);
        }
        4 if !result.steps.is_empty() => {
            let index = random.next() as usize % result.steps.len();
            let bit = 1_u64 << (random.next() % 64);
            match &mut result.steps[index] {
                Step::Scalar { immediate, .. } => *immediate ^= bit,
                Step::Branch {
                    pivot, condition, ..
                } => {
                    *pivot ^= bit;
                    *condition = match random.next() % 3 {
                        0 => Condition::Equal,
                        1 => Condition::UnsignedLess,
                        _ => Condition::SignedLess,
                    };
                }
                Step::Loop { limit, .. } => {
                    *limit = (*limit + 1 + (random.next() % u64::from(MAX_LOOP_LIMIT)) as u32)
                        % (MAX_LOOP_LIMIT + 1);
                }
            }
        }
        _ => {
            let index = random.next() as usize % result.inputs.len();
            let side = random.next() as usize % 2;
            result.inputs[index][side] ^= 1_u64 << (random.next() % 64);
        }
    }
    if result.steps == parent.steps && result.inputs == parent.inputs {
        result.inputs[0][0] ^= 1;
    }
    result.validate()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar(op: Op, immediate: u64, input: u64) -> u64 {
        Case {
            schema: SCHEMA,
            seed: 0,
            inputs: vec![[input, 0]],
            steps: vec![Step::Scalar { op, immediate }],
        }
        .expected()[0]
    }

    #[test]
    fn model_wraps_and_masks_shifts() {
        assert_eq!(scalar(Op::Add, 1, u64::MAX), 0);
        assert_eq!(scalar(Op::Sub, 1, 0), u64::MAX);
        assert_eq!(scalar(Op::Mul, 2, u64::MAX), u64::MAX - 1);
        assert_eq!(scalar(Op::Shl, 64, 3), 3);
        assert_eq!(scalar(Op::Shl, 65, 3), 6);
        assert_eq!(scalar(Op::SignedShr, 63, 1 << 63), u64::MAX);
        assert_eq!(scalar(Op::Shr, 63, 1 << 63), 1);
    }

    #[test]
    fn branch_signedness_changes_the_selected_arm() {
        let mut case = Case {
            schema: SCHEMA,
            seed: 0,
            inputs: vec![[1 << 63, 0]],
            steps: vec![Step::Branch {
                condition: Condition::SignedLess,
                pivot: 0,
                then_op: Op::Add,
                else_op: Op::Sub,
                immediate: 1,
            }],
        };
        assert_eq!(case.expected(), vec![(1 << 63) + 1]);
        if let Step::Branch { condition, .. } = &mut case.steps[0] {
            *condition = Condition::UnsignedLess;
        }
        assert_eq!(case.expected(), vec![(1 << 63) - 1]);
    }

    #[test]
    fn model_loop_covers_zero_maximum_and_modulus_boundaries() {
        let case = Case {
            schema: SCHEMA,
            seed: 0,
            inputs: vec![[7, 0], [5, 32], [5, 33]],
            steps: vec![Step::Loop {
                limit: 32,
                op: Op::Add,
                immediate: 32,
            }],
        };
        assert_eq!(
            case.expected(),
            vec![7, 501 ^ (32u64 << 17), 5 ^ (33u64 << 17)]
        );
    }

    #[test]
    fn generated_sizes_are_bounded_and_seeds_replay() {
        let a = generate(u64::MAX, usize::MAX);
        let b = generate(u64::MAX, usize::MAX);
        a.validate().unwrap();
        assert_eq!(a.steps.len(), MAX_STEPS);
        assert_eq!(a.expected(), b.expected());
        assert_eq!(
            serde_json::to_vec(&a).unwrap(),
            serde_json::to_vec(&b).unwrap()
        );
        generate(0, 0).validate().unwrap();
    }

    #[test]
    fn validation_rejects_excessive_resources() {
        let mut case = generate(0, 3);
        case.steps = vec![Step::Loop {
            limit: MAX_LOOP_LIMIT + 1,
            op: Op::Add,
            immediate: 1,
        }];
        assert!(case.validate().is_err());
        case.steps.clear();
        case.inputs.resize(MAX_INPUTS + 1, [0, 0]);
        assert!(case.validate().is_err());
        case.inputs.truncate(1);
        case.schema = SCHEMA + 1;
        assert!(case.validate().is_err());
    }

    #[test]
    fn mutations_replay_and_preserve_resource_limits_at_both_boundaries() {
        let mut empty = generate(0, 3);
        empty.steps.clear();
        let mut maximum = generate(u64::MAX, MAX_STEPS);
        maximum.inputs.resize(MAX_INPUTS, [u64::MAX, u64::MAX]);
        for parent in [empty, maximum] {
            for seed in (0..64).chain([u64::MAX]) {
                let child = mutate(&parent, seed).unwrap();
                assert_eq!(child, mutate(&parent, seed).unwrap());
                assert!(child.steps != parent.steps || child.inputs != parent.inputs);
                assert!(!child.inputs.is_empty() && child.inputs.len() <= MAX_INPUTS);
                assert!(child.steps.len() <= MAX_STEPS);
                assert!(child.steps.iter().all(|step| match step {
                    Step::Loop { limit, .. } => *limit <= MAX_LOOP_LIMIT,
                    _ => true,
                }));
            }
        }
    }
}
