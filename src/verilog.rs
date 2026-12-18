//! Verilog sources for combinational differential simulation.
//!
//! Each case becomes one synthesizable module and one testbench.
//! Width and signedness rules stay explicit. Every constant has a size, and every shift count masks to 63.
//! `$signed` appears only inside a self-contained helper. That helper takes and returns plain unsigned vectors.
//! Case schema 2 adds a checksum register, four save slots, and native 8, 16, and 32-bit vectors.
//! A narrow step reads slices of the 64-bit words and extends its result back to 64 bits.

use crate::case::Case;
use crate::evaluator::{Condition, Operand, SLOTS, Step};
use crate::integer::{NARROW_BITS, Op};
use std::fmt::Write;

const HELPERS: &str = "\
function [63:0] rotl64;\n\
    input [63:0] value;\n\
    input [63:0] shift;\n\
    reg [63:0] amount;\n\
    reg [63:0] result;\n\
    begin\n\
        amount = shift & 64'd63;\n\
        if (amount == 64'd0) begin\n\
            result = value;\n\
        end else begin\n\
            result = (value << amount) | (value >> (64'd64 - amount));\n\
        end\n\
        rotl64 = result;\n\
    end\n\
endfunction\n\n\
function [63:0] ashr64;\n\
    input [63:0] value;\n\
    input [63:0] shift;\n\
    reg [63:0] amount;\n\
    reg [63:0] result;\n\
    begin\n\
        amount = shift & 64'd63;\n\
        if (amount == 64'd0) begin\n\
            result = value;\n\
        end else begin\n\
            result = value >> amount;\n\
            if (value[63]) begin\n\
                result = result | (~64'd0 << (64'd64 - amount));\n\
            end\n\
        end\n\
        ashr64 = result;\n\
    end\n\
endfunction\n\n\
function signed_less64;\n\
    input [63:0] left;\n\
    input [63:0] right;\n\
    begin\n\
        signed_less64 = ($signed(left) < $signed(right));\n\
    end\n\
endfunction\n\n";

fn literal(value: u64) -> String {
    format!("64'h{value:016x}")
}

fn port_name(prefix: &str, index: usize) -> String {
    format!("{prefix}{index}")
}

/// One operation over two 64-bit vectors. Both operands stay unsigned here.
fn op(op: Op, left: &str, right: &str) -> String {
    match op {
        Op::Add => format!("({left} + {right})"),
        Op::Sub => format!("({left} - {right})"),
        Op::Mul => format!("({left} * {right})"),
        Op::Xor => format!("({left} ^ {right})"),
        Op::And => format!("({left} & {right})"),
        Op::Or => format!("({left} | {right})"),
        Op::Shl => format!("({left} << ({right} & 64'd63))"),
        Op::Shr => format!("({left} >> ({right} & 64'd63))"),
        Op::SignedShr => format!("ashr64({left}, {right})"),
        Op::RotateLeft => format!("rotl64({left}, {right})"),
        Op::UnsignedDiv => format!("(({right} == 64'd0) ? {left} : ({left} / {right}))"),
        Op::UnsignedRem => format!("(({right} == 64'd0) ? {left} : ({left} % {right}))"),
        Op::SignedDiv => format!("signed_div64({left}, {right})"),
        Op::SignedRem => format!("signed_rem64({left}, {right})"),
        Op::UnsignedMin => format!("(({left} < {right}) ? {left} : {right})"),
        Op::UnsignedMax => format!("(({left} < {right}) ? {right} : {left})"),
        Op::SignedMin => format!("(signed_less64({left}, {right}) ? {left} : {right})"),
        Op::SignedMax => format!("(signed_less64({left}, {right}) ? {right} : {left})"),
        Op::LeadingZeros => format!("leading_zeros64({left})"),
        Op::TrailingZeros => format!("trailing_zeros64({left})"),
        Op::PopCount => format!("pop_count64({left})"),
        Op::ByteSwap => format!("byte_swap64({left})"),
    }
}

