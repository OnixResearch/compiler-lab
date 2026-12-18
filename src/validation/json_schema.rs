use super::{CommonOptions, Outcome, Session, Toolchain};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::Serialize;
use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};
use typify::{CrateVers, TypeSpace, TypeSpaceSettings};

const SCHEMA: u32 = 1;
const PROFILE: &str = "json-schema-v1";
const LOCKFILE: &str = include_str!("../../Cargo.lock");
const ALLOWED_EXTERNAL_CRATES: [(&str, &str); 1] = [("std", "1.0.0")];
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
const STATUS_SCHEMA: &str = r#"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "StatusRecord",
  "type": "object",
  "properties": {
    "status": {"enum": ["ready", "busy"]},
    "code": {"const": 7},
    "note": {"type": ["string", "null"]}
  },
  "required": ["status", "code", "note"],
  "additionalProperties": false
}"#;
const TREE_SCHEMA: &str = r##"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "Tree",
  "type": "object",
  "properties": {
    "value": {"type": "integer"},
    "children": {"type": "array", "items": {"$ref": "#"}}
  },
  "required": ["value", "children"],
  "additionalProperties": false
}"##;
const KEYWORD_SCHEMA: &str = r#"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "KeywordRecord",
  "type": "object",
  "properties": {
    "type": {"type": "string"},
    "match": {"type": "integer"},
    "foo-bar": {"type": "string"}
  },
  "required": ["type", "match", "foo-bar"],
  "additionalProperties": false
}"#;
const COLLISION_SCHEMA: &str = r#"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "CollisionRecord",
  "type": "object",
  "properties": {
    "foo-bar": {"type": "string"},
    "foo_bar": {"type": "string"}
  },
  "required": ["foo-bar", "foo_bar"],
  "additionalProperties": false
}"#;
const CHOICE_SCHEMA: &str = r#"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "ChoiceRecord",
  "type": "object",
  "properties": {
    "value": {"oneOf": [{"type": "integer"}, {"type": "number", "minimum": 0}]}
  },
  "required": ["value"],
  "additionalProperties": false
}"#;
const ANY_SCHEMA: &str = r#"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "AnyRecord",
  "type": "object",
  "properties": {
    "value": {"anyOf": [{"type": "integer"}, {"type": "number", "minimum": 0}]}
  },
  "required": ["value"],
  "additionalProperties": false
}"#;
const DEFAULT_SCHEMA: &str = r#"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "DefaultRecord",
  "type": "object",
  "properties": {
    "name": {"type": "string"},
    "count": {"type": "integer", "default": 3}
  },
  "required": ["name"],
  "additionalProperties": false
}"#;
const ABSENT_SCHEMA: &str = r#"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "AbsentRecord",
  "type": "object",
  "properties": {
    "note": {"type": ["string", "null"]}
  },
  "required": [],
  "additionalProperties": false
}"#;
const EXTERNAL_SCHEMA: &str = r##"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "ExternalRecord",
  "type": "object",
  "properties": {
    "path": {"$ref": "#/$defs/Path"}
  },
  "required": ["path"],
  "additionalProperties": false,
  "$defs": {
    "Path": {
      "type": "string",
      "x-rust-type": {
        "crate": "std",
        "version": "1.0.0",
        "path": "std::path::PathBuf"
      }
    }
  }
}"##;
const DENIED_SCHEMA: &str = r#"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "DeniedRecord",
  "type": "object",
  "properties": {
    "value": {
      "type": "string",
      "x-rust-type": {
        "crate": "serde_json",
        "version": "1.0.0",
        "path": "serde_json::Value"
      }
    }
  },
  "required": ["value"],
  "additionalProperties": false
}"#;
const FALSE_SCHEMA: &str = "false";
const RECORD_CASES: [CaseSpec; 5] = [
    CaseSpec {
        label: "valid",
        instance: r#"{"a":4,"b":"x"}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "below-minimum",
        instance: r#"{"a":2}"#,
        expected: "known-mismatch",
    },
    CaseSpec {
        label: "additional",
        instance: r#"{"a":4,"c":1}"#,
        expected: "invalid",
    },
    CaseSpec {
        label: "type",
        instance: r#"{"a":"x"}"#,
        expected: "invalid",
    },
    CaseSpec {
        label: "required",
        instance: r#"{}"#,
        expected: "invalid",
    },
];
const STATUS_CASES: [CaseSpec; 4] = [
    CaseSpec {
        label: "valid",
        instance: r#"{"status":"ready","code":7,"note":null}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "enum",
        instance: r#"{"status":"idle","code":7,"note":"x"}"#,
        expected: "invalid",
    },
    CaseSpec {
        label: "const",
        instance: r#"{"status":"ready","code":8,"note":"x"}"#,
        expected: "known-mismatch",
    },
    CaseSpec {
        label: "nullable",
        instance: r#"{"status":"ready","code":7,"note":5}"#,
        expected: "invalid",
    },
];
const TREE_CASES: [CaseSpec; 3] = [
    CaseSpec {
        label: "valid",
        instance: r#"{"value":1,"children":[{"value":2,"children":[]}]}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "bad-child",
        instance: r#"{"value":1,"children":[{"value":"x","children":[]}]}"#,
        expected: "invalid",
    },
    CaseSpec {
        label: "missing-child",
        instance: r#"{"value":1}"#,
        expected: "invalid",
    },
];
const KEYWORD_CASES: [CaseSpec; 3] = [
    CaseSpec {
        label: "valid",
        instance: r#"{"type":"x","match":1,"foo-bar":"a"}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "missing",
        instance: r#"{"type":"x","match":1}"#,
        expected: "invalid",
    },
    CaseSpec {
        label: "type",
        instance: r#"{"type":"x","match":"1","foo-bar":"a"}"#,
        expected: "invalid",
    },
];
const CHOICE_CASES: [CaseSpec; 4] = [
    CaseSpec {
        label: "positive-number",
        instance: r#"{"value":3.5}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "integer-overlap",
        instance: r#"{"value":3}"#,
        expected: "known-mismatch",
    },
    CaseSpec {
        label: "negative-integer",
        instance: r#"{"value":-1}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "string",
        instance: r#"{"value":"x"}"#,
        expected: "invalid",
    },
];
const ANY_CASES: [CaseSpec; 4] = [
    CaseSpec {
        label: "integer",
        instance: r#"{"value":3}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "positive-number",
        instance: r#"{"value":3.5}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "negative-integer",
        instance: r#"{"value":-1}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "string",
        instance: r#"{"value":"x"}"#,
        expected: "invalid",
    },
];
const DEFAULT_CASES: [CaseSpec; 3] = [
    CaseSpec {
        label: "present",
        instance: r#"{"name":"x","count":4}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "absent",
        instance: r#"{"name":"x"}"#,
        expected: "known-roundtrip-mismatch",
    },
    CaseSpec {
        label: "wrong-type",
        instance: r#"{"name":"x","count":"4"}"#,
        expected: "invalid",
    },
];
const ABSENT_CASES: [CaseSpec; 4] = [
    CaseSpec {
        label: "null",
        instance: r#"{"note":null}"#,
        expected: "known-roundtrip-mismatch",
    },
    CaseSpec {
        label: "absent",
        instance: r#"{}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "present",
        instance: r#"{"note":"x"}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "number",
        instance: r#"{"note":5}"#,
        expected: "invalid",
    },
];
const EXTERNAL_CASES: [CaseSpec; 2] = [
    CaseSpec {
        label: "valid",
        instance: r#"{"path":"/tmp/x"}"#,
        expected: "valid",
    },
    CaseSpec {
        label: "wrong-type",
        instance: r#"{"path":5}"#,
        expected: "invalid",
    },
];
const FIXTURES: [FixtureSpec; 13] = [
    FixtureSpec {
        name: "record",
        schema: JSON_SCHEMA,
        cases: &RECORD_CASES,
        expectation: Expectation::Agreement,
    },
    FixtureSpec {
        name: "status",
        schema: STATUS_SCHEMA,
        cases: &STATUS_CASES,
        expectation: Expectation::Agreement,
    },
    FixtureSpec {
        name: "tree",
        schema: TREE_SCHEMA,
        cases: &TREE_CASES,
        expectation: Expectation::Agreement,
    },
    FixtureSpec {
        name: "keywords",
        schema: KEYWORD_SCHEMA,
        cases: &KEYWORD_CASES,
        expectation: Expectation::Agreement,
    },
    FixtureSpec {
        name: "choice",
        schema: CHOICE_SCHEMA,
        cases: &CHOICE_CASES,
        expectation: Expectation::Agreement,
    },
    FixtureSpec {
        name: "any",
        schema: ANY_SCHEMA,
        cases: &ANY_CASES,
        expectation: Expectation::Agreement,
    },
    FixtureSpec {
        name: "default",
        schema: DEFAULT_SCHEMA,
        cases: &DEFAULT_CASES,
        expectation: Expectation::Agreement,
    },
    FixtureSpec {
        name: "absent",
        schema: ABSENT_SCHEMA,
        cases: &ABSENT_CASES,
        expectation: Expectation::Agreement,
    },
    FixtureSpec {
        name: "external",
        schema: EXTERNAL_SCHEMA,
        cases: &EXTERNAL_CASES,
        expectation: Expectation::Agreement,
    },
    FixtureSpec {
        name: "external-denied",
        schema: DENIED_SCHEMA,
        cases: &[],
        expectation: Expectation::GenerationRejected,
    },
    FixtureSpec {
        name: "collision",
        schema: COLLISION_SCHEMA,
        cases: &[],
        expectation: Expectation::GenerationRejected,
    },
    FixtureSpec {
        name: "false",
        schema: FALSE_SCHEMA,
        cases: &[],
        expectation: Expectation::GenerationRejected,
    },
    FixtureSpec {
        name: "compile-control",
        schema: JSON_SCHEMA,
        cases: &[],
        expectation: Expectation::CompileFailure,
    },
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

struct CaseSpec {
    label: &'static str,
    instance: &'static str,
    expected: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expectation {
    Agreement,
    GenerationRejected,
    CompileFailure,
}

struct FixtureSpec {
    name: &'static str,
    schema: &'static str,
    cases: &'static [CaseSpec],
    expectation: Expectation,
}

#[derive(Debug, Serialize, Clone)]
struct CaseReport {
    label: &'static str,
    instance: Value,
    oracle_valid: bool,
    generated_accepted: bool,
    generated_output: String,
    round_trip: Option<bool>,
    expected: &'static str,
    agreement: bool,
}

#[derive(Debug, Serialize, Clone)]
struct FixtureReport {
    name: &'static str,
    expectation: &'static str,
    schema_json: Value,
    root_name: Option<String>,
    generated_rust: Option<String>,
    generated_rust_blake3: Option<String>,
    generation_error: Option<String>,
    compiled: bool,
    cargo_build: Option<ProcessOutput>,
    cases: Vec<CaseReport>,
    passed: bool,
}

#[derive(Debug, Serialize, Clone)]
struct PackagePin {
    name: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checksum: Option<String>,
}

struct LockIdentity {
    generator: String,
    oracle: String,
    generator_pin: PackagePin,
    oracle_pin: PackagePin,
    lockfile_blake3: String,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    trust: &'static str,
    schema_json: Value,
    root_name: String,
    generator: String,
    oracle: String,
    generator_pin: PackagePin,
    oracle_pin: PackagePin,
    lockfile_blake3: String,
    toolchain: Option<Toolchain>,
    cargo_build: Option<ProcessOutput>,
    generated_rust: String,
    generated_rust_blake3: String,
    cases: Vec<CaseReport>,
    fixtures: Vec<FixtureReport>,
    outcome: Outcome,
    detail: Option<String>,
    passed: bool,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let lock = lock_identity();
    let report = match execute(&mut session, &options, &lock) {
        Ok(report) => report,
        Err(error) => Report {
            schema: SCHEMA,
            profile: PROFILE,
            trust: TRUST,
            schema_json: Value::Null,
            root_name: String::new(),
            generator: lock.generator.clone(),
            oracle: lock.oracle.clone(),
            generator_pin: lock.generator_pin.clone(),
            oracle_pin: lock.oracle_pin.clone(),
            lockfile_blake3: lock.lockfile_blake3.clone(),
            toolchain: None,
            cargo_build: None,
            generated_rust: String::new(),
            generated_rust_blake3: String::new(),
            cases: Vec::new(),
            fixtures: Vec::new(),
            outcome: Outcome::from_error(&error),
            detail: Some(super::sentence(format!(
                "The JSON Schema check failed: {error:#}"
            ))),
            passed: false,
        },
    };
    session.finish(&report, report.passed)
}

fn execute(session: &mut Session, options: &Options, lock: &LockIdentity) -> Result<Report> {
    ensure!(
        lock.generator_pin.version.is_some(),
        "Cargo.lock does not pin typify"
    );
    ensure!(
        lock.oracle_pin.version.is_some(),
        "Cargo.lock does not pin jsonschema"
    );
    let toolchain = Toolchain::resolve(session, &options.common.toolchain)?;
    let mut fixtures = Vec::new();
    for fixture in &FIXTURES {
        let schema_json: Value = serde_json::from_str(fixture.schema)
            .with_context(|| format!("Cannot parse the {} schema", fixture.name))?;
        let generated = root_name(&schema_json)
            .and_then(|root_name| generate(&schema_json, &root_name).map(|code| (root_name, code)));
        let (root_name, generated_rust, generation_error) = match generated {
            Ok((root_name, generated_rust)) => (Some(root_name), Some(generated_rust), None),
            Err(error) => (
                None,
                None,
                Some(super::sentence(format!(
                    "The {} schema did not generate Rust: {error:#}",
                    fixture.name
                ))),
            ),
        };
        if fixture.expectation == Expectation::GenerationRejected {
            let rejected = generation_error.is_some();
            fixtures.push(FixtureReport {
                name: fixture.name,
                expectation: "generation-rejection",
                schema_json,
                root_name,
                generated_rust,
                generated_rust_blake3: None,
                generation_error,
                compiled: false,
                cargo_build: None,
                cases: Vec::new(),
                passed: rejected,
            });
            continue;
        }
        let generated_rust = generated_rust.with_context(|| {
            format!(
                "The {} schema needs generated Rust: {}",
                fixture.name,
                generation_error.as_deref().unwrap_or("unknown cause")
            )
        })?;
        let generated_rust_blake3 = blake3::hash(generated_rust.as_bytes()).to_hex().to_string();
        let mut code = generated_rust.clone();
        if fixture.expectation == Expectation::CompileFailure {
            code.push_str("\nfn planted_control() -> u8 {\n    \"not a u8\"\n}\n");
        }
        let project = session.root.join(format!("generated-{}", fixture.name));
        fs::create_dir_all(project.join("src"))?;
        fs::write(project.join("Cargo.toml"), GENERATED_MANIFEST)?;
        fs::write(project.join("src/main.rs"), &code)?;
        let mut build = toolchain.cargo_command();
        build.current_dir(&project).args(["build", "--quiet"]);
        let build_output =
            session.run(&format!("json-schema-{}-cargo", fixture.name), &mut build)?;
        let compiled = build_output.status == ProcessStatus::Success;
        if fixture.expectation == Expectation::CompileFailure {
            fixtures.push(FixtureReport {
                name: fixture.name,
                expectation: "compile-failure",
                schema_json,
                root_name,
                generated_rust: Some(generated_rust),
                generated_rust_blake3: Some(generated_rust_blake3),
                generation_error: None,
                compiled,
                cargo_build: Some(build_output),
                cases: Vec::new(),
                passed: !compiled,
            });
            continue;
        }
        let binary: PathBuf = project.join("target/debug/generated");
        let validator = jsonschema::validator_for(&schema_json)?;
        let mut cases = Vec::new();
        if compiled {
            for case in fixture.cases {
                let instance: Value = serde_json::from_str(case.instance)
                    .with_context(|| format!("Cannot parse the {} instance", case.label))?;
                let oracle_valid = validator.is_valid(&instance);
                let mut command = Command::new(&binary);
                command.arg(case.instance);
                let output = session.run(
                    &format!("json-schema-{}-{}", fixture.name, case.label),
                    &mut command,
                )?;
                let generated_accepted = output.status == ProcessStatus::Success;
                let generated_output = output.stdout.trim().to_owned();
                let round_trip = if generated_accepted {
                    let parsed: Value =
                        serde_json::from_str(&generated_output).unwrap_or(Value::Null);
                    Some(parsed == instance)
                } else {
                    None
                };
                let agreement = match case.expected {
                    "valid" => oracle_valid && generated_accepted && round_trip == Some(true),
                    "known-mismatch" => !oracle_valid && generated_accepted,
                    "known-roundtrip-mismatch" => {
                        oracle_valid && generated_accepted && round_trip == Some(false)
                    }
                    _ => !oracle_valid && !generated_accepted,
                };
                cases.push(CaseReport {
                    label: case.label,
                    instance,
                    oracle_valid,
                    generated_accepted,
                    generated_output,
                    round_trip,
                    expected: case.expected,
                    agreement,
                });
            }
        }
        let passed = compiled && cases.iter().all(|case| case.agreement);
        fixtures.push(FixtureReport {
            name: fixture.name,
            expectation: "agreement",
            schema_json,
            root_name,
            generated_rust: Some(generated_rust),
            generated_rust_blake3: Some(generated_rust_blake3),
            generation_error: None,
            compiled,
            cargo_build: Some(build_output),
            cases,
            passed,
        });
    }
    let record = fixtures
        .first()
        .context("The JSON Schema corpus is empty")?;
    let passed = fixtures.iter().all(|fixture| fixture.passed);
    let outcome = if passed {
        Outcome::Pass
    } else {
        match fixtures.iter().find(|fixture| !fixture.passed) {
            Some(fixture) if !fixture.compiled => fixture
                .cargo_build
                .as_ref()
                .map(Outcome::from_process)
                .unwrap_or(Outcome::Unverified),
            _ => Outcome::Unverified,
        }
    };
    let total_cases: usize = fixtures.iter().map(|fixture| fixture.cases.len()).sum();
    let detail = if passed {
        format!(
            "The generated Rust matched the oracle on {total_cases} instances across nine generated schemas. The collision, false-schema, external-denied, and compile-failure controls behaved as declared."
        )
    } else {
        "The generated Rust did not match the declared fixture expectations.".to_owned()
    };
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        trust: TRUST,
        schema_json: record.schema_json.clone(),
        root_name: record.root_name.clone().unwrap_or_default(),
        generator: lock.generator.clone(),
        oracle: lock.oracle.clone(),
        generator_pin: lock.generator_pin.clone(),
        oracle_pin: lock.oracle_pin.clone(),
        lockfile_blake3: lock.lockfile_blake3.clone(),
        toolchain: Some(toolchain),
        cargo_build: record.cargo_build.clone(),
        generated_rust: record.generated_rust.clone().unwrap_or_default(),
        generated_rust_blake3: record.generated_rust_blake3.clone().unwrap_or_default(),
        cases: record.cases.clone(),
        fixtures,
        outcome,
        detail: Some(detail),
        passed,
    })
}

