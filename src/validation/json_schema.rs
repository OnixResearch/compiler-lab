use super::{CommonOptions, Outcome, Session, Toolchain};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::Result;
use clap::Args;
use serde::Serialize;
use std::{fs, path::PathBuf, process::Command};
use typify::{TypeSpace, TypeSpaceSettings};

const SCHEMA: u32 = 1;
const PROFILE: &str = "json-schema-v1";
const TRUST: &str = concat!(
    "The lab generated Rust with typify and checked instances with the independent jsonschema crate. ",
    "The schema, generator, and oracle stay trusted. ",
    "A passing case does not establish full JSON Schema compliance."
);
const JSON_SCHEMA: &str = r#"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "Record",
  "type": "object",
  "properties": {
    "a": {"type": "integer", "minimum": 3},
    "b": {"type": "string"}
  },
  "required": ["a"],
  "additionalProperties": false
}"#;
const CASES: [(&str, &str, &str); 5] = [
    ("valid", r#"{"a":4,"b":"x"}"#, "valid"),
    ("below-minimum", r#"{"a":2}"#, "known-mismatch"),
    ("additional", r#"{"a":4,"c":1}"#, "invalid"),
    ("type", r#"{"a":"x"}"#, "invalid"),
    ("required", r#"{}"#, "invalid"),
];
const GENERATED_MANIFEST: &str = r#"[package]
name = "generated"
version = "0.0.0"
edition = "2021"

[dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"
"#;

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
}

#[derive(Debug, Serialize)]
struct CaseReport {
    label: &'static str,
    instance: serde_json::Value,
    oracle_valid: bool,
    generated_accepted: bool,
    generated_output: String,
    round_trip: Option<bool>,
    expected: &'static str,
    agreement: bool,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    trust: &'static str,
    schema_json: serde_json::Value,
    root_name: String,
    generator: String,
    oracle: String,
    toolchain: Option<Toolchain>,
    cargo_build: Option<ProcessOutput>,
    generated_rust: String,
    generated_rust_blake3: String,
    cases: Vec<CaseReport>,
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
            schema_json: serde_json::Value::Null,
            root_name: String::new(),
            generator: "typify 0.10.1".to_owned(),
            oracle: "jsonschema 0.33".to_owned(),
            toolchain: None,
            cargo_build: None,
            generated_rust: String::new(),
            generated_rust_blake3: String::new(),
            cases: Vec::new(),
            outcome: Outcome::from_error(&error),
            detail: Some(super::sentence(format!(
                "The JSON Schema check failed: {error:#}"
            ))),
            passed: false,
        },
    };
    session.finish(&report, report.passed)
}

fn execute(session: &mut Session, options: &Options) -> Result<Report> {
    let schema_json: serde_json::Value = serde_json::from_str(JSON_SCHEMA)?;
    let toolchain = Toolchain::resolve(session, &options.common.toolchain)?;
    let (root_name, generated_rust) = generate(&schema_json)?;
    let generated_rust_blake3 = blake3::hash(generated_rust.as_bytes())
        .to_hex()
        .to_string();
    let project = session.root.join("generated");
    fs::create_dir_all(project.join("src"))?;
    fs::write(project.join("Cargo.toml"), GENERATED_MANIFEST)?;
    fs::write(project.join("src/main.rs"), &generated_rust)?;
    let mut build = toolchain.cargo_command();
    build.current_dir(&project).args(["build", "--quiet"]);
    let build_output = session.run("json-schema-cargo", &mut build)?;
    let compiled = build_output.status == ProcessStatus::Success;
    let binary: PathBuf = project.join("target/debug/generated");
    let validator = jsonschema::validator_for(&schema_json)?;
    let mut cases = Vec::new();
    if compiled {
        for (label, instance_text, expected) in CASES {
            let instance: serde_json::Value = serde_json::from_str(instance_text)?;
            let oracle_valid = validator.is_valid(&instance);
            let mut command = Command::new(&binary);
            command.arg(instance_text);
            let output = session.run(&format!("json-schema-{label}"), &mut command)?;
            let generated_accepted = output.status == ProcessStatus::Success;
            let generated_output = output.stdout.trim().to_owned();
            let round_trip = if generated_accepted {
                let parsed: serde_json::Value =
                    serde_json::from_str(&generated_output).unwrap_or(serde_json::Value::Null);
                Some(parsed == instance)
            } else {
                None
            };
            let agreement = match expected {
                "valid" => oracle_valid && generated_accepted && round_trip == Some(true),
                "known-mismatch" => !oracle_valid && generated_accepted,
                _ => !oracle_valid && !generated_accepted,
            };
            cases.push(CaseReport {
                label,
                instance,
                oracle_valid,
                generated_accepted,
                generated_output,
                round_trip,
                expected,
                agreement,
            });
        }
    }
    let passed = compiled && cases.iter().all(|case| case.agreement);
    let outcome = if passed {
        Outcome::Pass
    } else if !compiled {
        Outcome::from_process(&build_output)
    } else {
        Outcome::Unverified
    };
    let detail = if passed {
        "The generated Rust matched the oracle on the valid and invalid instances. The below-minimum instance is the expected typify numeric-bound mismatch.".to_owned()
    } else {
        "The generated Rust did not match the recorded oracle expectations.".to_owned()
    };
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        trust: TRUST,
        schema_json,
        root_name,
        generator: "typify 0.10.1".to_owned(),
        oracle: "jsonschema 0.33".to_owned(),
        toolchain: Some(toolchain),
        cargo_build: Some(build_output),
        generated_rust,
        generated_rust_blake3,
        cases,
        outcome,
        detail: Some(detail),
        passed,
    })
}

fn generate(schema_json: &serde_json::Value) -> Result<(String, String)> {
    let schema: schemars::schema::RootSchema = serde_json::from_value(schema_json.clone())?;
    let mut space = TypeSpace::new(&TypeSpaceSettings::default());
    space.add_root_schema(schema)?;
    let root_name = "Record".to_owned();
    let mut code = space.to_stream()?.to_string();
    code.push_str(&format!(
        "\nfn main() {{\n    let input = std::env::args().nth(1).expect(\"instance\");\n    match serde_json::from_str::<{root_name}>(&input) {{\n        Ok(value) => println!(\"{{}}\", serde_json::to_string(&value).expect(\"serialize\")),\n        Err(_) => std::process::exit(2),\n    }}\n}}\n"
    ));
    Ok((root_name, code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corpus_covers_a_valid_bound_and_three_invalid_cases() {
        assert_eq!(CASES.len(), 5);
        assert_eq!(CASES[0].2, "valid");
        assert_eq!(CASES[1].2, "known-mismatch");
        assert!(CASES[1].1.contains("\"a\":2"));
        assert!(CASES.iter().filter(|case| case.2 == "invalid").count() == 3);
    }

    #[test]
    fn the_schema_has_the_bound_and_closed_object() {
        assert!(JSON_SCHEMA.contains("\"minimum\": 3"));
        assert!(JSON_SCHEMA.contains("\"additionalProperties\": false"));
        assert!(JSON_SCHEMA.contains("\"required\": [\"a\"]"));
    }
}
