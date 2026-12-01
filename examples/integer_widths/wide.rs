use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::fmt::Write;

pub const SCHEMA: u32 = 3;
const SLOTS: usize = 4;
const MAX_STEPS: usize = 32;
const MAX_INPUTS: usize = 128;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Word {
    #[serde(serialize_with = "hex::serialize")]
    pub hi: u64,
    #[serde(serialize_with = "hex::serialize")]
    pub lo: u64,
}

impl<'de> Deserialize<'de> for Word {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NamedWord;

        impl<'de> de::Visitor<'de> for NamedWord {
            type Value = Word;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an object with named hi and lo limbs")
            }

            fn visit_map<M: de::MapAccess<'de>>(self, map: M) -> Result<Word, M::Error> {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Named {
                    #[serde(deserialize_with = "hex::deserialize")]
                    hi: u64,
                    #[serde(deserialize_with = "hex::deserialize")]
                    lo: u64,
                }
                let Named { hi, lo } = Named::deserialize(de::value::MapAccessDeserializer::new(map))?;
                Ok(Word { hi, lo })
            }
        }

        deserializer.deserialize_map(NamedWord)
    }
}

mod hex {
    use serde::{Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(limb: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!("{limb:016x}"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        struct Limb;

        impl de::Visitor<'_> for Limb {
            type Value = u64;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a string with 16 lowercase hexadecimal digits")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<u64, E> {
                super::parse_limb(text).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(Limb)
    }
}

fn parse_limb(text: &str) -> Result<u64> {
    ensure!(
        text.len() == 16 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "expected 16 lowercase hexadecimal digits"
    );
    Ok(u64::from_str_radix(text, 16)?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Add,
    Sub,
    Xor,
    Shl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operand {
    Constant { value: Word },
    Input,
    Saved { slot: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Apply { op: Op, rhs: Operand },
    Save { slot: usize },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub schema: u32,
    pub seed: u64,
    pub inputs: Vec<[Word; 2]>,
    pub steps: Vec<Step>,
}

impl Case {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema == SCHEMA, "expected wide case schema {SCHEMA}");
        ensure!((1..=MAX_INPUTS).contains(&self.inputs.len()), "expected 1..={MAX_INPUTS} input rows");
        ensure!(self.steps.len() <= MAX_STEPS, "expected at most {MAX_STEPS} steps");
        for (index, step) in self.steps.iter().enumerate() {
            if let Step::Save { slot } | Step::Apply { rhs: Operand::Saved { slot }, .. } = step {
                ensure!(*slot < SLOTS, "step {index} has an invalid save slot {slot}");
            }
        }
        Ok(())
    }

    pub fn interpret(&self, [mut x, y]: [Word; 2]) -> Word {
        let mut saved = [Word::default(); SLOTS];
        for &step in &self.steps {
            match step {
                Step::Apply { op, rhs } => {
                    let rhs = match rhs {
                        Operand::Constant { value } => value,
                        Operand::Input => y,
                        Operand::Saved { slot } => saved[slot],
                    };
                    x = op.apply(x, rhs);
                }
                Step::Save { slot } => saved[slot] = x,
            }
        }
        x
    }

    pub fn rust_source(&self, drop_high_input: bool) -> String {
        // The boundary uses numeric limbs in order [x.hi, x.lo, y.hi, y.lo].
        let mut source = String::from(
            "#[allow(unused)]\n#[inline(never)]\nfn kernel(input: &[u64; 4], output: &mut [u64; 2]) {\n",
        );
        if drop_high_input {
            source.push_str("    let (mut x, y) = (input[1] as u128, input[3] as u128);\n");
        } else {
            source.push_str("    let mut x = ((input[0] as u128) << 64) | input[1] as u128;\n    let y = ((input[2] as u128) << 64) | input[3] as u128;\n");
        }
        writeln!(source, "    let mut saved = [0u128; {SLOTS}];").unwrap();
        for &step in &self.steps {
            match step {
                Step::Save { slot } => writeln!(source, "    saved[{slot}] = x;").unwrap(),
                Step::Apply { op, rhs } => {
                    let rhs = match rhs {
                        Operand::Constant { value: Word { hi, lo } } => format!("0x{hi:016x}{lo:016x}u128"),
                        Operand::Input => "y".into(),
                        Operand::Saved { slot } => format!("saved[{slot}]"),
                    };
                    let expression = match op {
                        Op::Add => format!("x.wrapping_add({rhs})"),
                        Op::Sub => format!("x.wrapping_sub({rhs})"),
                        Op::Xor => format!("x ^ {rhs}"),
                        Op::Shl => format!("x.wrapping_shl(({rhs} & 127) as u32)"),
                    };
                    writeln!(source, "    x = {expression};").unwrap();
                }
            }
        }
        source.push_str("    *output = [(x >> 64) as u64, x as u64];\n}\n\nfn main() {\n    let inputs: &[[u64; 4]] = &[\n");
        for [x, y] in &self.inputs {
            writeln!(source, "        [0x{:016x}, 0x{:016x}, 0x{:016x}, 0x{:016x}],", x.hi, x.lo, y.hi, y.lo).unwrap();
        }
        source.push_str("    ];\n    for input in inputs {\n        let mut output = [0u64; 2];\n        kernel(std::hint::black_box(input), &mut output);\n        println!(\"{:016x} {:016x}\", output[0], output[1]);\n    }\n}\n");
        source
    }
}

impl Op {
    fn apply(self, x: Word, rhs: Word) -> Word {
        match self {
            Self::Add => {
                let (lo, carry) = x.lo.overflowing_add(rhs.lo);
                Word { hi: x.hi.wrapping_add(rhs.hi).wrapping_add(u64::from(carry)), lo }
            }
            Self::Sub => {
                let (lo, borrow) = x.lo.overflowing_sub(rhs.lo);
                Word { hi: x.hi.wrapping_sub(rhs.hi).wrapping_sub(u64::from(borrow)), lo }
            }
            Self::Xor => Word { hi: x.hi ^ rhs.hi, lo: x.lo ^ rhs.lo },
            Self::Shl => match rhs.lo & 127 {
                0 => x,
                count @ 1..=63 => Word { hi: (x.hi << count) | (x.lo >> (64 - count)), lo: x.lo << count },
                count => Word { hi: x.lo << (count - 64), lo: 0 },
            },
        }
    }
}

pub fn decode_output(mut text: &str, rows: usize) -> Result<Vec<Word>> {
    let mut words = Vec::with_capacity(rows);
    for index in 0..rows {
        let (line, tail) = text.split_once('\n').with_context(|| format!("missing result row {index}"))?;
        let (hi, lo) = line.split_once(' ').with_context(|| format!("missing limb in result row {index}"))?;
        words.push(Word {
            hi: parse_limb(hi).with_context(|| format!("result row {index} high limb"))?,
            lo: parse_limb(lo).with_context(|| format!("result row {index} low limb"))?,
        });
        text = tail;
    }
    ensure!(text.is_empty(), "extra data after {rows} result rows");
    Ok(words)
}