fn root_name(schema_json: &Value) -> Result<String> {
    schema_json
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .context("The JSON Schema needs a title for the generated root name")
}

fn generate(schema_json: &Value, root_name: &str) -> Result<String> {
    check_external_crates(schema_json)?;
    let schema: schemars::schema::RootSchema = serde_json::from_value(schema_json.clone())?;
    let mut settings = TypeSpaceSettings::default();
    for (name, version) in ALLOWED_EXTERNAL_CRATES {
        let version = CrateVers::parse(version)
            .with_context(|| format!("Cannot parse the pinned {name} version {version}"))?;
        settings.with_crate(name, version, None);
    }
    let mut space = TypeSpace::new(&settings);
    space.add_root_schema(schema)?;
    let mut code = space.to_stream()?.to_string();
    code.push_str(&format!(
        "\nfn main() {{\n    let input = std::env::args().nth(1).expect(\"instance\");\n    match serde_json::from_str::<{root_name}>(&input) {{\n        Ok(value) => println!(\"{{}}\", serde_json::to_string(&value).expect(\"serialize\")),\n        Err(_) => std::process::exit(2),\n    }}\n}}\n"
    ));
    Ok(code)
}

fn check_external_crates(schema_json: &Value) -> Result<()> {
    let mut crates = Vec::new();
    collect_external_crates(schema_json, &mut crates);
    for name in crates {
        ensure!(
            ALLOWED_EXTERNAL_CRATES
                .iter()
                .any(|(allowed, _)| *allowed == name),
            "The x-rust-type crate {name} is not in the allowlist"
        );
    }
    Ok(())
}