/// The schema 2 helpers at one width. Each helper takes and returns plain vectors.
///
/// Signed division and remainder guard a zero divisor and the overflowing quotient.
/// The bit counts are loops over the bits, and the byte swap is one concatenation.
fn width_helpers(bits: u32) -> String {
    let top = bits - 1;
    let minimum = 1_u64 << top;
    let all = if bits == 64 {
        u64::MAX
    } else {
        (1_u64 << bits) - 1
    };
    let mut text = String::new();
    for (name, operator) in [("signed_div", "/"), ("signed_rem", "%")] {
        write!(
            text,
            "function [{top}:0] {name}{bits};\n\
             \x20   input [{top}:0] left;\n\
             \x20   input [{top}:0] right;\n\
             \x20   begin\n\
             \x20       if (right == {bits}'d0 || (left == {bits}'h{minimum:x} && right == {bits}'h{all:x})) begin\n\
             \x20           {name}{bits} = left;\n\
             \x20       end else begin\n\
             \x20           {name}{bits} = $signed(left) {operator} $signed(right);\n\
             \x20       end\n\
             \x20   end\n\
             endfunction\n\n"
        )
        .unwrap();
    }
    if bits != 64 {
        write!(
            text,
            "function signed_less{bits};\n\
             \x20   input [{top}:0] left;\n\
             \x20   input [{top}:0] right;\n\
             \x20   begin\n\
             \x20       signed_less{bits} = ($signed(left) < $signed(right));\n\
             \x20   end\n\
             endfunction\n\n"
        )
        .unwrap();
    }
    for (name, first, condition, step) in [
        ("leading_zeros", top as i64, "position >= 0", "position - 1"),
        (
            "trailing_zeros",
            0,
            &*format!("position < {bits}"),
            "position + 1",
        ),
    ] {
        write!(
            text,
            "function [{top}:0] {name}{bits};\n\
             \x20   input [{top}:0] value;\n\
             \x20   reg [{top}:0] count;\n\
             \x20   reg found;\n\
             \x20   integer position;\n\
             \x20   begin\n\
             \x20       count = {bits}'d0;\n\
             \x20       found = 1'b0;\n\
             \x20       for (position = {first}; {condition}; position = {step}) begin\n\
             \x20           if (!found) begin\n\
             \x20               if (value[position]) begin\n\
             \x20                   found = 1'b1;\n\
             \x20               end else begin\n\
             \x20                   count = count + {bits}'d1;\n\
             \x20               end\n\
             \x20           end\n\
             \x20       end\n\
             \x20       {name}{bits} = count;\n\
             \x20   end\n\
             endfunction\n\n"
        )
        .unwrap();
    }
    write!(
        text,
        "function [{top}:0] pop_count{bits};\n\
         \x20   input [{top}:0] value;\n\
         \x20   reg [{top}:0] count;\n\
         \x20   integer position;\n\
         \x20   begin\n\
         \x20       count = {bits}'d0;\n\
         \x20       for (position = 0; position < {bits}; position = position + 1) begin\n\
         \x20           if (value[position]) begin\n\
         \x20               count = count + {bits}'d1;\n\
         \x20           end\n\
         \x20       end\n\
         \x20       pop_count{bits} = count;\n\
         \x20   end\n\
         endfunction\n\n"
    )
    .unwrap();
    let bytes = (0..bits / 8)
        .map(|byte| format!("value[{}:{}]", byte * 8 + 7, byte * 8))
        .collect::<Vec<_>>()
        .join(", ");
    write!(
        text,
        "function [{top}:0] byte_swap{bits};\n\
         \x20   input [{top}:0] value;\n\
         \x20   begin\n\
         \x20       byte_swap{bits} = {{{bytes}}};\n\
         \x20   end\n\
         endfunction\n\n"
    )
    .unwrap();
    text
}

/// The right operand of one schema 2 step.
fn operand(operand: Operand, immediate: u64) -> String {
    match operand {
        Operand::Mixed => format!("y_in ^ {}", literal(immediate)),
        Operand::Constant => literal(immediate),
        Operand::Input => "y_in".to_owned(),
        Operand::First => "x_in".to_owned(),
        Operand::Saved(slot) => format!("s{slot}"),
    }
}

