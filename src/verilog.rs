//! Verilog sources for combinational differential simulation.
//!
//! Each case becomes one synthesizable module and one testbench.
//! Width and signedness rules stay explicit. Every constant has a size, and every shift count masks to 63.
//! `$signed` appears only inside a self-contained helper. That helper takes and returns plain 64-bit vectors.

use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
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
    }
}

/// Emit the synthesizable module for a valid case.
pub fn module(case: &Case) -> String {
    case.validate().expect("Verilog source needs a valid case");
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
    source.push_str(
        "reg [63:0] x;\nreg [63:0] rhs;\nreg [63:0] next;\nreg [63:0] count;\nreg [63:0] index;\n\n",
    );
    source.push_str(
        "always @* begin\n    x = x_in;\n    rhs = 64'd0;\n    next = 64'd0;\n    count = 64'd0;\n",
    );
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
            } => {
                writeln!(source, "    rhs = y_in ^ {};", literal(immediate)).unwrap();
                writeln!(source, "    x = {};", op(operation, "x", "rhs")).unwrap();
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                writeln!(source, "    rhs = y_in ^ {};", literal(immediate)).unwrap();
                writeln!(source, "    next = {};", literal(pivot)).unwrap();
                source.push_str("    next = y_in ^ next;\n");
                let comparison = match condition {
                    Condition::Equal => "x == next".to_owned(),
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
                writeln!(source, "            rhs = y_in ^ {};", literal(immediate)).unwrap();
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
        }
    }
    source.push_str("    result = x ^ rotl64(y_in, 64'd17);\nend\n\nendmodule\n");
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
                Step::Scalar {
                    op: Op::SignedShr,
                    immediate: u64::MAX,
                },
                Step::Scalar {
                    op: Op::Shl,
                    immediate: 63,
                },
                Step::Branch {
                    condition: Condition::SignedLess,
                    pivot: 1 << 63,
                    then_op: Op::Mul,
                    else_op: Op::RotateLeft,
                    immediate: 7,
                },
                Step::Switch {
                    cases: vec![(1 << 63, Op::Add, 0), (u64::MAX, Op::Or, 3)],
                    default: (Op::Xor, 9),
                },
                Step::Loop {
                    limit: 3,
                    op: Op::Sub,
                    immediate: 5,
                },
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