fn collect_external_crates(value: &Value, crates: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(extension) = map.get("x-rust-type").and_then(Value::as_object)
                && let Some(name) = extension.get("crate").and_then(Value::as_str)
            {
                crates.push(name.to_owned());
            }
            for child in map.values() {
                collect_external_crates(child, crates);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_external_crates(item, crates);
            }
        }
        _ => {}
    }
}

fn lock_identity() -> LockIdentity {
    let lock: Option<toml::Value> = toml::from_str(LOCKFILE).ok();
    let generator_pin = package_pin(lock.as_ref(), "typify");
    let oracle_pin = package_pin(lock.as_ref(), "jsonschema");
    LockIdentity {
        generator: pin_label(&generator_pin),
        oracle: pin_label(&oracle_pin),
        generator_pin,
        oracle_pin,
        lockfile_blake3: blake3::hash(LOCKFILE.as_bytes()).to_hex().to_string(),
    }
}

fn pin_label(pin: &PackagePin) -> String {
    match &pin.version {
        Some(version) => format!("{} {version}", pin.name),
        None => format!("{} unpinned", pin.name),
    }
}

fn package_pin(lock: Option<&toml::Value>, name: &'static str) -> PackagePin {
    let package = lock
        .and_then(|lock| lock.get("package"))
        .and_then(toml::Value::as_array)
        .and_then(|packages| {
            packages
                .iter()
                .find(|package| package.get("name").and_then(toml::Value::as_str) == Some(name))
        });
    PackagePin {
        name,
        version: package
            .and_then(|package| package.get("version"))
            .and_then(toml::Value::as_str)
            .map(str::to_owned),
        source: package
            .and_then(|package| package.get("source"))
            .and_then(toml::Value::as_str)
            .map(str::to_owned),
        checksum: package
            .and_then(|package| package.get("checksum"))
            .and_then(toml::Value::as_str)
            .map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corpus_covers_nine_schemas_and_four_controls() {
        assert_eq!(FIXTURES.len(), 13);
        assert_eq!(FIXTURES[0].cases.len(), 5);
        assert_eq!(FIXTURES[1].cases.len(), 4);
        assert_eq!(FIXTURES[2].cases.len(), 3);
        assert_eq!(FIXTURES[3].cases.len(), 3);
        assert_eq!(FIXTURES[4].cases.len(), 4);
        assert_eq!(FIXTURES[5].cases.len(), 4);
        assert_eq!(FIXTURES[6].cases.len(), 3);
        assert_eq!(FIXTURES[7].cases.len(), 4);
        assert_eq!(FIXTURES[8].cases.len(), 2);
        assert_eq!(FIXTURES[9].expectation, Expectation::GenerationRejected);
        assert_eq!(FIXTURES[10].expectation, Expectation::GenerationRejected);
        assert_eq!(FIXTURES[11].expectation, Expectation::GenerationRejected);
        assert_eq!(FIXTURES[12].expectation, Expectation::CompileFailure);
        assert_eq!(FIXTURES[0].cases[1].expected, "known-mismatch");
        assert!(FIXTURES[0].cases[1].instance.contains("\"a\":2"));
        assert_eq!(FIXTURES[6].cases[1].expected, "known-roundtrip-mismatch");
        assert_eq!(FIXTURES[7].cases[0].expected, "known-roundtrip-mismatch");
    }

    #[test]
    fn the_schemas_cover_bounds_recursion_keywords_and_rejection() {
        assert!(JSON_SCHEMA.contains("\"minimum\": 3"));
        assert!(JSON_SCHEMA.contains("\"additionalProperties\": false"));
        assert!(TREE_SCHEMA.contains("\"$ref\": \"#\""));
        assert!(KEYWORD_SCHEMA.contains("\"type\""));
        assert!(KEYWORD_SCHEMA.contains("\"foo-bar\""));
        assert!(!KEYWORD_SCHEMA.contains("\"foo_bar\""));
        assert!(COLLISION_SCHEMA.contains("\"foo-bar\""));
        assert!(COLLISION_SCHEMA.contains("\"foo_bar\""));
        assert!(CHOICE_SCHEMA.contains("\"oneOf\""));
        assert!(ANY_SCHEMA.contains("\"anyOf\""));
        assert!(DEFAULT_SCHEMA.contains("\"default\": 3"));
        assert!(ABSENT_SCHEMA.contains("\"null\""));
        assert!(EXTERNAL_SCHEMA.contains("\"x-rust-type\""));
        assert!(EXTERNAL_SCHEMA.contains("\"std::path::PathBuf\""));
        assert!(DENIED_SCHEMA.contains("\"serde_json\""));
        assert!(STATUS_SCHEMA.contains("\"enum\""));
        assert!(STATUS_SCHEMA.contains("\"const\""));
        assert!(STATUS_SCHEMA.contains("\"null\""));
        assert_eq!(FALSE_SCHEMA, "false");
    }

    #[test]
    fn the_external_allowlist_accepts_std_and_rejects_other_crates() {
        let allowed: Value = serde_json::from_str(EXTERNAL_SCHEMA).unwrap();
        assert!(check_external_crates(&allowed).is_ok());
        let denied: Value = serde_json::from_str(DENIED_SCHEMA).unwrap();
        assert!(check_external_crates(&denied).is_err());
    }

    #[test]
    fn the_lockfile_pins_the_generator_and_oracle() {
        let lock = lock_identity();
        assert_eq!(lock.generator_pin.version.as_deref(), Some("0.10.1"));
        assert_eq!(lock.oracle_pin.version.as_deref(), Some("0.33.0"));
        assert!(!lock.lockfile_blake3.is_empty());
    }
}