/// One narrow operation from `n{bits}` and `r{bits}` onto `v{bits}`, as native narrow vectors.
fn narrow(op: Op, bits: u32) -> String {
    let (n, r, v) = (format!("n{bits}"), format!("r{bits}"), format!("v{bits}"));
    let top = bits - 1;
    let shift = format!("{r}[{}:0]", bits.trailing_zeros() - 1);
    let value = match op {
        Op::Add => format!("{n} + {r}"),
        Op::Sub => format!("{n} - {r}"),
        Op::Mul => format!("{n} * {r}"),
        Op::Xor => format!("{n} ^ {r}"),
        Op::And => format!("{n} & {r}"),
        Op::Or => format!("{n} | {r}"),
        Op::Shl => format!("{n} << {shift}"),
        Op::Shr => format!("{n} >> {shift}"),
        Op::SignedShr => format!("{n}[{top}] ? ~(~{n} >> {shift}) : ({n} >> {shift})"),
        Op::RotateLeft => {
            return format!(
                "    rotate{bits} = {{{n}, {n}}} << {shift};\n    {v} = rotate{bits}[{}:{bits}];\n",
                2 * bits - 1
            );
        }
        Op::UnsignedDiv => format!("({r} == {bits}'d0) ? {n} : ({n} / {r})"),
        Op::UnsignedRem => format!("({r} == {bits}'d0) ? {n} : ({n} % {r})"),
        Op::SignedDiv => format!("signed_div{bits}({n}, {r})"),
        Op::SignedRem => format!("signed_rem{bits}({n}, {r})"),
        Op::UnsignedMin => format!("({n} < {r}) ? {n} : {r}"),
        Op::UnsignedMax => format!("({n} < {r}) ? {r} : {n}"),
        Op::SignedMin => format!("signed_less{bits}({n}, {r}) ? {n} : {r}"),
        Op::SignedMax => format!("signed_less{bits}({n}, {r}) ? {r} : {n}"),
        Op::LeadingZeros => format!("leading_zeros{bits}({n})"),
        Op::TrailingZeros => format!("trailing_zeros{bits}({n})"),
        Op::PopCount => format!("pop_count{bits}({n})"),
        Op::ByteSwap => format!("byte_swap{bits}({n})"),
    };
    format!("    {v} = {value};\n")
}

/// The bit widths of the narrow steps in a case.
fn narrow_widths(case: &Case) -> Vec<u32> {
    NARROW_BITS
        .into_iter()
        .filter(|&width| {
            case.steps
                .iter()
                .any(|step| matches!(*step, Step::Narrow { bits, .. } if bits == width))
        })
        .collect()
}

/// Fold the accumulator into the schema 2 checksum.
const CHECKSUM: &str = "    h = rotl64(h, 64'd7) ^ x;\n";

