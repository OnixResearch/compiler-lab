use super::{Compiler, Execution, Options, Outcome, Session, process_passed};
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::process::Command;

pub(super) const LEVELS: [u8; 2] = [0, 3];

#[derive(Serialize)]
struct Row {
    shape: &'static str,
    row: usize,
    inputs: [u64; 2],
    expected: u64,
}

fn materialize(session: &Session) -> Result<Vec<Row>> {
    let corpus = crate::switch::corpus();
    let mut rows = Vec::new();
    let mut source = String::new();
    let mut inputs = String::new();
    let mut main = String::from(
        "fn main() {\n    let path = std::env::args_os().nth(1).unwrap();\n    let text = std::fs::read_to_string(path).unwrap();\n    let mut words = text.split_ascii_whitespace().map(|s| s.parse::<u64>().unwrap());\n",
    );
    for (index, (shape, case)) in corpus.into_iter().enumerate() {
        case.validate()?;
        writeln!(source, "mod shape_{index} {{")?;
        source.push_str(&case.rust_const_switch());
        writeln!(source, "pub const CTFE: [u64; {}] = [", case.inputs.len())?;
        for (row, (&[a, b], expected)) in case.inputs.iter().zip(case.expected()).enumerate() {
            writeln!(source, "    kernel({a}, {b}),")?;
            writeln!(inputs, "{a} {b}")?;
            rows.push(Row {
                shape,
                row,
                inputs: [a, b],
                expected,
            });
        }
        source.push_str("];\n}\n");
        writeln!(main, "    for ctfe in shape_{index}::CTFE {{")?;
        writeln!(
            main,
            "        let runtime = shape_{index}::kernel(words.next().unwrap(), words.next().unwrap());"
        )?;
        main.push_str("        println!(\"{ctfe} {runtime}\");\n    }\n");
    }
    source.push_str(&main);
    source.push_str("    assert!(words.next().is_none());\n}\n");
    fs::write(session.root.join("switch_ctfe.rs"), source)?;
    fs::write(session.root.join("inputs.txt"), inputs)?;
    session.write("rows.json", &rows)?;
    session.check_storage()?;
    Ok(rows)
}

// Rows in stdout, inputs.txt, and rows.json have the same corpus order.
fn check_words(rows: &[Row], stdout: &str) -> Result<()> {
    let mut lines = stdout.lines();
    for row in rows {
        let name = row.shape;
        let index = row.row;
        let line = lines
            .next()
            .ok_or_else(|| anyhow::anyhow!("{name} row {index}: missing output"))?;
        let mut words = line.split_ascii_whitespace();
        for lane in ["CTFE", "runtime"] {
            let word = words.next().unwrap_or("<missing>");
            ensure!(
                word.parse::<u64>().ok() == Some(row.expected),
                "{name} row {index} {lane}: expected {}, got {word}",
                row.expected
            );
        }
        ensure!(
            words.next().is_none(),
            "{name} row {index}: extra output word"
        );
    }
    ensure!(
        lines.next().is_none(),
        "Extra output after the last switch row"
    );
    Ok(())
}

fn execute(
    session: &mut Session,
    compiler: &Compiler,
    source: &Path,
    rows: &[Row],
    level: u8,
) -> Result<Execution> {
    let label = format!("switch-ctfe-O{level}");
    let binary = session.root.join(&label);
    let mut command = compiler.command(level)?;
    command
        .arg("--edition=2021")
        .arg(source)
        .arg("-o")
        .arg(&binary);
    let compile = session.run(&format!("{label}-compile"), &mut command)?;
    let mut result = Execution::empty(Outcome::from_process(&compile));
    let compiled = process_passed(&compile);
    result.compile = Some(compile);
    if !compiled {
        result.error = Some(format!("{label}: compilation failed"));
        return Ok(result);
    }
    let mut command = Command::new(binary);
    command.arg(session.root.join("inputs.txt"));
    let output = session.run(&format!("{label}-execute"), &mut command)?;
    result.outcome = Outcome::from_process(&output);
    if process_passed(&output) {
        if let Err(error) = check_words(rows, &output.stdout) {
            result.outcome = Outcome::Fail;
            result.error = Some(error.to_string());
        } else if !output.stderr_matches("") {
            result.outcome = Outcome::Fail;
            result.error = Some("Unexpected runtime stderr".into());
        }
    }
    result.execute = Some(output);
    Ok(result)
}

pub(super) fn run(options: &Options, session: &mut Session, request: Value) -> Result<bool> {
    let rows = materialize(session)?;
    let source = session.root.join("switch_ctfe.rs");
    let mut results = Vec::new();
    let mut outcome = Outcome::Pass;
    let mut detail = format!(
        "Both lanes matched the model for all {} rows at O0 and O3.",
        rows.len()
    );
    match Compiler::resolve(session, &options.common.toolchain, &options.compiler) {
        Err(error) => {
            outcome = Outcome::from_error(&error);
            detail = format!("Compiler setup failed: {error:#}");
        }
        Ok(compiler) => {
            for level in LEVELS {
                let result =
                    execute(session, &compiler, &source, &rows, level).unwrap_or_else(|error| {
                        let mut result = Execution::empty(Outcome::from_error(&error));
                        result.error = Some(format!("{error:#}"));
                        result
                    });
                if outcome == Outcome::Pass && result.outcome != Outcome::Pass {
                    outcome = result.outcome;
                    detail = format!(
                        "O{level}: {}",
                        result.error.as_deref().unwrap_or(outcome.label())
                    );
                }
                results.push(json!({"optimization": level, "execution": result}));
            }
        }
    }
    session.finish(
        &json!({"schema": 1, "request": request, "source": source,
        "inputs": "inputs.txt", "oracle": "rows.json", "row_count": rows.len(),
        "results": results, "outcome": outcome, "detail": detail}),
        outcome == Outcome::Pass,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_one_changed_switch_word() {
        let (shape, case) = crate::switch::corpus().remove(0);
        let expected = case.expected()[0];
        let rows = [Row {
            shape,
            row: 0,
            inputs: case.inputs[0],
            expected,
        }];
        let wrong = expected ^ 1;
        assert!(check_words(&rows, &format!("{expected} {expected}\n")).is_ok());
        for (lane, line) in [
            ("CTFE", format!("{wrong} {expected}\n")),
            ("runtime", format!("{expected} {wrong}\n")),
        ] {
            let error = check_words(&rows, &line).unwrap_err();
            assert!(error.to_string().contains(&format!("{shape} row 0 {lane}")));
        }
    }
}
