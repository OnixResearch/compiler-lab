use crate::evaluator::{Condition, Machine, Observation, Operand, SLOTS, Step};
use crate::integer::{NARROW_BITS, Op};
use anyhow::{Result, ensure};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

mod operation_mask;
pub use operation_mask::OperationMask;

/// Case schema 1: the result observes the final accumulator.
pub const SCHEMA: u32 = 1;
/// Case schema 2 adds operand kinds, save slots, narrow steps, masked equality,
/// select and wide hints, and the operations after RotateLeft.
/// Its result folds the accumulator after every step into a checksum.
pub const OBSERVED_SCHEMA: u32 = 2;
pub const MAX_STEPS: usize = 256;
pub const MAX_INPUTS: usize = 128;
pub const MAX_LOOP_LIMIT: u32 = 32;
pub const MAX_SWITCH_ARMS: usize = 32;
pub const MAX_BUFFER_WORDS: usize = 16;

/// A versioned case-generation profile.
///
/// The scalar profile keeps the existing seed mapping.
/// The scalar-v2 profile emits case schema 2 programs.
/// The bounded-buffer profile adds valid memory operations to the same scalar program.
/// The switch profile holds one fixed switch shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum GenerationProfile {
    #[default]
    Scalar,
    ScalarV2,
    BoundedBuffers,
    Switch,
}