/// Emit the synthesizable module for a valid case.
pub fn module(case: &Case) -> String {
    case.validate().expect("Verilog source needs a valid case");
    let observed = case.observes_every_step();
    let widths = narrow_widths(case);
    let mut ports = vec![
        "    input [63:0] x_in".to_owned(),
        "    input [63:0] y_in".to_owned(),
    ];
    if let Some(buffers) = &case.buffers {
        for index in 0..buffers.input.len() {
            ports.push(format!("    input [63:0] {}", port_name("buf_in_", index)));
        }
        for index in 0..buffers.output_len {
            ports.push(format!(
                "    output reg [63:0] {}",
                port_name("buf_out_", index)
            ));
        }
    }
    ports.push("    output reg [63:0] result".to_owned());

    let mut source = String::from("module generated (\n");
    source.push_str(&ports.join(",\n"));
    source.push_str("\n);\n\n");
    source.push_str(HELPERS);
    if observed {
        for bits in [8, 16, 32, 64] {
            source.push_str(&width_helpers(bits));
        }
    }
    source.push_str(
        "reg [63:0] x;\nreg [63:0] rhs;\nreg [63:0] next;\nreg [63:0] count;\nreg [63:0] index;\n",
    );
    if observed {
        source.push_str("reg [63:0] h;\n");
        for slot in 0..SLOTS {
            writeln!(source, "reg [63:0] s{slot};").unwrap();
        }
        for &bits in &widths {
            let top = bits - 1;
            writeln!(
                source,
                "reg [{top}:0] n{bits};\nreg [{top}:0] r{bits};\nreg [{top}:0] v{bits};\nreg [{}:0] rotate{bits};",
                2 * bits - 1
            )
            .unwrap();
        }
    }
    source.push('\n');
    source.push_str(
        "always @* begin\n    x = x_in;\n    rhs = 64'd0;\n    next = 64'd0;\n    count = 64'd0;\n",
    );
    if observed {
        source.push_str("    h = 64'd0;\n");
        for slot in 0..SLOTS {
            writeln!(source, "    s{slot} = 64'd0;").unwrap();
        }
        for &bits in &widths {
            writeln!(
                source,
                "    n{bits} = {bits}'d0;\n    r{bits} = {bits}'d0;\n    v{bits} = {bits}'d0;\n    rotate{bits} = {}'d0;",
                2 * bits
            )
            .unwrap();
        }
    }
    if let Some(buffers) = &case.buffers {
        for index in 0..buffers.output_len {
            writeln!(source, "    {} = 64'd0;", port_name("buf_out_", index)).unwrap();
        }
    }
    for step in &case.steps {
        match *step {
            Step::Scalar {
                op: operation,
                immediate,
                operand: source_operand,
                ..
            } => {
                writeln!(source, "    rhs = {};", operand(source_operand, immediate)).unwrap();
                writeln!(source, "    x = {};", op(operation, "x", "rhs")).unwrap();
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
                operand: source_operand,
                mask,
                ..
            } => {
                writeln!(source, "    rhs = {};", operand(source_operand, immediate)).unwrap();
                writeln!(source, "    next = {};", literal(pivot)).unwrap();
                source.push_str("    next = y_in ^ next;\n");
                let comparison = match condition {
                    Condition::Equal if mask == u64::MAX => "x == next".to_owned(),
                    Condition::Equal => {
                        let mask = literal(mask);
                        format!("(x & {mask}) == (next & {mask})")
                    }
                    Condition::UnsignedLess => "x < next".to_owned(),
                    Condition::SignedLess => "signed_less64(x, next)".to_owned(),
                };
                writeln!(source, "    if ({comparison}) begin").unwrap();
                writeln!(source, "        x = {};", op(then_op, "x", "rhs")).unwrap();
                source.push_str("    end else begin\n");
                writeln!(source, "        x = {};", op(else_op, "x", "rhs")).unwrap();
                source.push_str("    end\n");
            }
            Step::Switch { ref cases, default } => {
                source.push_str("    case (x)\n");
                for &(label, operation, immediate) in cases {
                    writeln!(source, "        {}: begin", literal(label)).unwrap();
                    writeln!(source, "            rhs = y_in ^ {};", literal(immediate)).unwrap();
                    writeln!(source, "            x = {};", op(operation, "x", "rhs")).unwrap();
                    source.push_str("        end\n");
                }
                source.push_str("        default: begin\n");
                writeln!(source, "            rhs = y_in ^ {};", literal(default.1)).unwrap();
                writeln!(source, "            x = {};", op(default.0, "x", "rhs")).unwrap();
                source.push_str("        end\n    endcase\n");
            }
            Step::Loop {
                limit,
                op: operation,
                immediate,
                operand: source_operand,
            } => {
                writeln!(
                    source,
                    "    count = y_in % {};",
                    literal(u64::from(limit) + 1)
                )
                .unwrap();
                writeln!(
                    source,
                    "    for (index = 0; index < {}; index = index + 1) begin",
                    literal(u64::from(limit) + 1)
                )
                .unwrap();
                source.push_str("        if (index < count) begin\n");
                writeln!(
                    source,
                    "            rhs = {};",
                    operand(source_operand, immediate)
                )
                .unwrap();
                source.push_str("            next = rhs ^ index;\n");
                writeln!(source, "            x = {};", op(operation, "x", "next")).unwrap();
                source.push_str("        end\n    end\n");
            }
            Step::Load { index } => {
                writeln!(source, "    x = {};", port_name("buf_in_", index)).unwrap();
            }
            Step::Store { index } => {
                writeln!(source, "    {} = x;", port_name("buf_out_", index)).unwrap();
            }
            Step::Save { slot } => {
                writeln!(source, "    s{slot} = x;").unwrap();
            }
            Step::Narrow {
                bits,
                signed,
                op: operation,
                immediate,
                operand: source_operand,
            } => {
                let top = bits - 1;
                writeln!(source, "    rhs = {};", operand(source_operand, immediate)).unwrap();
                writeln!(
                    source,
                    "    n{bits} = x[{top}:0];\n    r{bits} = rhs[{top}:0];"
                )
                .unwrap();
                source.push_str(&narrow(operation, bits));
                let fill = 64 - bits;
                if signed {
                    writeln!(source, "    x = {{{{{fill}{{v{bits}[{top}]}}}}, v{bits}}};").unwrap();
                } else {
                    writeln!(source, "    x = {{{fill}'d0, v{bits}}};").unwrap();
                }
            }
        }
        if observed {
            source.push_str(CHECKSUM);
        }
    }
    if observed {
        source.push_str("    result = h ^ rotl64(y_in, 64'd17);\nend\n\nendmodule\n");
    } else {
        source.push_str("    result = x ^ rotl64(y_in, 64'd17);\nend\n\nendmodule\n");
    }
    source
}

