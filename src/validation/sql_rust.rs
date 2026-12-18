use super::{CommonOptions, Outcome, Session, Toolchain};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result};
use clap::Args;
use serde::Serialize;
use std::{fs, path::PathBuf, process::Command};

const SCHEMA: u32 = 1;
const PROFILE: &str = "sql-rust-v1";
const TRUST: &str = concat!(
    "The lab generated Rust from one fixed SQL query and compared its rows with SQLite. ",
    "SQLite and the Rust compiler stay trusted. ",
    "A passing case does not establish a general SQL-to-Rust compiler."
);
const TABLE: &str = "items";
const QUERY: &str = "SELECT id, value FROM items WHERE value >= 3 ORDER BY id";
const ROWS: &[(i64, i64)] = &[(1, 5), (2, 3), (3, 2), (4, 9)];

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Run the wrong generator and expect a row mismatch.
    #[arg(long)]
    pub negative_control: bool,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    trust: &'static str,
    query: &'static str,
    rows: Vec<(i64, i64)>,
    negative_control: bool,
    toolchain: Option<Toolchain>,
    sqlite_version: Option<String>,
    sqlite: Option<ProcessOutput>,
    generated_rust: String,
    generated_rust_blake3: String,
    generated_compile: Option<ProcessOutput>,
    generated_execution: Option<ProcessOutput>,
    sqlite_rows: String,
    rust_rows: String,
    rows_match: bool,
    outcome: Outcome,
    detail: Option<String>,
    passed: bool,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let report = match execute(&mut session, &options) {
        Ok(report) => report,
        Err(error) => Report {
            schema: SCHEMA,
            profile: PROFILE,
            trust: TRUST,
            query: QUERY,
            rows: ROWS.to_vec(),
            negative_control: options.negative_control,
            toolchain: None,
            sqlite_version: None,
            sqlite: None,
            generated_rust: String::new(),
            generated_rust_blake3: String::new(),
            generated_compile: None,
            generated_execution: None,
            sqlite_rows: String::new(),
            rust_rows: String::new(),
            rows_match: false,
            outcome: Outcome::from_error(&error),
            detail: Some(super::sentence(format!(
                "The SQL-to-Rust check failed: {error:#}"
            ))),
            passed: false,
        },
    };
    session.finish(&report, report.passed)
}

fn execute(session: &mut Session, options: &Options) -> Result<Report> {
    let toolchain = Toolchain::resolve(session, &options.common.toolchain)?;
    let database = session.root.join("sql-rust.db");
    let sql = sql();
    let mut query = Command::new("sqlite3");
    query
        .args(["-separator", "|", "-batch"])
        .arg(&database)
        .arg(&sql);
    let sqlite = session.run("sql-rust-sqlite", &mut query)?;
    let mut version_command = Command::new("sqlite3");
    version_command.arg("--version");
    let version = session.run("sql-rust-sqlite-version", &mut version_command)?;
    let sqlite_version = version.stdout.lines().next().map(str::to_owned);
    let sqlite_rows = sqlite.stdout.clone();

    let generated_rust = generate(options.negative_control);
    let generated_rust_blake3 = blake3::hash(generated_rust.as_bytes()).to_hex().to_string();
    let source = session.root.join("generated/main.rs");
    fs::create_dir_all(source.parent().context("Generated source has no parent")?)?;
    fs::write(&source, &generated_rust)
        .with_context(|| format!("Write the generated Rust at {}", source.display()))?;
    let binary: PathBuf = session.root.join("generated/sql-rust");
    let mut compile = toolchain.rustc_command();
    compile
        .args(["--edition", "2021", "-o"])
        .arg(&binary)
        .arg(&source);
    let compiled = session.run("sql-rust-compile", &mut compile)?;
    let execution = if compiled.status == ProcessStatus::Success {
        let mut command = Command::new(&binary);
        Some(session.run("sql-rust-run", &mut command)?)
    } else {
        None
    };
    let rust_rows = execution
        .as_ref()
        .map(|output| output.stdout.clone())
        .unwrap_or_default();
    let runtime_ok = compiled.status == ProcessStatus::Success
        && execution
            .as_ref()
            .is_some_and(|output| output.status == ProcessStatus::Success);
    let rows_match = runtime_ok && sqlite_rows == rust_rows;
    let expected = !options.negative_control;
    let passed = sqlite.status == ProcessStatus::Success && runtime_ok && rows_match == expected;
    let outcome = if passed {
        Outcome::Pass
    } else if compiled.status != ProcessStatus::Success {
        Outcome::from_process(&compiled)
    } else if sqlite.status != ProcessStatus::Success {
        Outcome::from_process(&sqlite)
    } else if let Some(execution) = &execution
        && execution.status != ProcessStatus::Success
    {
        Outcome::from_process(execution)
    } else {
        Outcome::Unverified
    };
    let detail = if passed && options.negative_control {
        "The negative control dropped the predicate, and the rows differ.".to_owned()
    } else if passed {
        "The SQLite rows and the generated Rust rows match.".to_owned()
    } else {
        format!(
            "The SQLite rows and the generated Rust rows differ. SQLite: {:?}. Rust: {:?}.",
            sqlite_rows, rust_rows
        )
    };
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        trust: TRUST,
        query: QUERY,
        rows: ROWS.to_vec(),
        negative_control: options.negative_control,
        toolchain: Some(toolchain),
        sqlite_version,
        sqlite: Some(sqlite),
        generated_rust,
        generated_rust_blake3,
        generated_compile: Some(compiled),
        generated_execution: execution,
        sqlite_rows,
        rust_rows,
        rows_match,
        outcome,
        detail: Some(detail),
        passed,
    })
}

fn sql() -> String {
    let mut sql = format!("CREATE TABLE {TABLE}(id INTEGER, value INTEGER);\n");
    for (id, value) in ROWS {
        sql.push_str(&format!("INSERT INTO {TABLE} VALUES ({id}, {value});\n"));
    }
    sql.push_str(QUERY);
    sql.push(';');
    sql
}

fn generate(negative_control: bool) -> String {
    let rows = format!("{ROWS:?}");
    let predicate = if negative_control {
        "true"
    } else {
        "value >= 3"
    };
    format!(
        "fn main() {{\n    let rows: Vec<(i64, i64)> = vec!{rows};\n    let mut out = Vec::new();\n    for (id, value) in rows {{\n        if {predicate} {{\n            out.push((id, value));\n        }}\n    }}\n    out.sort_by_key(|row| row.0);\n    for (id, value) in out {{\n        println!(\"{{id}}|{{value}}\");\n    }}\n}}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_normal_generator_filters_and_sorts() {
        let code = generate(false);
        assert!(code.contains("value >= 3"));
        assert!(code.contains("sort_by_key"));
        assert!(!code.contains("if true"));
    }

    #[test]
    fn the_control_generator_drops_the_filter() {
        let code = generate(true);
        assert!(code.contains("if true"));
        assert_ne!(code, generate(false));
    }

    #[test]
    fn the_sqlite_oracle_uses_the_fixed_query() {
        let sql = sql();
        assert!(sql.contains("CREATE TABLE items"));
        assert!(sql.contains(QUERY));
        assert_eq!(ROWS.len(), 4);
    }
}