impl GenerationProfile {
    pub fn id(self) -> &'static str {
        match self {
            Self::Scalar => "scalar-v1",
            Self::ScalarV2 => "scalar-v2",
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
            self.schema == SCHEMA || self.schema == OBSERVED_SCHEMA,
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
            ensure!(
                self.schema == OBSERVED_SCHEMA || in_schema_1(step),
                "Step {index} needs case schema {OBSERVED_SCHEMA}"
            );
            if let Some(Operand::Saved(slot)) = step.operand() {
                ensure!(
                    slot < SLOTS,
                    "Step {index} reads save slot {slot} of {SLOTS}"
                );
            }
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
                Step::Save { slot } => {
                    ensure!(slot < SLOTS, "Save {index} writes slot {slot} of {SLOTS}")
                }
                Step::Narrow { bits, .. } => ensure!(
                    NARROW_BITS.contains(&bits),
                    "Narrow step {index} selects {bits} bits, not 8, 16, or 32"
                ),
                Step::Branch {
                    condition, mask, ..
                } => ensure!(
                    condition == Condition::Equal || mask == u64::MAX,
                    "Branch {index} masks a condition other than Equal"
                ),
                _ => {}
            }
        }
        Ok(())
    }

    /// How the result observes the steps under this case schema.
    pub fn observation(&self) -> Observation {
        if self.schema == OBSERVED_SCHEMA {
            Observation::EveryStep
        } else {
            Observation::Final
        }
    }

    /// The result folds the accumulator after every step.
    pub fn observes_every_step(&self) -> bool {
        self.observation() == Observation::EveryStep
    }

    /// The caller must supply a valid case.
    pub fn expected(&self) -> Vec<u64> {
        self.validate().expect("model needs a valid case");
        let observation = self.observation();
        let mut values = Vec::with_capacity(self.output_word_count());
        let mut output = [0u64; MAX_BUFFER_WORDS];
        for &[a, b] in &self.inputs {
            if let Some(buffers) = &self.buffers {
                let output = &mut output[..buffers.output_len];
                values.push(crate::evaluator::evaluate_with_buffers(
                    &self.steps,
                    observation,
                    a,
                    b,
                    &buffers.input,
                    output,
                ));
                values.extend_from_slice(output);
            } else {
                values.push(crate::evaluator::evaluate(&self.steps, observation, a, b));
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
        let allow = if self.observes_every_step() {
            "#[allow(unused)]\n"
        } else {
            ""
        };
        let mut source = format!(
            "#[inline(never)]\n{allow}pub {safety}extern \"C\" fn {entry}(mut x: u64, y: u64{parameters}) -> u64 {{\n"
        );
        self.append_rust_body(&mut source);
        source
    }

    /// Emit the loop-free kernel for one fixed switch corpus case.
    pub(crate) fn rust_const_switch(&self) -> String {
        assert!(self.buffers.is_none() && matches!(self.steps.as_slice(), [Step::Switch { .. }]));
        let mut source =
            String::from("#[inline(never)]\npub const fn kernel(mut x: u64, y: u64) -> u64 {\n");
        self.append_rust_body(&mut source);
        source
    }

    fn append_rust_body(&self, source: &mut String) {
        self.append_rust_steps(source);
        source.push_str(if self.observes_every_step() {
            "    h ^ y.rotate_left(17)\n}\n"
        } else {
            "    x ^ y.rotate_left(17)\n}\n"
        });
    }

    fn append_rust_steps(&self, source: &mut String) {
        let observed = self.observes_every_step();
        if let Some(buffers) = &self.buffers {
            for index in 0..buffers.output_len {
                writeln!(source, "    unsafe {{ *output.add({index}) = 0; }}").unwrap();
            }
        }
        if observed {
            source.push_str("    let first = x;\n    let mut h = 0u64;\n");
            for slot in 0..SLOTS {
                writeln!(source, "    let mut s{slot} = 0u64;").unwrap();
            }
        }
        for step in &self.steps {
            match *step {
                Step::Scalar {
                    op,
                    immediate,
                    operand,
                    wide,
                } => {
                    let rhs = rust_operand(operand, immediate);
                    let value = if wide {
                        rust_wide_op(op, "x", &rhs)
                    } else {
                        rust_op(op, "x", &rhs)
                    };
                    writeln!(source, "    x = {value};").unwrap();
                }
                Step::Branch {
                    condition,
                    pivot,
                    then_op,
                    else_op,
                    immediate,
                    operand,
                    mask,
                    select,
                } => {
                    let rhs = rust_operand(operand, immediate);
                    let comparison = match condition {
                        Condition::Equal if mask != u64::MAX => {
                            format!("(x & {mask}u64) == ((y ^ {pivot}u64) & {mask}u64)")
                        }
                        Condition::Equal => format!("x == (y ^ {pivot}u64)"),
                        Condition::UnsignedLess => format!("x < (y ^ {pivot}u64)"),
                        Condition::SignedLess => format!("(x as i64) < ((y ^ {pivot}u64) as i64)"),
                    };
                    let (then_value, else_value) =
                        (rust_op(then_op, "x", &rhs), rust_op(else_op, "x", &rhs));
                    if select {
                        writeln!(
                            source,
                            "    x = std::hint::select_unpredictable({comparison}, {then_value}, {else_value});"
                        )
                        .unwrap();
                    } else {
                        writeln!(
                            source,
                            "    x = if {comparison} {{ {then_value} }} else {{ {else_value} }};"
                        )
                        .unwrap();
                    }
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
                    operand,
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
                        rust_op(
                            op,
                            "x",
                            &format!("{} ^ index", rust_operand(operand, immediate))
                        )
                    )
                    .unwrap();
                    source.push_str("    }\n");
                }
                Step::Narrow {
                    bits,
                    signed,
                    op,
                    immediate,
                    operand,
                } => {
                    let rhs = rust_operand(operand, immediate);
                    writeln!(source, "    x = {};", rust_narrow(op, bits, signed, &rhs)).unwrap();
                }
                Step::Save { slot } => writeln!(source, "    s{slot} = x;").unwrap(),
                Step::Load { index } => {
                    writeln!(source, "    x = unsafe {{ *input.add({index}) }};").unwrap();
                }
                Step::Store { index } => {
                    writeln!(source, "    unsafe {{ *output.add({index}) = x; }}").unwrap();
                }
            }
            if observed {
                source.push_str("    h = h.rotate_left(7) ^ x;\n");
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
        let observed = self.observes_every_step();
        let mut source = String::from(
            "#include <inttypes.h>\n#include <stdint.h>\n#include <stdio.h>\n\n\
#if defined(__GNUC__) || defined(__TINYC__)\n\
#define LAB_NOINLINE __attribute__((noinline))\n\
#else\n\
#define LAB_NOINLINE\n\
#endif\n\n\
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
        if observed {
            source.push_str(C_OBSERVED_HELPERS);
        }
        // Schema 2 crosses one function boundary per operation.
        // Each helper keeps its call site until the optimizer inlines it.
        let mut helpers: Vec<Op> = Vec::new();
        if observed {
            for step in &self.steps {
                let mut used = Vec::new();
                match *step {
                    Step::Scalar { op, .. } | Step::Loop { op, .. } => used.push(op),
                    Step::Branch {
                        then_op, else_op, ..
                    } => used.extend([then_op, else_op]),
                    Step::Switch { ref cases, default } => {
                        used.extend(cases.iter().map(|&(_, op, _)| op));
                        used.push(default.0);
                    }
                    _ => {}
                }
                for op in used {
                    if !helpers.contains(&op) {
                        helpers.push(op);
                    }
                }
            }
            for &op in &helpers {
                writeln!(
                    source,
                    "uint64_t {}(uint64_t left, uint64_t right) {{ return {}; }}\n",
                    c_helper(op),
                    c_op(op, "left", "right")
                )
                .unwrap();
            }
        }
        let apply = |op: Op, left: &str, right: &str| {
            if observed {
                format!("{}({left}, {right})", c_helper(op))
            } else {
                c_op(op, left, right)
            }
        };
        source.push_str("static LAB_NOINLINE uint64_t generated(uint64_t x, uint64_t y");
        if let Some(buffers) = &self.buffers {
            source.push_str(", const uint64_t *input, uint64_t *output");
            source.push_str(") {\n");
            for index in 0..buffers.output_len {
                writeln!(source, "    output[{index}] = UINT64_C(0);").unwrap();
            }
        } else {
            source.push_str(") {\n");
        }
        if observed {
            source.push_str("    const uint64_t first = x;\n    uint64_t h = UINT64_C(0);\n");
            for slot in 0..SLOTS {
                writeln!(source, "    uint64_t s{slot} = UINT64_C(0);").unwrap();
            }
        }
        for step in &self.steps {
            match *step {
                Step::Scalar {
                    op,
                    immediate,
                    operand,
                    ..
                } => {
                    writeln!(
                        source,
                        "    x = {};",
                        apply(op, "x", &c_operand(operand, immediate))
                    )
                    .unwrap();
                }
                Step::Branch {
                    condition,
                    pivot,
                    then_op,
                    else_op,
                    immediate,
                    operand,
                    mask,
                    select,
                } => {
                    let rhs = c_operand(operand, immediate);
                    let comparison = match condition {
                        Condition::Equal if mask != u64::MAX => format!(
                            "(x & UINT64_C({mask})) == ((y ^ UINT64_C({pivot})) & UINT64_C({mask}))"
                        ),
                        Condition::Equal => format!("x == (y ^ UINT64_C({pivot}))"),
                        Condition::UnsignedLess => format!("x < (y ^ UINT64_C({pivot}))"),
                        Condition::SignedLess => {
                            format!("signed_less64(x, y ^ UINT64_C({pivot}))")
                        }
                    };
                    let (then_value, else_value) =
                        (apply(then_op, "x", &rhs), apply(else_op, "x", &rhs));
                    if select {
                        writeln!(
                            source,
                            "    {{ uint64_t then_value = {then_value}; uint64_t else_value = {else_value}; x = ({comparison}) ? then_value : else_value; }}"
                        )
                        .unwrap();
                    } else {
                        writeln!(
                            source,
                            "    if ({comparison}) {{ x = {then_value}; }} else {{ x = {else_value}; }}"
                        )
                        .unwrap();
                    }
                }
                Step::Switch { ref cases, default } => {
                    source.push_str("    switch (x) {\n");
                    for &(label, op, immediate) in cases {
                        writeln!(
                            source,
                            "    case UINT64_C({label}): x = {}; break;",
                            apply(op, "x", &format!("y ^ UINT64_C({immediate})"))
                        )
                        .unwrap();
                    }
                    writeln!(
                        source,
                        "    default: x = {}; break;\n    }}",
                        apply(default.0, "x", &format!("y ^ UINT64_C({})", default.1))
                    )
                    .unwrap();
                }
                Step::Loop {
                    limit,
                    op,
                    immediate,
                    operand,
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
                        apply(
                            op,
                            "x",
                            &format!("{} ^ index", c_operand(operand, immediate))
                        )
                    )
                    .unwrap();
                    source.push_str("    }\n");
                }
                Step::Narrow {
                    bits,
                    signed,
                    op,
                    immediate,
                    operand,
                } => {
                    let rhs = c_operand(operand, immediate);
                    writeln!(source, "    {}", c_narrow(op, bits, signed, &rhs)).unwrap();
                }
                Step::Save { slot } => writeln!(source, "    s{slot} = x;").unwrap(),
                Step::Load { index } => {
                    writeln!(source, "    x = input[{index}];").unwrap();
                }
                Step::Store { index } => {
                    writeln!(source, "    output[{index}] = x;").unwrap();
                }
            }
            if observed {
                source.push_str("    h = rotl64(h, 7u) ^ x;\n");
            }
        }
        source.push_str(if observed {
            "    return h ^ rotl64(y, 17);\n}\n\nint main(void) {\n"
        } else {
            "    return x ^ rotl64(y, 17);\n}\n\nint main(void) {\n"
        });
        // Volatile reads keep each input opaque to constant propagation.
        source.push_str("    const volatile uint64_t inputs[][2] = {\n");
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

/// `x op constant` equals x for every x at this width.
fn identity(op: Op, bits: u32, constant: u64) -> bool {
    let all = if bits == 64 {
        u64::MAX
    } else {
        (1 << bits) - 1
    };
    let constant = constant & all;
    let sign = 1_u64 << (bits - 1);
    match op {
        Op::Add | Op::Sub | Op::Xor | Op::Or | Op::UnsignedMax => constant == 0,
        Op::Shl | Op::Shr | Op::SignedShr | Op::RotateLeft => constant & u64::from(bits - 1) == 0,
        Op::And | Op::UnsignedMin => constant == all,
        Op::Mul => constant == 1,
        Op::UnsignedDiv | Op::SignedDiv => constant <= 1,
        Op::UnsignedRem | Op::SignedRem => constant == 0,
        Op::SignedMax => constant == sign,
        Op::SignedMin => constant == sign - 1,
        Op::LeadingZeros | Op::TrailingZeros | Op::PopCount | Op::ByteSwap => false,
    }
}

/// How the emitted code of a case uses one save slot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SlotUse {
    /// A Save step writes the slot.
    pub written: bool,
    /// An emitted operation reads the slot as its right operand.
    pub read: bool,
}

/// The use of each save slot. An operation that ignores its right operand does not read the slot.
///
/// Go and Zig reject a declared variable that the code does not use.
pub(crate) fn slot_uses(steps: &[Step]) -> [SlotUse; SLOTS] {
    let mut uses = [SlotUse::default(); SLOTS];
    for step in steps {
        let reads_operand = match *step {
            Step::Scalar { op, .. } | Step::Loop { op, .. } | Step::Narrow { op, .. } => {
                !op.is_unary()
            }
            Step::Branch {
                then_op, else_op, ..
            } => !(then_op.is_unary() && else_op.is_unary()),
            Step::Save { slot } => {
                uses[slot].written = true;
                false
            }
            Step::Switch { .. } | Step::Load { .. } | Step::Store { .. } => false,
        };
        if let (true, Some(Operand::Saved(slot))) = (reads_operand, step.operand()) {
            uses[slot].read = true;
        }
    }
    uses
}

/// Case schema 1 can hold this step.
fn in_schema_1(step: &Step) -> bool {
    match *step {
        Step::Scalar {
            op, operand, wide, ..
        } => op.in_schema_1() && operand.is_mixed() && !wide,
        Step::Branch {
            then_op,
            else_op,
            operand,
            mask,
            select,
            ..
        } => {
            then_op.in_schema_1()
                && else_op.in_schema_1()
                && operand.is_mixed()
                && mask == u64::MAX
                && !select
        }
        Step::Loop { op, operand, .. } => op.in_schema_1() && operand.is_mixed(),
        Step::Switch { ref cases, default } => {
            default.0.in_schema_1() && cases.iter().all(|(_, op, _)| op.in_schema_1())
        }
        Step::Load { .. } | Step::Store { .. } => true,
        Step::Save { .. } | Step::Narrow { .. } => false,
    }
}

/// Portable C helpers for the case schema 2 operations.
///
/// GCC and Clang use their bit builtins. Other compilers use the portable formulas.
const C_OBSERVED_HELPERS: &str = "static uint64_t unsigned_div64(uint64_t x, uint64_t r) {
    return r == 0u ? x : x / r;
}

static uint64_t unsigned_rem64(uint64_t x, uint64_t r) {
    return r == 0u ? x : x % r;
}

static uint64_t magnitude64(uint64_t value) {
    return (value >> 63) != 0u ? UINT64_C(0) - value : value;
}

static uint64_t signed_div64(uint64_t x, uint64_t r) {
    uint64_t quotient;
    if (r == 0u || (x == (UINT64_C(1) << 63) && r == UINT64_MAX)) return x;
    quotient = magnitude64(x) / magnitude64(r);
    return ((x ^ r) >> 63) != 0u ? UINT64_C(0) - quotient : quotient;
}

static uint64_t signed_rem64(uint64_t x, uint64_t r) {
    uint64_t remainder;
    if (r == 0u || (x == (UINT64_C(1) << 63) && r == UINT64_MAX)) return x;
    remainder = magnitude64(x) % magnitude64(r);
    return (x >> 63) != 0u ? UINT64_C(0) - remainder : remainder;
}

static uint64_t pop_count64(uint64_t x) {
#if defined(__GNUC__) && !defined(__TINYC__)
    return (uint64_t)__builtin_popcountll(x);
#else
    x = x - ((x >> 1) & UINT64_C(0x5555555555555555));
    x = (x & UINT64_C(0x3333333333333333)) + ((x >> 2) & UINT64_C(0x3333333333333333));
    x = (x + (x >> 4)) & UINT64_C(0x0f0f0f0f0f0f0f0f);
    return (x * UINT64_C(0x0101010101010101)) >> 56;
#endif
}

static uint64_t leading_zeros64(uint64_t x) {
#if defined(__GNUC__) && !defined(__TINYC__)
    return x == 0u ? UINT64_C(64) : (uint64_t)__builtin_clzll(x);
#else
    x |= x >> 1;
    x |= x >> 2;
    x |= x >> 4;
    x |= x >> 8;
    x |= x >> 16;
    x |= x >> 32;
    return UINT64_C(64) - pop_count64(x);
#endif
}

static uint64_t trailing_zeros64(uint64_t x) {
#if defined(__GNUC__) && !defined(__TINYC__)
    return x == 0u ? UINT64_C(64) : (uint64_t)__builtin_ctzll(x);
#else
    return pop_count64((x & (UINT64_C(0) - x)) - 1u);
#endif
}

static uint64_t byte_swap64(uint64_t x) {
#if defined(__GNUC__) && !defined(__TINYC__)
    return __builtin_bswap64(x);
#else
    x = ((x & UINT64_C(0x00ff00ff00ff00ff)) << 8) | ((x >> 8) & UINT64_C(0x00ff00ff00ff00ff));
    x = ((x & UINT64_C(0x0000ffff0000ffff)) << 16) | ((x >> 16) & UINT64_C(0x0000ffff0000ffff));
    return (x << 32) | (x >> 32);
#endif
}

";

fn c_operand(operand: Operand, immediate: u64) -> String {
    match operand {
        Operand::Mixed => format!("y ^ UINT64_C({immediate})"),
        Operand::Constant => format!("UINT64_C({immediate})"),
        Operand::Input => "y".to_owned(),
        Operand::First => "first".to_owned(),
        Operand::Saved(slot) => format!("s{slot}"),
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
        Op::UnsignedDiv => format!("unsigned_div64({x}, {rhs})"),
        Op::UnsignedRem => format!("unsigned_rem64({x}, {rhs})"),
        Op::SignedDiv => format!("signed_div64({x}, {rhs})"),
        Op::SignedRem => format!("signed_rem64({x}, {rhs})"),
        Op::UnsignedMin => format!("({x} < ({rhs}) ? {x} : ({rhs}))"),
        Op::UnsignedMax => format!("({x} > ({rhs}) ? {x} : ({rhs}))"),
        Op::SignedMin => format!("(signed_less64({x}, {rhs}) ? {x} : ({rhs}))"),
        Op::SignedMax => format!("(signed_less64({x}, {rhs}) ? ({rhs}) : {x})"),
        Op::LeadingZeros => format!("leading_zeros64({x})"),
        Op::TrailingZeros => format!("trailing_zeros64({x})"),
        Op::PopCount => format!("pop_count64({x})"),
        Op::ByteSwap => format!("byte_swap64({x})"),
    }
}

/// The C family helper that applies one operation.
///
/// The helper has external linkage, so the compiler sees a call before inlining.
fn c_helper(op: Op) -> &'static str {
    match op {
        Op::Add => "lab_add",
        Op::Sub => "lab_sub",
        Op::Mul => "lab_mul",
        Op::Xor => "lab_xor",
        Op::And => "lab_and",
        Op::Or => "lab_or",
        Op::Shl => "lab_shl",
        Op::Shr => "lab_shr",
        Op::SignedShr => "lab_signed_shr",
        Op::RotateLeft => "lab_rotate_left",
        Op::UnsignedDiv => "lab_unsigned_div",
        Op::UnsignedRem => "lab_unsigned_rem",
        Op::SignedDiv => "lab_signed_div",
        Op::SignedRem => "lab_signed_rem",
        Op::UnsignedMin => "lab_unsigned_min",
        Op::UnsignedMax => "lab_unsigned_max",
        Op::SignedMin => "lab_signed_min",
        Op::SignedMax => "lab_signed_max",
        Op::LeadingZeros => "lab_leading_zeros",
        Op::TrailingZeros => "lab_trailing_zeros",
        Op::PopCount => "lab_pop_count",
        Op::ByteSwap => "lab_byte_swap",
    }
}

/// One C block that applies a narrow operation to x and extends the result.
///
/// Every computation uses unsigned arithmetic, so no promotion to int can overflow.
fn c_narrow(op: Op, bits: u32, signed: bool, rhs: &str) -> String {
    let ty = format!("uint{bits}_t");
    let mask = bits - 1;
    let sign = 1_u64 << (bits - 1);
    let all = (1_u64 << bits) - 1;
    let extend = |name: &str| format!("(((uint64_t){name} ^ UINT64_C({sign})) - UINT64_C({sign}))");
    let (left, right) = (extend("n"), extend("r"));
    let value = match op {
        Op::Add => format!("({ty})((uint32_t)n + (uint32_t)r)"),
        Op::Sub => format!("({ty})((uint32_t)n - (uint32_t)r)"),
        Op::Mul => format!("({ty})((uint32_t)n * (uint32_t)r)"),
        Op::Xor => format!("({ty})(n ^ r)"),
        Op::And => format!("({ty})(n & r)"),
        Op::Or => format!("({ty})(n | r)"),
        Op::Shl => format!("({ty})((uint32_t)n << (r & {mask}u))"),
        Op::Shr => format!("({ty})(n >> (r & {mask}u))"),
        Op::SignedShr => {
            format!("({ty})arithmetic_right_shift64({left}, (uint32_t)(r & {mask}u))")
        }
        Op::RotateLeft => format!(
            "(r & {mask}u) == 0u ? n : ({ty})(((uint32_t)n << (r & {mask}u)) | ((uint32_t)n >> ({bits}u - (r & {mask}u))))"
        ),
        Op::UnsignedDiv => format!("r == 0u ? n : ({ty})(n / r)"),
        Op::UnsignedRem => format!("r == 0u ? n : ({ty})(n % r)"),
        Op::SignedDiv => format!("({ty})signed_div64({left}, {right})"),
        Op::SignedRem => {
            format!("(n == {sign}u && r == {all}u) ? n : ({ty})signed_rem64({left}, {right})")
        }
        Op::UnsignedMin => "n < r ? n : r".to_owned(),
        Op::UnsignedMax => "n > r ? n : r".to_owned(),
        Op::SignedMin => format!("signed_less64({left}, {right}) ? n : r"),
        Op::SignedMax => format!("signed_less64({left}, {right}) ? r : n"),
        Op::LeadingZeros => format!("({ty})(leading_zeros64((uint64_t)n) - {}u)", 64 - bits),
        Op::TrailingZeros => {
            format!("({ty})trailing_zeros64((uint64_t)n | (UINT64_C(1) << {bits}))")
        }
        Op::PopCount => format!("({ty})pop_count64((uint64_t)n)"),
        Op::ByteSwap => format!("({ty})(byte_swap64((uint64_t)n) >> {}u)", 64 - bits),
    };
    let result = if signed {
        extend("value")
    } else {
        "(uint64_t)value".to_owned()
    };
    format!(
        "{{ {ty} n = ({ty})x; {ty} r = ({ty})({rhs}); {ty} value = ({ty})({value}); x = {result}; }}"
    )
}

fn rust_operand(operand: Operand, immediate: u64) -> String {
    match operand {
        Operand::Mixed => format!("y ^ {immediate}u64"),
        Operand::Constant => format!("{immediate}u64"),
        Operand::Input => "y".to_owned(),
        Operand::First => "first".to_owned(),
        Operand::Saved(slot) => format!("s{slot}"),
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
        Op::UnsignedDiv => format!("match {rhs} {{ 0 => {x}, divisor => {x} / divisor }}"),
        Op::UnsignedRem => format!("match {rhs} {{ 0 => {x}, divisor => {x} % divisor }}"),
        Op::SignedDiv => format!(
            "match ({x} as i64, ({rhs}) as i64) {{ (_, 0) | (i64::MIN, -1) => {x}, (left, right) => (left / right) as u64 }}"
        ),
        Op::SignedRem => format!(
            "match ({x} as i64, ({rhs}) as i64) {{ (_, 0) | (i64::MIN, -1) => {x}, (left, right) => (left % right) as u64 }}"
        ),
        Op::UnsignedMin => format!("{x}.min({rhs})"),
        Op::UnsignedMax => format!("{x}.max({rhs})"),
        Op::SignedMin => format!("({x} as i64).min(({rhs}) as i64) as u64"),
        Op::SignedMax => format!("({x} as i64).max(({rhs}) as i64) as u64"),
        Op::LeadingZeros => format!("u64::from({x}.leading_zeros())"),
        Op::TrailingZeros => format!("u64::from({x}.trailing_zeros())"),
        Op::PopCount => format!("u64::from({x}.count_ones())"),
        Op::ByteSwap => format!("{x}.swap_bytes()"),
    }
}

/// Compute through u128 and i128, then keep the low word. Division keeps its 64-bit form.
fn rust_wide_op(op: Op, x: &str, rhs: &str) -> String {
    let (wide, right) = (format!("({x} as u128)"), format!("(({rhs}) as u128)"));
    let (signed, signed_right) = (
        format!("(({x} as i64) as i128)"),
        format!("((({rhs}) as i64) as i128)"),
    );
    match op {
        Op::Add => format!("{wide}.wrapping_add({right}) as u64"),
        Op::Sub => format!("{wide}.wrapping_sub({right}) as u64"),
        Op::Mul => format!("{wide}.wrapping_mul({right}) as u64"),
        Op::Xor => format!("({wide} ^ {right}) as u64"),
        Op::And => format!("({wide} & {right}) as u64"),
        Op::Or => format!("({wide} | {right}) as u64"),
        Op::Shl => format!("({wide} << (({rhs}) & 63)) as u64"),
        Op::Shr => format!("({wide} >> (({rhs}) & 63)) as u64"),
        Op::SignedShr => format!("({signed} >> (({rhs}) & 63)) as u64"),
        Op::RotateLeft => format!(
            "{{ let shift = ({rhs}) & 63; (({wide} << shift) | ({wide} >> (64 - shift))) as u64 }}"
        ),
        Op::UnsignedMin => format!("{wide}.min({right}) as u64"),
        Op::UnsignedMax => format!("{wide}.max({right}) as u64"),
        Op::SignedMin => format!("{signed}.min({signed_right}) as u64"),
        Op::SignedMax => format!("{signed}.max({signed_right}) as u64"),
        Op::LeadingZeros => format!("u64::from({wide}.leading_zeros() - 64)"),
        Op::TrailingZeros => format!("u64::from(({wide} | (1u128 << 64)).trailing_zeros())"),
        Op::PopCount => format!("u64::from({wide}.count_ones())"),
        Op::ByteSwap => format!("({wide}.swap_bytes() >> 64) as u64"),
        Op::UnsignedDiv | Op::SignedDiv | Op::UnsignedRem | Op::SignedRem => rust_op(op, x, rhs),
    }
}

/// One Rust block that applies a narrow operation to x and extends the result.
fn rust_narrow(op: Op, bits: u32, signed: bool, rhs: &str) -> String {
    let (unsigned_type, signed_type) = (format!("u{bits}"), format!("i{bits}"));
    let value = match op {
        Op::Add => "n.wrapping_add(r)".to_owned(),
        Op::Sub => "n.wrapping_sub(r)".to_owned(),
        Op::Mul => "n.wrapping_mul(r)".to_owned(),
        Op::Xor => "n ^ r".to_owned(),
        Op::And => "n & r".to_owned(),
        Op::Or => "n | r".to_owned(),
        Op::Shl => "n.wrapping_shl(u32::from(r))".to_owned(),
        Op::Shr => "n.wrapping_shr(u32::from(r))".to_owned(),
        Op::SignedShr => {
            format!("(n as {signed_type}).wrapping_shr(u32::from(r)) as {unsigned_type}")
        }
        Op::RotateLeft => "n.rotate_left(u32::from(r))".to_owned(),
        Op::UnsignedDiv => "match r { 0 => n, divisor => n / divisor }".to_owned(),
        Op::UnsignedRem => "match r { 0 => n, divisor => n % divisor }".to_owned(),
        Op::SignedDiv => format!(
            "match (n as {signed_type}, r as {signed_type}) {{ (_, 0) | ({signed_type}::MIN, -1) => n, (left, right) => (left / right) as {unsigned_type} }}"
        ),
        Op::SignedRem => format!(
            "match (n as {signed_type}, r as {signed_type}) {{ (_, 0) | ({signed_type}::MIN, -1) => n, (left, right) => (left % right) as {unsigned_type} }}"
        ),
        Op::UnsignedMin => "n.min(r)".to_owned(),
        Op::UnsignedMax => "n.max(r)".to_owned(),
        Op::SignedMin => {
            format!("(n as {signed_type}).min(r as {signed_type}) as {unsigned_type}")
        }
        Op::SignedMax => {
            format!("(n as {signed_type}).max(r as {signed_type}) as {unsigned_type}")
        }
        Op::LeadingZeros => format!("n.leading_zeros() as {unsigned_type}"),
        Op::TrailingZeros => format!("n.trailing_zeros() as {unsigned_type}"),
        Op::PopCount => format!("n.count_ones() as {unsigned_type}"),
        Op::ByteSwap => "n.swap_bytes()".to_owned(),
    };
    let extend = if signed {
        format!("value as {signed_type} as u64")
    } else {
        "value as u64".to_owned()
    };
    format!(
        "{{ let n = x as {unsigned_type}; let r = ({rhs}) as {unsigned_type}; let value: {unsigned_type} = {value}; {extend} }}"
    )
}

pub(crate) struct Random(pub(crate) u64);

/// Operation weights for scalar-v2. Updates that keep x recoverable hold half the weight.
const OBSERVED_OPS: [(Op, u64); 22] = [
    (Op::Add, 12),
    (Op::Sub, 11),
    (Op::Mul, 9),
    (Op::Xor, 12),
    (Op::And, 4),
    (Op::Or, 4),
    (Op::Shl, 4),
    (Op::Shr, 4),
    (Op::SignedShr, 4),
    (Op::RotateLeft, 9),
    (Op::UnsignedDiv, 2),
    (Op::SignedDiv, 2),
    (Op::UnsignedRem, 2),
    (Op::SignedRem, 2),
    (Op::UnsignedMin, 1),
    (Op::UnsignedMax, 1),
    (Op::SignedMin, 1),
    (Op::SignedMax, 1),
    (Op::LeadingZeros, 2),
    (Op::TrailingZeros, 2),
    (Op::PopCount, 2),
    (Op::ByteSwap, 5),
];

/// Loop body weights for scalar-v2. Division, remainder, minimum, maximum, and bit
/// counts reach a fixed point after one update, which hides the iteration count.
const LOOP_OPS: [(Op, u64); 11] = [
    (Op::Add, 12),
    (Op::Sub, 10),
    (Op::Mul, 10),
    (Op::Xor, 12),
    (Op::And, 4),
    (Op::Or, 4),
    (Op::Shl, 5),
    (Op::Shr, 5),
    (Op::SignedShr, 5),
    (Op::RotateLeft, 10),
    (Op::ByteSwap, 3),
];

/// Words that every scalar profile pairs with each other as inputs.
const INPUT_BOUNDARIES: [u64; 10] = [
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

impl Random {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        x ^ (x >> 31)
    }

    fn op(&mut self) -> Op {
        Op::SCHEMA_1[(self.next() % Op::SCHEMA_1.len() as u64) as usize]
    }

    fn step(&mut self, kind: u64) -> Step {
        match kind {
            0 => Step::scalar(self.op(), self.next()),
            1 => Step::branch(
                match self.next() % 3 {
                    0 => Condition::Equal,
                    1 => Condition::UnsignedLess,
                    _ => Condition::SignedLess,
                },
                self.next(),
                self.op(),
                self.op(),
                self.next(),
            ),
            2 => Step::repeat(
                1 + (self.next() % u64::from(MAX_LOOP_LIMIT)) as u32,
                self.op(),
                self.next(),
            ),
            _ => crate::switch::step(self.next()),
        }
    }

    fn any_step(&mut self) -> Step {
        let kind = self.next() % 4;
        self.step(kind)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    fn observed_op(&mut self, mask: Option<&OperationMask>) -> Op {
        self.weighted(&OBSERVED_OPS, |op| {
            mask.is_none_or(|mask| mask.contains(op))
        })
        .expect("The scalar operation table contains the mask")
    }

    fn weighted(&mut self, table: &[(Op, u64)], allows: impl Fn(Op) -> bool) -> Option<Op> {
        let entries = table.iter().copied().filter(|&(op, _)| allows(op));
        let total: u64 = entries.clone().map(|(_, weight)| weight).sum();
        if total == 0 {
            return None;
        }
        let mut pick = self.below(total);
        for (op, weight) in entries {
            if pick < weight {
                return Some(op);
            }
            pick -= weight;
        }
        unreachable!("The weights cover every pick")
    }

    /// Draw 0, 1, -1, the sign words, 2^k, 2^k-1, 2^k+1, a high mask, a pattern, or a shift count.
    fn boundary(&mut self) -> u64 {
        let power = 1_u64 << self.below(64);
        match self.below(7) {
            0 => [
                0,
                1,
                u64::MAX,
                1 << 63,
                (1 << 63) - 1,
                0xaaaa_aaaa_aaaa_aaaa,
                0x5555_5555_5555_5555,
                0x00ff_00ff_00ff_00ff,
                0x0f0f_0f0f_0f0f_0f0f,
            ][self.below(9) as usize],
            1 => power,
            2 => power.wrapping_mul(2).wrapping_sub(1),
            3 => power.wrapping_add(1),
            4 => !(power - 1),
            5 => power - 1,
            _ => self.below(67),
        }
    }

    /// Draw a boundary word half of the time and a uniform word otherwise.
    fn constant(&mut self) -> u64 {
        if self.chance(50) {
            self.boundary()
        } else {
            self.next()
        }
    }

    /// Draw a right operand: y ^ imm, imm, y, the first input, or a written slot.
    ///
    /// A constant never makes the operation an identity at `bits`, because such a
    /// step leaves nothing for a compiler to get wrong.
    fn operand(&mut self, op: Op, bits: u32, written: &[bool; SLOTS]) -> (Operand, u64) {
        if op.is_unary() {
            // The operation ignores this operand. A varying word keeps a wrong
            // binary operation in its place visible.
            return (Operand::Mixed, self.next());
        }
        let shift = matches!(op, Op::Shl | Op::Shr | Op::SignedShr | Op::RotateLeft);
        let slots: Vec<usize> = (0..SLOTS).filter(|&slot| written[slot]).collect();
        match self.below(100) {
            0..28 => (Operand::Mixed, self.constant()),
            28..52 => loop {
                let constant = if shift && self.chance(60) {
                    self.below(67)
                } else if op == Op::Mul && self.chance(75) {
                    self.constant() | 1
                } else {
                    self.constant()
                };
                if !identity(op, bits, constant) {
                    break (Operand::Constant, constant);
                }
            },
            52..64 => (Operand::Input, 0),
            64..84 => (Operand::First, 0),
            _ if !slots.is_empty() => (
                Operand::Saved(slots[self.below(slots.len() as u64) as usize]),
                0,
            ),
            _ => (Operand::First, 0),
        }
    }

    /// Draw a pivot, and an Equal mask, so that the input rows take both arms when they can.
    ///
    /// A candidate pivot puts one row at the comparison boundary. The search keeps the
    /// candidate with the most rows on its smaller side and stops at a quarter of the rows.
    fn branch_pivot(&mut self, condition: Condition, rows: &[Machine]) -> (u64, u64) {
        let mask = if condition == Condition::Equal {
            self.equal_mask()
        } else {
            u64::MAX
        };
        if rows.is_empty() {
            return (self.next(), mask);
        }
        let mut best = (0, self.next());
        for _ in 0..8 {
            let row = rows[self.below(rows.len() as u64) as usize];
            let pivot = if condition == Condition::Equal || self.chance(50) {
                row.x ^ row.y
            } else {
                self.next()
            };
            let taken = rows
                .iter()
                .filter(|row| {
                    crate::evaluator::condition_holds(condition, mask, row.x, row.y ^ pivot)
                })
                .count();
            let smaller = taken.min(rows.len() - taken);
            if smaller > best.0 {
                best = (smaller, pivot);
            }
            if smaller * 4 >= rows.len() {
                break;
            }
        }
        (best.1, mask)
    }

    /// Draw the bits that an Equal branch compares.
    fn equal_mask(&mut self) -> u64 {
        match self.below(20) {
            0..7 => u64::MAX,
            7..14 => (1 << (1 + self.below(3))) - 1,
            _ => {
                let mut mask = 0;
                for _ in 0..=self.below(3) {
                    mask |= 1 << self.below(64);
                }
                mask
            }
        }
    }

    fn observed_kind(&mut self) -> u64 {
        match self.below(100) {
            0..35 => 0,
            35..57 => 1,
            57..72 => 2,
            72..92 => 3,
            _ => 4,
        }
    }

    /// Draw one schema 2 step.
    ///
    /// Branch pivots come from the accumulator of one row in `rows`, so that row
    /// reaches the comparison boundary. Without rows the pivot is uniform.
    fn observed_step(
        &mut self,
        kind: u64,
        rows: &[Machine],
        written: &[bool; SLOTS],
        mask: Option<&OperationMask>,
    ) -> Step {
        let kind = if kind == 1 && mask.is_some_and(|mask| mask.names().len() == 1) {
            0
        } else {
            kind
        };
        match kind {
            0 => {
                let op = self.observed_op(mask);
                let (operand, immediate) = self.operand(op, 64, written);
                Step::Scalar {
                    op,
                    immediate,
                    operand,
                    wide: self.chance(15),
                }
            }
            1 => {
                let condition = match self.below(10) {
                    0..4 => Condition::Equal,
                    4..7 => Condition::UnsignedLess,
                    _ => Condition::SignedLess,
                };
                let then_op = self.observed_op(mask);
                let else_op = if let Some(mask) = mask {
                    self.weighted(&OBSERVED_OPS, |op| op != then_op && mask.contains(op))
                        .expect("The branch table contains a second operation")
                } else {
                    let mut op = self.observed_op(None);
                    while op == then_op {
                        op = self.observed_op(None);
                    }
                    op
                };
                let (operand, immediate) = self.operand(then_op, 64, written);
                let (pivot, mask) = self.branch_pivot(condition, rows);
                Step::Branch {
                    condition,
                    pivot,
                    then_op,
                    else_op,
                    immediate,
                    operand,
                    mask,
                    select: self.chance(30),
                }
            }
            2 => {
                let limit = 1 + self.below(u64::from(MAX_LOOP_LIMIT)) as u32;
                let Some(op) =
                    self.weighted(&LOOP_OPS, |op| mask.is_none_or(|mask| mask.contains(op)))
                else {
                    return self.observed_step(0, rows, written, mask);
                };
                let (operand, immediate) = self.operand(op, 64, written);
                Step::Loop {
                    limit,
                    op,
                    immediate,
                    operand,
                }
            }
            3 => {
                let bits = NARROW_BITS[self.below(NARROW_BITS.len() as u64) as usize];
                let signed = self.chance(50);
                // At 8 bits, byte swap does not change the value.
                let op = if let Some(mask) = mask {
                    let Some(op) = self.weighted(&OBSERVED_OPS, |op| {
                        mask.contains(op) && (bits != 8 || op != Op::ByteSwap)
                    }) else {
                        return self.observed_step(0, rows, written, Some(mask));
                    };
                    op
                } else {
                    let mut op = self.observed_op(None);
                    while bits == 8 && op == Op::ByteSwap {
                        op = self.observed_op(None);
                    }
                    op
                };
                let (operand, immediate) = self.operand(op, bits, written);
                Step::Narrow {
                    bits,
                    signed,
                    op,
                    immediate,
                    operand,
                }
            }
            _ => Step::Save {
                slot: self.below(SLOTS as u64) as usize,
            },
        }
    }

    /// Draw one step for a mutation of a case with this schema.
    fn step_for_schema(&mut self, schema: u32, mask: Option<&OperationMask>) -> Step {
        if schema == OBSERVED_SCHEMA {
            let kind = self.observed_kind();
            self.observed_step(kind, &[], &[true; SLOTS], mask)
        } else {
            self.any_step()
        }
    }
}

/// Generate one case under the selected profile.
pub fn generate_with_profile(seed: u64, size: usize, profile: GenerationProfile) -> Case {
    match profile {
        GenerationProfile::Scalar => generate(seed, size),
        GenerationProfile::ScalarV2 => generate_observed(seed, size),
        GenerationProfile::BoundedBuffers => generate_bounded_buffers(seed, size),
        GenerationProfile::Switch => generate_switch(seed),
    }
}

/// Generate a scalar-v2 case with the versioned operation-mask policy.
pub fn generate_with_mask(
    seed: u64,
    size: usize,
    profile: GenerationProfile,
    mask: &OperationMask,
) -> Result<Case> {
    mask.validate_profile(profile)?;
    Ok(generate_observed_with_mask(seed, size, Some(mask)))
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

/// Pair every input boundary with every other, then add `uniform` uniform rows.
fn scalar_inputs(random: &mut Random, uniform: usize) -> Vec<[u64; 2]> {
    let mut inputs = Vec::with_capacity(INPUT_BOUNDARIES.len() * INPUT_BOUNDARIES.len() + uniform);
    for a in INPUT_BOUNDARIES {
        for b in INPUT_BOUNDARIES {
            inputs.push([a, b]);
        }
    }
    for _ in 0..uniform {
        inputs.push([random.next(), random.next()]);
    }
    inputs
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
    let mut inputs = scalar_inputs(&mut random, 16);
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

/// Generate one case schema 2 program for the scalar-v2 profile.
///
/// The generator executes each new step on every input row, so branch pivots
/// come from accumulators that the rows reach.
/// Sizes below three become three. Sizes above MAX_STEPS become MAX_STEPS.
pub fn generate_observed(seed: u64, size: usize) -> Case {
    generate_observed_with_mask(seed, size, None)
}

fn generate_observed_with_mask(seed: u64, size: usize, mask: Option<&OperationMask>) -> Case {
    let mut random = Random(seed ^ 0x6f62_7365_7276_6564);
    let count = size.clamp(3, MAX_STEPS);
    let switch = seed
        .is_multiple_of(4)
        .then(|| crate::switch::step(seed.wrapping_sub(48) / 4))
        .filter(|step| mask.is_none_or(|mask| mask.allows_step(step)));
    let mut inputs = scalar_inputs(&mut random, MAX_INPUTS - INPUT_BOUNDARIES.len().pow(2));
    if let Some(step) = &switch {
        inputs = crate::switch::inputs(step, &inputs);
    }
    let mut rows: Vec<Machine> = inputs.iter().map(|&[a, b]| Machine::new(a, b)).collect();
    let mut written = [false; SLOTS];
    let mut steps = Vec::with_capacity(count);
    for index in 0..count {
        let step = match &switch {
            Some(step) if index == 0 => step.clone(),
            _ => {
                let kind = if index < 3 {
                    index as u64
                } else {
                    random.observed_kind()
                };
                random.observed_step(kind, &rows, &written, mask)
            }
        };
        if let Step::Save { slot } = step {
            written[slot] = true;
        }
        for row in &mut rows {
            row.execute(&step, &[], &mut []);
        }
        steps.push(step);
    }
    Case {
        buffers: None,
        contract: None,
        schema: OBSERVED_SCHEMA,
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
    case.validate()
        .expect("The bounded-buffer profile is valid");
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
    mutate_case(parent, seed, None)
}

/// Mutate one admitted scalar-v2 parent. Check mask provenance before calling this function.
pub fn mutate_with_mask(parent: &Case, seed: u64, mask: &OperationMask) -> Result<Case> {
    ensure!(
        parent.schema == OBSERVED_SCHEMA,
        "Masked mutation requires case schema {OBSERVED_SCHEMA}"
    );
    mutate_case(parent, seed, Some(mask))
}

fn mutate_case(parent: &Case, seed: u64, mask: Option<&OperationMask>) -> Result<Case> {
    if let Some(mask) = mask {
        mask.validate_case(parent)?;
    } else {
        parent.validate()?;
    }
    let mut random = Random(seed ^ parent.seed.rotate_left(13));
    let mut result = parent.clone();
    result.seed = seed;
    match random.next() % 9 {
        0 => {
            let step = random.step_for_schema(result.schema, mask);
            if result.steps.is_empty() {
                result.steps.push(step);
            } else {
                let index = random.next() as usize % result.steps.len();
                result.steps[index] = step;
            }
        }
        1 => {
            let step = random.step_for_schema(result.schema, mask);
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
                    pivot,
                    condition,
                    mask,
                    ..
                } => {
                    *pivot ^= bit;
                    *condition = match random.next() % 3 {
                        0 => Condition::Equal,
                        1 => Condition::UnsignedLess,
                        _ => Condition::SignedLess,
                    };
                    if *condition != Condition::Equal {
                        *mask = u64::MAX;
                    }
                }
                Step::Narrow {
                    immediate, bits, ..
                } => {
                    *immediate ^= bit;
                    *bits = NARROW_BITS[(random.next() % NARROW_BITS.len() as u64) as usize];
                }
                Step::Save { slot } => *slot = (random.next() % SLOTS as u64) as usize,
                Step::Loop { limit, .. } => {
                    *limit = (*limit + 1 + (random.next() % u64::from(MAX_LOOP_LIMIT)) as u32)
                        % (MAX_LOOP_LIMIT + 1);
                }
                instruction @ Step::Switch { .. } => {
                    let step = crate::switch::step(random.next());
                    if mask.is_none_or(|mask| mask.allows_step(&step)) {
                        *instruction = step;
                    }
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
                    buffers.output_len = (random.next() % (MAX_BUFFER_WORDS as u64 + 1)) as usize;
                }
                _ if !buffers.input.is_empty() => {
                    let index = random.next() as usize % buffers.input.len();
                    buffers.input[index] ^= 1_u64 << (random.next() % 64);
                }
                _ => {
                    buffers.output_len = (random.next() % (MAX_BUFFER_WORDS as u64 + 1)) as usize;
                }
            }
        }
        8 if result.buffers.is_some() => match random.next() % 3 {
            0 if !result.steps.is_empty() => {
                let index = random.next() as usize % result.steps.len();
                result.steps.remove(index);
            }
            1 => {
                let buffers = result.buffers.as_ref().expect("The guard checks buffers");
                let step = if !buffers.input.is_empty() && random.next().is_multiple_of(2) {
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
        },
        6 => {
            let mut step = crate::switch::step(random.next());
            if mask.is_some_and(|mask| !mask.allows_step(&step)) {
                step = random.observed_step(0, &[], &[true; SLOTS], mask);
            }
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
        let step = if mask.is_some() {
            random.observed_step(0, &[], &[false; SLOTS], mask)
        } else {
            Step::scalar(random.op(), random.next())
        };
        result.steps.push(step);
    }
    if let Some(step @ Step::Switch { .. }) = result.steps.first() {
        result.inputs = crate::switch::inputs(step, &result.inputs);
    }
    if result.steps == parent.steps && result.inputs == parent.inputs {
        result.inputs[0][0] ^= 1;
    }
    if let Some(mask) = mask {
        mask.validate_case(&result)?;
    } else {
        result.validate()?;
    }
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
            steps: vec![Step::scalar(op, immediate)],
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
            steps: vec![Step::branch(Condition::SignedLess, 0, Op::Add, Op::Sub, 1)],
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
            steps: vec![Step::repeat(32, Op::Add, 32)],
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
                Step::scalar(Op::Xor, 8),
                Step::branch(Condition::SignedLess, 8, Op::Sub, Op::Add, 1),
                Step::repeat(0, Op::Mul, u64::MAX),
                Step::repeat(4, Op::Add, 2),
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
        case.steps = vec![Step::repeat(MAX_LOOP_LIMIT + 1, Op::Add, 1)];
        assert!(case.validate().is_err());
        case.steps.clear();
        case.inputs.resize(MAX_INPUTS + 1, [0, 0]);
        assert!(case.validate().is_err());
        case.inputs.truncate(1);
        case.schema = OBSERVED_SCHEMA + 1;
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
            assert_eq!(
                case,
                generate_with_profile(seed, 16, GenerationProfile::BoundedBuffers)
            );
            input_lengths.insert(buffers.input.len());
            output_lengths.insert(buffers.output_len);
            assert!(
                case.steps
                    .iter()
                    .any(|step| !matches!(step, Step::Load { .. } | Step::Store { .. })),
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
                assert!(
                    case.steps
                        .iter()
                        .all(|step| !matches!(step, Step::Load { .. }))
                );
            }
            if buffers.output_len == 0 {
                assert!(
                    case.steps
                        .iter()
                        .all(|step| !matches!(step, Step::Store { .. }))
                );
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