/// Emit the testbench that prints the result and then every output word.
pub fn testbench(case: &Case) -> String {
    case.validate()
        .expect("Verilog testbench needs a valid case");
    let buffers = case.buffers.as_ref();
    let mut declarations = vec!["reg [63:0] x_in;".to_owned(), "reg [63:0] y_in;".to_owned()];
    let mut ports = vec![".x_in(x_in)".to_owned(), ".y_in(y_in)".to_owned()];
    if let Some(buffers) = buffers {
        for index in 0..buffers.input.len() {
            let name = port_name("buf_in_", index);
            declarations.push(format!("reg [63:0] {name};"));
            ports.push(format!(".{name}({name})"));
        }
        for index in 0..buffers.output_len {
            let name = port_name("buf_out_", index);
            declarations.push(format!("wire [63:0] {name};"));
            ports.push(format!(".{name}({name})"));
        }
    }
    declarations.push("wire [63:0] result;".to_owned());
    ports.push(".result(result)".to_owned());

    let mut source = String::from("module testbench;\n");
    for declaration in &declarations {
        writeln!(source, "    {declaration}").unwrap();
    }
    source.push_str("    generated dut (\n        ");
    source.push_str(&ports.join(",\n        "));
    source.push_str("\n    );\n\n    initial begin\n");
    for &[a, b] in &case.inputs {
        writeln!(source, "        x_in = {};", literal(a)).unwrap();
        writeln!(source, "        y_in = {};", literal(b)).unwrap();
        if let Some(buffers) = buffers {
            for (index, word) in buffers.input.iter().enumerate() {
                writeln!(
                    source,
                    "        {} = {};",
                    port_name("buf_in_", index),
                    literal(*word)
                )
                .unwrap();
            }
        }
        source.push_str("        #1;\n");
        source.push_str("        $display(\"%0d\", result);\n");
        if let Some(buffers) = buffers {
            for index in 0..buffers.output_len {
                writeln!(
                    source,
                    "        $display(\"%0d\", {});",
                    port_name("buf_out_", index)
                )
                .unwrap();
            }
        }
    }
    source.push_str("    end\nendmodule\n");
    source
}

/// Bundle file names avoid the Rocq `case.v`.
pub const MODULE_FILE: &str = "generated.v";
pub const TESTBENCH_FILE: &str = "testbench.v";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::SCHEMA;
    use crate::evaluator::Step;

    fn sample() -> Case {
        Case {
            schema: SCHEMA,
            seed: 53,
            inputs: vec![[0, 0], [u64::MAX, 63], [1 << 63, 127]],
            steps: vec![
                Step::scalar(Op::SignedShr, u64::MAX),
                Step::scalar(Op::Shl, 63),
                Step::branch(Condition::SignedLess, 1 << 63, Op::Mul, Op::RotateLeft, 7),
                Step::Switch {
                    cases: vec![(1 << 63, Op::Add, 0), (u64::MAX, Op::Or, 3)],
                    default: (Op::Xor, 9),
                },
                Step::repeat(3, Op::Sub, 5),
            ],
            buffers: None,
            contract: None,
        }
    }

    #[test]
    fn constants_have_explicit_width_and_shifts_mask_to_63() {
        let module = module(&sample());
        assert!(module.contains("64'hffffffffffffffff"));
        assert!(!module.contains(" >>> "));
        assert!(module.contains("<< (rhs & 64'd63)"));
        assert!(module.contains("ashr64(x, rhs)"));
        assert!(module.contains("signed_less64(x, next)"));
        assert!(module.contains("case (x)"));
        assert!(
            module.contains("for (index = 0; index < 64'h0000000000000004; index = index + 1)")
        );
    }

    #[test]
    fn signed_helpers_are_self_contained() {
        let module = module(&sample());
        for line in module.lines() {
            if line.contains("$signed") {
                assert!(
                    line.trim() == "signed_less64 = ($signed(left) < $signed(right));",
                    "unexpected mixed signed expression: {line}"
                );
            }
        }
    }
}
