use std::env;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use verified_logic::constant_folding::{
    ConstLat, OPCODE_ADD, OPCODE_AND, OPCODE_MUL, OPCODE_OR, OPCODE_SUB, OPCODE_XOR, fold_expr,
};

fn execute() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = env::args_os().skip(1);
    let input = arguments.next().ok_or("The input path is absent")?;
    if arguments.next().is_some() {
        return Err("The driver accepts one input path".into());
    }
    let reader = BufReader::new(File::open(input)?);
    let mut output = BufWriter::new(io::stdout().lock());
    for (line_index, line) in reader.lines().enumerate() {
        let line = line?;
        let mut fields = line.split_ascii_whitespace();
        let mut record = [0_u64; 6];
        for value in &mut record {
            *value = fields
                .next()
                .ok_or_else(|| format!("Record {line_index} lacks a field"))?
                .parse()?;
        }
        if fields.next().is_some() {
            return Err(format!("Record {line_index} has extra fields").into());
        }
        let [id, case, pair, opcode, a, b] = record;
        let operation = [
            OPCODE_ADD, OPCODE_SUB, OPCODE_MUL, OPCODE_AND, OPCODE_OR, OPCODE_XOR,
        ]
        .into_iter()
        .find(|candidate| u64::from(*candidate) == opcode);
        let (status, value) = match operation {
            Some(operation) => match fold_expr(operation, a, b) {
                ConstLat::Const(value) => (0_u8, value),
                ConstLat::Top => (1, 0),
                ConstLat::Bottom => (2, 0),
            },
            None => (3, 0),
        };
        writeln!(
            output,
            "{id} {case} {pair} {opcode} {a} {b} {status} {value}"
        )?;
    }
    output.flush()?;
    Ok(())
}

fn main() {
    if let Err(error) = execute() {
        crate::output::error_line(format_args!("Terrane driver error: {error}"));
        std::process::exit(1);
    }
}
