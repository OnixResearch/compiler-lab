use crate::evaluator::{Condition, Step, evaluate};
use clap::ValueEnum;
use crate::integer::Op;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

pub const SCHEMA: u32 = 1;
pub const MAX_STEPS: usize = 256;
pub const MAX_INPUTS: usize = 128;
pub const MAX_LOOP_LIMIT: u32 = 32;
pub const MAX_SWITCH_ARMS: usize = 32;
pub const MAX_BUFFER_WORDS: usize = 16;

/// A versioned case-generation profile.
///
/// The scalar profile keeps the existing seed mapping.
/// The bounded-buffer profile adds valid memory operations to the same scalar program.
/// The switch profile holds one fixed switch shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum GenerationProfile {
    #[default]
    Scalar,
    BoundedBuffers,
    Switch,
}

impl GenerationProfile {
    pub fn id(self) -> &'static str {
        match self {
            Self::Scalar => "scalar-v1",
            Self::BoundedBuffers => "bounded-buffers-v1",
            Self::Switch => "switch-v1",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Buffers {
    pub input: Vec<u64>,
    pub output_len: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub schema: u32,
    pub seed: u64,
    pub inputs: Vec<[u64; 2]>,
    pub steps: Vec<Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffers: Option<Buffers>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<crate::case_contract::Contract>,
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
        if let Some(buffers) = &self.buffers {
            ensure!(
                buffers.input.len() <= MAX_BUFFER_WORDS && buffers.output_len <= MAX_BUFFER_WORDS,
                "Buffer lengths exceed {MAX_BUFFER_WORDS} words"
            );
        }
        for (index, step) in self.steps.iter().enumerate() {
            if let Step::Loop { limit, .. } = step {
                ensure!(
                    *limit <= MAX_LOOP_LIMIT,
                    "loop {index} exceeds {MAX_LOOP_LIMIT} iterations"
                );
            }
            match *step {
                Step::Switch { ref cases, .. } => {
                    ensure!(
                        cases.len() <= MAX_SWITCH_ARMS,
                        "Switch {index} exceeds {MAX_SWITCH_ARMS} arms"
                    );
                    for (arm, (value, ..)) in cases.iter().enumerate() {
                        ensure!(
                            cases[..arm].iter().all(|(earlier, ..)| earlier != value),
                            "Switch {index} repeats label {value}"
                        );
                    }
                }
                Step::Load { index } => ensure!(
                    self.buffers
                        .as_ref()
                        .is_some_and(|buffers| index < buffers.input.len()),
                    "Load {index} exceeds the input buffer"
                ),
                Step::Store { index } => ensure!(
                    self.buffers
                        .as_ref()
                        .is_some_and(|buffers| index < buffers.output_len),
                    "Store {index} exceeds the output buffer"
                ),
                _ => {}
            }
        }
        Ok(())
    }

    /// The caller must supply a valid case.
    pub fn expected(&self) -> Vec<u64> {
        self.validate().expect("model needs a valid case");
        let mut values = Vec::with_capacity(self.output_word_count());
        let mut output = [0u64; MAX_BUFFER_WORDS];
        for &[a, b] in &self.inputs {
            if let Some(buffers) = &self.buffers {
                let output = &mut output[..buffers.output_len];
                values.push(crate::evaluator::evaluate_with_buffers(
                    &self.steps,
                    a,
                    b,
                    &buffers.input,
                    output,
                ));
                values.extend_from_slice(output);
            } else {
                values.push(evaluate(&self.steps, a, b));
            }
        }
        values
    }

    pub fn output_stride(&self) -> usize {
        1 + self
            .buffers
            .as_ref()
            .map_or(0, |buffers| buffers.output_len)
    }

    pub fn output_word_count(&self) -> usize {
        self.inputs.len() * self.output_stride()
    }
    /// The caller must supply a valid case.
    pub fn to_rust(&self) -> String {
        let mut source = self.to_rust_probe("generated");
        source.push_str("\nfn main() {\n    let inputs: &[[u64; 2]] = &[\n");
        for [a, b] in &self.inputs {
            writeln!(source, "        [{a}u64, {b}u64],").unwrap();
        }
        source.push_str("    ];\n");
        if let Some(buffers) = &self.buffers {
            writeln!(
                source,
                "    let input: [u64; {}] = {:?};",
                buffers.input.len(),
                buffers.input
            )
            .unwrap();
            writeln!(
                source,
                "    let mut output = [0u64; {}];",
                buffers.output_len
            )
            .unwrap();
            source.push_str("    for &[a, b] in inputs {\n        let value = unsafe { generated(std::hint::black_box(a), std::hint::black_box(b), input.as_ptr(), output.as_mut_ptr()) };\n        println!(\"{value}\");\n        for word in output { println!(\"{word}\"); }\n    }\n}\n");
        } else {
            source.push_str("    for &[a, b] in inputs {\n        println!(\"{}\", generated(std::hint::black_box(a), std::hint::black_box(b)));\n    }\n}\n");
        }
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
        let (safety, parameters) = if self.buffers.is_some() {
            ("unsafe ", ", input: *const u64, output: *mut u64")
        } else {
            ("", "")
        };
        let mut source = format!(
            "#[inline(never)]\npub {safety}extern \"C\" fn {entry}(mut x: u64, y: u64{parameters}) -> u64 {{\n"
        );
        self.append_rust_steps(&mut source);
        source.push_str("    x ^ y.rotate_left(17)\n}\n");
        source
    }

    fn append_rust_steps(&self, source: &mut String) {
        if let Some(buffers) = &self.buffers {
            for index in 0..buffers.output_len {
                writeln!(source, "    unsafe {{ *output.add({index}) = 0; }}").unwrap();
            }
        }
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
                Step::Switch { ref cases, default } => {
                    source.push_str("    x = match x {\n");
                    for &(label, op, immediate) in cases {
                        writeln!(
                            source,
                            "        {label}u64 => {},",
                            rust_op(op, "x", &format!("y ^ {immediate}u64"))
                        )
                        .unwrap();
                    }
                    writeln!(
                        source,
                        "        _ => {},\n    }};",
                        rust_op(default.0, "x", &format!("y ^ {}u64", default.1))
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
                Step::Load { index } => {
                    writeln!(source, "    x = unsafe {{ *input.add({index}) }};").unwrap();
                }
                Step::Store { index } => {
                    writeln!(source, "    unsafe {{ *output.add({index}) = x; }}").unwrap();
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
        self.to_c_family()
    }

    /// The C emitter is also valid C++ source.
    ///
    /// The caller must supply a valid case.
    pub fn to_cpp(&self) -> String {
        self.to_c_family()
    }

    fn to_c_family(&self) -> String {
        self.validate().expect("C-family source needs a valid case");
        let mut source = String::from(
            "#include <inttypes.h>\n#include <stdint.h>\n#include <stdio.h>\n\n\
static uint64_t rotl64(uint64_t value, uint32_t shift) {\n\
    uint32_t amount = shift & 63u;\n\
    if (amount == 0u) return value;\n\
    return (value << amount) | (value >> (64u - amount));\n\
}\n\n\
static uint64_t arithmetic_right_shift64(uint64_t value, uint32_t shift) {\n\
    uint32_t amount = shift & 63u;\n\
    if (amount == 0u) return value;\n\
    uint64_t result = value >> amount;\n\
    if ((value >> 63u) != 0u) result |= UINT64_MAX << (64u - amount);\n\
    return result;\n\
}\n\n\
static int signed_less64(uint64_t left, uint64_t right) {\n\
    const uint64_t sign_bit = UINT64_C(1) << 63;\n\
    return (left ^ sign_bit) < (right ^ sign_bit);\n\
}\n\n",
        );
        source.push_str("static uint64_t generated(uint64_t x, uint64_t y");
        if let Some(buffers) = &self.buffers {
            source.push_str(", const uint64_t *input, uint64_t *output");
            source.push_str(") {\n");
            for index in 0..buffers.output_len {
                writeln!(source, "    output[{index}] = UINT64_C(0);").unwrap();
            }
        } else {
            source.push_str(") {\n");
        }
        for step in &self.steps {
            match *step {
                Step::Scalar { op, immediate } => {
                    writeln!(
                        source,
                        "    x = {};",
                        c_op(op, "x", &format!("y ^ UINT64_C({immediate})"))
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
                    let rhs = format!("y ^ UINT64_C({immediate})");
                    let comparison = match condition {
                        Condition::Equal => format!("x == (y ^ UINT64_C({pivot}))"),
                        Condition::UnsignedLess => format!("x < (y ^ UINT64_C({pivot}))"),
                        Condition::SignedLess => {
                            format!("signed_less64(x, y ^ UINT64_C({pivot}))")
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
                Step::Switch { ref cases, default } => {
                    source.push_str("    switch (x) {\n");
                    for &(label, op, immediate) in cases {
                        writeln!(
                            source,
                            "    case UINT64_C({label}): x = {}; break;",
                            c_op(op, "x", &format!("y ^ UINT64_C({immediate})"))
                        )
                        .unwrap();
                    }
                    writeln!(
                        source,
                        "    default: x = {}; break;\n    }}",
                        c_op(default.0, "x", &format!("y ^ UINT64_C({})", default.1))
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
                        "    for (uint64_t index = 0; index < (y % UINT64_C({})); ++index) {{",
                        u64::from(limit) + 1
                    )
                    .unwrap();
                    writeln!(
                        source,
                        "        x = {};",
                        c_op(op, "x", &format!("y ^ UINT64_C({immediate}) ^ index"))
                    )
                    .unwrap();
                    source.push_str("    }\n");
                }
                Step::Load { index } => {
                    writeln!(source, "    x = input[{index}];").unwrap();
                }
                Step::Store { index } => {
                    writeln!(source, "    output[{index}] = x;").unwrap();
                }
            }
        }
        source.push_str("    return x ^ rotl64(y, 17);\n}\n\nint main(void) {\n");
        source.push_str("    const uint64_t inputs[][2] = {\n");
        for [a, b] in &self.inputs {
            writeln!(source, "        {{UINT64_C({a}), UINT64_C({b})}},").unwrap();
        }
        source.push_str("    };\n");
        if let Some(buffers) = &self.buffers {
            write!(
                source,
                "    const uint64_t input[{}] = {{",
                buffers.input.len().max(1)
            )
            .unwrap();
            for value in &buffers.input {
                write!(source, "UINT64_C({value}),").unwrap();
            }
            if buffers.input.is_empty() {
                source.push('0');
            }
            source.push_str("};\n");
            writeln!(
                source,
                "    uint64_t output[{}];",
                buffers.output_len.max(1)
            )
            .unwrap();
            source.push_str("    for (size_t index = 0; index < sizeof(inputs) / sizeof(inputs[0]); ++index) {\n        printf(\"%\" PRIu64 \"\\n\", generated(inputs[index][0], inputs[index][1], input, output));\n");
            for index in 0..buffers.output_len {
                writeln!(
                    source,
                    "        printf(\"%\" PRIu64 \"\\n\", output[{index}]);"
                )
                .unwrap();
            }
        } else {
            source.push_str("    for (size_t index = 0; index < sizeof(inputs) / sizeof(inputs[0]); ++index) {\n        printf(\"%\" PRIu64 \"\\n\", generated(inputs[index][0], inputs[index][1]));\n");
        }
        source.push_str("    }\n    return 0;\n}\n");
        source
    }

    /// The caller must supply a valid case.
    pub fn to_swift(&self) -> String {
        crate::swift::source(self)
    }

    /// The caller must supply a valid case.
    pub fn to_go(&self) -> String {
        crate::go::source(self)
    }

    /// The caller must supply a valid case.
    pub fn to_java(&self) -> String {
        crate::java::source(self)
    }

    /// The caller must supply a valid case.
    pub fn to_zig(&self) -> String {
        crate::zig::source(self)
    }

    /// The caller must supply a valid case.
    pub fn to_ocaml(&self) -> String {
        crate::ocaml::source(self)
    }

    /// The caller must supply a valid case.
    pub fn to_haskell(&self) -> String {
        crate::haskell::source(self)
    }

    /// The caller must supply a valid case.
    pub fn to_javascript(&self) -> String {
        crate::javascript::source(self)
    }

    /// The caller must supply a valid case.
    pub fn to_bend(&self) -> String {
        crate::bend::source(self)
    }

    /// The caller must supply a valid case.
    pub fn to_rocq(&self) -> String {
        crate::rocq::source(self)
    }

    /// The caller must supply a valid case.
    pub fn to_fstar(&self) -> String {
        crate::fstar::source(self)
    }

    /// The caller must supply a valid case.
    pub fn to_lean(&self) -> String {
        crate::lean::source(self)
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
        Op::SignedShr => {
            format!("arithmetic_right_shift64({x}, (uint32_t)(({rhs}) & 63u))")
        }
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
            2 => Step::Loop {
                limit: 1 + (self.next() % u64::from(MAX_LOOP_LIMIT)) as u32,
                op: self.op(),
                immediate: self.next(),
            },
            _ => crate::switch::step(self.next()),
        }
    }

    fn any_step(&mut self) -> Step {
        let kind = self.next() % 4;
        self.step(kind)
    }
}

/// Generate one case under the selected profile.
pub fn generate_with_profile(seed: u64, size: usize, profile: GenerationProfile) -> Case {
    match profile {
        GenerationProfile::Scalar => generate(seed, size),
        GenerationProfile::BoundedBuffers => generate_bounded_buffers(seed, size),
        GenerationProfile::Switch => generate_switch(seed),
    }
}

/// Generate one case that holds a single fixed switch shape.
///
/// The switch profile keeps one symbolic split, so a proof lane that admits
/// one split can prove a generated case.
pub fn generate_switch(seed: u64) -> Case {
    let step = crate::switch::step(seed);
    let mut inputs = Vec::with_capacity(MAX_INPUTS);
    for input in [[0, 0], [u64::MAX, u64::MAX], [1 << 63, 63]] {
        inputs.push(input);
    }
    inputs = crate::switch::inputs(&step, &inputs);
    Case {
        buffers: None,
        contract: None,
        schema: SCHEMA,
        seed,
        inputs,
        steps: vec![step],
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
    if seed.is_multiple_of(4) {
        steps[0] = crate::switch::step(seed.wrapping_sub(48) / 4);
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
    if let Some(step @ Step::Switch { .. }) = steps.first() {
        inputs = crate::switch::inputs(step, &inputs);
    }
    Case {
        buffers: None,
        contract: None,
        schema: SCHEMA,
        seed,
        inputs,
        steps,
    }
}

/// Generate a scalar program plus explicit bounded input and output buffers.
pub fn generate_bounded_buffers(seed: u64, size: usize) -> Case {
    let mut case = generate(seed, size);
    let mut random = Random(seed ^ 0x5ca1_ab1e_d00d_f00d);
    let input_len = match seed % 7 {
        0 => 0,
        1 => MAX_BUFFER_WORDS,
        2 => 1,
        _ => 1 + (random.next() % MAX_BUFFER_WORDS as u64) as usize,
    };
    let output_len = match seed % 5 {
        0 => 0,
        1 => MAX_BUFFER_WORDS,
        2 => 1,
        3 => 3,
        _ => 1 + (random.next() % MAX_BUFFER_WORDS as u64) as usize,
    };
    let input = (0..input_len).map(|_| random.next()).collect();
    let mut memory = Vec::new();
    if input_len > 0 {
        memory.push(Step::Load { index: 0 });
        memory.push(Step::Load {
            index: input_len - 1,
        });
    }
    if output_len > 0 {
        memory.push(Step::Store { index: 0 });
        let last = Step::Store {
            index: output_len - 1,
        };
        if seed.is_multiple_of(2) {
            memory.push(last.clone());
        }
        memory.push(last);
    }
    for step in memory {
        if case.steps.len() < MAX_STEPS {
            let index = random.next() as usize % (case.steps.len() + 1);
            case.steps.insert(index, step);
        } else if !case.steps.is_empty() {
            let index = random.next() as usize % case.steps.len();
            case.steps[index] = step;
        }
    }
    case.buffers = Some(Buffers { input, output_len });
    case.validate().expect("The bounded-buffer profile is valid");
    case
}

/// Remove memory operations that refer to absent or resized buffers.
fn sanitize_buffers(case: &mut Case) {
    let Some(buffers) = &mut case.buffers else {
        case.steps
            .retain(|step| !matches!(step, Step::Load { .. } | Step::Store { .. }));
        return;
    };
    if buffers.input.len() > MAX_BUFFER_WORDS {
        buffers.input.truncate(MAX_BUFFER_WORDS);
    }
    if buffers.output_len > MAX_BUFFER_WORDS {
        buffers.output_len = MAX_BUFFER_WORDS;
    }
    let input_len = buffers.input.len();
    let output_len = buffers.output_len;
    case.steps.retain(|step| match step {
        Step::Load { index } => *index < input_len,
        Step::Store { index } => *index < output_len,
        _ => true,
    });
}

/// Change a valid case without exceeding its resource limits.
pub fn mutate(parent: &Case, seed: u64) -> Result<Case> {
    parent.validate()?;
    let mut random = Random(seed ^ parent.seed.rotate_left(13));
    let mut result = parent.clone();
    result.seed = seed;
    match random.next() % 9 {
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
                instruction @ Step::Switch { .. } => {
                    *instruction = crate::switch::step(random.next());
                }
                Step::Load { index } => {
                    let count = result
                        .buffers
                        .as_ref()
                        .expect("A load needs input memory")
                        .input
                        .len();
                    *index = random.next() as usize % count;
                }
                Step::Store { index } => {
                    let count = result
                        .buffers
                        .as_ref()
                        .expect("A store needs output memory")
                        .output_len;
                    *index = random.next() as usize % count;
                }
            }
        }
        7 if result.buffers.is_some() => {
            let buffers = result.buffers.as_mut().expect("The guard checks buffers");
            match random.next() % 3 {
                0 => {
                    let len = (random.next() % (MAX_BUFFER_WORDS as u64 + 1)) as usize;
                    buffers.input.truncate(len);
                    buffers.input.resize(len, 0);
                }
                1 => {
                    buffers.output_len =
                        (random.next() % (MAX_BUFFER_WORDS as u64 + 1)) as usize;
                }
                _ if !buffers.input.is_empty() => {
                    let index = random.next() as usize % buffers.input.len();
                    buffers.input[index] ^= 1_u64 << (random.next() % 64);
                }
                _ => {
                    buffers.output_len =
                        (random.next() % (MAX_BUFFER_WORDS as u64 + 1)) as usize;
                }
            }
        }
        8 if result.buffers.is_some() => {
            match random.next() % 3 {
                0 if !result.steps.is_empty() => {
                    let index = random.next() as usize % result.steps.len();
                    result.steps.remove(index);
                }
                1 => {
                    let buffers = result.buffers.as_ref().expect("The guard checks buffers");
                    let step = if !buffers.input.is_empty() && random.next() % 2 == 0 {
                        Step::Load {
                            index: random.next() as usize % buffers.input.len(),
                        }
                    } else if buffers.output_len > 0 {
                        Step::Store {
                            index: random.next() as usize % buffers.output_len,
                        }
                    } else {
                        Step::Load { index: 0 }
                    };
                    if result.steps.len() < MAX_STEPS {
                        let index = random.next() as usize % (result.steps.len() + 1);
                        result.steps.insert(index, step);
                    }
                }
                _ => result.buffers = None,
            }
        }
        6 => {
            let step = crate::switch::step(random.next());
            if result.steps.is_empty() {
                result.steps.push(step);
            } else {
                result.steps[0] = step;
            }
        }
        _ => {
            let index = random.next() as usize % result.inputs.len();
            let side = random.next() as usize % 2;
            result.inputs[index][side] ^= 1_u64 << (random.next() % 64);
        }
    }
    sanitize_buffers(&mut result);
    if result.buffers.is_some() && result.steps.is_empty() {
        result.steps.push(Step::Scalar {
            op: random.op(),
            immediate: random.next(),
        });
    }
    if let Some(step @ Step::Switch { .. }) = result.steps.first() {
        result.inputs = crate::switch::inputs(step, &result.inputs);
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
            buffers: None,
            contract: None,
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
            buffers: None,
            contract: None,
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
            buffers: None,
            contract: None,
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
    fn mixed_steps_preserve_signed_order_loop_indices_and_final_result() {
        let case = Case {
            buffers: None,
            contract: None,
            schema: SCHEMA,
            seed: 0,
            inputs: vec![[1 << 63, 3]],
            steps: vec![
                Step::Scalar {
                    op: Op::Xor,
                    immediate: 8,
                },
                Step::Branch {
                    condition: Condition::SignedLess,
                    pivot: 8,
                    then_op: Op::Sub,
                    else_op: Op::Add,
                    immediate: 1,
                },
                Step::Loop {
                    limit: 0,
                    op: Op::Mul,
                    immediate: u64::MAX,
                },
                Step::Loop {
                    limit: 4,
                    op: Op::Add,
                    immediate: 2,
                },
            ],
        };
        assert_eq!(case.expected(), vec![0x8000_0000_0006_000d]);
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
    fn the_switch_profile_holds_one_switch_step() {
        let mut labels = std::collections::BTreeSet::new();
        for seed in 0..=32 {
            let case = generate_with_profile(seed, 8, GenerationProfile::Switch);
            case.validate().unwrap();
            assert_eq!(case.steps.len(), 1);
            assert_eq!(case.steps[0], crate::switch::step(seed));
            assert_eq!(case, generate_switch(seed));
            assert!(case.inputs.len() <= MAX_INPUTS);
            if let Step::Switch { cases, .. } = &case.steps[0] {
                for (label, _, _) in cases {
                    labels.insert(*label);
                }
            }
        }
        assert!(labels.contains(&0));
        assert!(labels.contains(&u64::MAX));
        assert!(labels.contains(&(1 << 63)));
    }

    #[test]
    fn a_switch_profile_retains_labelled_boundary_inputs() {
        let case = generate_switch(21);
        let Step::Switch { cases, .. } = &case.steps[0] else {
            panic!("The switch profile holds a switch step");
        };
        for (label, _, _) in cases {
            for value in [*label, label.wrapping_sub(1), label.wrapping_add(1)] {
                assert!(
                    case.inputs.contains(&[value, 0x8000_0000_0000_003f]),
                    "The case keeps the boundary input for label {label}"
                );
            }
        }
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
    fn bounded_buffers_generate_every_memory_boundary() {
        let mut input_lengths = std::collections::BTreeSet::new();
        let mut output_lengths = std::collections::BTreeSet::new();
        let mut load_zero = false;
        let mut load_last = false;
        let mut store_zero = false;
        let mut store_last = false;
        let mut repeated_store = false;
        let mut has_arithmetic = false;
        for seed in 0..128 {
            let case = generate_with_profile(seed, 16, GenerationProfile::BoundedBuffers);
            case.validate().unwrap();
            let buffers = case.buffers.as_ref().expect("The profile adds buffers");
            assert_eq!(case, generate_with_profile(seed, 16, GenerationProfile::BoundedBuffers));
            input_lengths.insert(buffers.input.len());
            output_lengths.insert(buffers.output_len);
            assert!(
                case.steps.iter().any(|step| !matches!(step, Step::Load { .. } | Step::Store { .. })),
                "The harness keeps its scalar program"
            );
            has_arithmetic |= case
                .steps
                .iter()
                .any(|step| matches!(step, Step::Scalar { .. } | Step::Loop { .. }));
            let mut stores = Vec::new();
            for step in &case.steps {
                match *step {
                    Step::Load { index } if !buffers.input.is_empty() => {
                        load_zero |= index == 0;
                        load_last |= index == buffers.input.len() - 1;
                    }
                    Step::Store { index } if buffers.output_len > 0 => {
                        store_zero |= index == 0;
                        store_last |= index == buffers.output_len - 1;
                        stores.push(index);
                    }
                    _ => {}
                }
            }
            stores.sort_unstable();
            repeated_store |= stores.windows(2).any(|pair| pair[0] == pair[1]);
        }
        assert_eq!(input_lengths.first(), Some(&0));
        assert_eq!(input_lengths.last(), Some(&MAX_BUFFER_WORDS));
        assert_eq!(output_lengths.first(), Some(&0));
        assert_eq!(output_lengths.last(), Some(&MAX_BUFFER_WORDS));
        assert!(load_zero && load_last && store_zero && store_last && repeated_store);
        assert!(has_arithmetic, "The profile keeps arithmetic or loop steps");
        for seed in 0..128 {
            let case = generate_with_profile(seed, 3, GenerationProfile::BoundedBuffers);
            let buffers = case.buffers.as_ref().unwrap();
            if buffers.input.is_empty() {
                assert!(case.steps.iter().all(|step| !matches!(step, Step::Load { .. })));
            }
            if buffers.output_len == 0 {
                assert!(case.steps.iter().all(|step| !matches!(step, Step::Store { .. })));
            }
        }
    }

    #[test]
    fn buffer_mutations_stay_valid_and_replay() {
        let parents: Vec<Case> = (0..32)
            .map(|seed| generate_with_profile(seed, 8, GenerationProfile::BoundedBuffers))
            .collect();
        for parent in &parents {
            for seed in (0..64).chain([u64::MAX]) {
                let child = mutate(parent, seed).unwrap();
                child.validate().unwrap();
                assert_eq!(child, mutate(parent, seed).unwrap());
                if let Some(buffers) = &child.buffers {
                    assert!(buffers.input.len() <= MAX_BUFFER_WORDS);
                    assert!(buffers.output_len <= MAX_BUFFER_WORDS);
                    for step in &child.steps {
                        match *step {
                            Step::Load { index } => assert!(index < buffers.input.len()),
                            Step::Store { index } => assert!(index < buffers.output_len),
                            _ => {}
                        }
                    }
                    assert!(!child.steps.is_empty());
                } else {
                    assert!(
                        child
                            .steps
                            .iter()
                            .all(|step| !matches!(step, Step::Load { .. } | Step::Store { .. })),
                        "A removed buffer leaves no memory operation"
                    );
                }
            }
        }
        let scalar = generate(3, 8);
        for seed in 0..64 {
            let child = mutate(&scalar, seed).unwrap();
            child.validate().unwrap();
            assert!(child.buffers.is_none(), "A scalar parent stays scalar");
        }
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
