//! Cross-check exact Wasm modules through wasm2c and native C execution.

use super::{CommonOptions, Outcome, Session, hash_file, process_passed};
use crate::case::Case;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Exact Case JSON to encode once and check through every route.
    #[arg(long, required_unless_present = "recheck")]
    pub case: Option<PathBuf>,
    /// Retained wasm2c output to replay without regenerating the module.
    #[arg(long)]
    pub recheck: Option<PathBuf>,
    /// Pinned wasm2c binary.
    #[arg(long, default_value = ".tools/wabt/build/wasm2c")]
    pub wasm2c: PathBuf,
    /// Pinned WABT root with the wasm2c runtime sources.
    #[arg(long, default_value = ".tools/wabt")]
    pub wabt_root: PathBuf,
    /// C compiler for the generated C.
    #[arg(long, default_value = "cc")]
    pub c_compiler: String,
    /// Comma-separated Wasm execution modes.
    #[arg(long, default_value = "cranelift,spacewasm")]
    pub engines: String,
}

#[derive(Debug, Serialize)]
struct Observation {
    route: String,
    values: Option<Vec<u64>>,
    matched: bool,
}

#[derive(Debug)]
struct Check {
    observations: Vec<Observation>,
    tools: serde_json::Value,
    artifacts: serde_json::Value,
    module_sha256: String,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    case: String,
    module_sha256: String,
    original_module_sha256: Option<String>,
    expected: Vec<u64>,
    observations: Vec<Observation>,
    tools: serde_json::Value,
    artifacts: serde_json::Value,
    detail: String,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write(
        "request.json",
        &serde_json::json!({
            "out": options.common.out,
            "case": options.case,
            "wasm2c": options.wasm2c,
            "wabt_root": options.wabt_root,
            "c_compiler": options.c_compiler,
            "engines": options.engines,
        }),
    )?;
    if let Some(retained) = &options.recheck {
        return replay(&mut session, retained, &options);
    }
    let case_path = options
        .case
        .as_ref()
        .context("Provide --case or --recheck")?;
    let case: Case = serde_json::from_slice(
        &fs::read(case_path).with_context(|| format!("Read the Case {}", case_path.display()))?,
    )
    .context("Decode the Case")?;
    let module = crate::wasm::encode(&case)?;
    let (wasm2c, wabt) = match validate_tools(&options) {
        Ok(tools) => tools,
        Err(error) => {
            session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "outcome": Outcome::Unavailable,
                    "detail": format!("{error:#}"),
                }),
                false,
            )?;
            return Ok(false);
        }
    };
    let work = session.root.join("case");
    fs::create_dir_all(&work)?;
    let case_file = work.join("case.json");
    fs::write(&case_file, serde_json::to_vec(&case)?)?;
    let expected = case.expected();
    let check = match check_module(
        &mut session,
        &work,
        &case,
        &module,
        &wasm2c,
        &wabt,
        &options.c_compiler,
        &options.engines,
    ) {
        Ok(check) => check,
        Err(error) => {
            session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "outcome": Outcome::Fail,
                    "detail": format!("{error:#}"),
                }),
                false,
            )?;
            return Ok(false);
        }
    };
    let passed = check
        .observations
        .iter()
        .all(|observation| observation.matched);
    let outcome = if passed { Outcome::Pass } else { Outcome::Fail };
    let relative = |path: &Path| {
        path.strip_prefix(&session.root)
            .map(|path| path.display().to_string())
            .unwrap_or_default()
    };
    let report = Report {
        schema: 1,
        outcome,
        case: relative(&session.root.join("case/case.json")),
        module_sha256: check.module_sha256.clone(),
        original_module_sha256: None,
        expected,
        observations: check.observations,
        tools: check.tools,
        artifacts: check.artifacts,
        detail: if passed {
            "Every Wasm and wasm2c route matched the Case reference".to_owned()
        } else {
            "At least one Wasm or wasm2c route differed from the Case reference".to_owned()
        },
    };
    session.write("wasm2c.json", &report)?;
    session.finish(
        &serde_json::json!({
            "schema": 1,
            "outcome": outcome,
            "wasm2c": "wasm2c.json",
            "observations": report.observations.len(),
        }),
        passed,
    )
}

fn validate_tools(options: &Options) -> Result<(PathBuf, PathBuf)> {
    let wasm2c = options
        .wasm2c
        .canonicalize()
        .with_context(|| format!("Resolve wasm2c {}", options.wasm2c.display()))?;
    let wabt = options
        .wabt_root
        .canonicalize()
        .with_context(|| format!("Resolve the WABT root {}", options.wabt_root.display()))?;
    let missing: Vec<String> = [
        (&wasm2c, "wasm2c"),
        (&wabt.join("wasm2c/wasm-rt-impl.c"), "wasm-rt-impl.c"),
        (
            &wabt.join("wasm2c/wasm-rt-mem-impl.c"),
            "wasm-rt-mem-impl.c",
        ),
        (&wabt.join("wasm2c/wasm-rt.h"), "wasm-rt.h"),
    ]
    .into_iter()
    .filter(|(path, _)| !path.is_file())
    .map(|(path, name)| format!("{name}: {}", path.display()))
    .collect();
    ensure!(
        missing.is_empty(),
        "Missing wasm2c inputs: {}",
        missing.join(", ")
    );
    Ok((wasm2c, wabt))
}

#[allow(clippy::too_many_arguments)]
fn check_module(
    session: &mut Session,
    work: &Path,
    case: &Case,
    module: &[u8],
    wasm2c: &Path,
    wabt: &Path,
    c_compiler: &str,
    engines_spec: &str,
) -> Result<Check> {
    let module_sha256 = blake3::hash(module).to_hex().to_string();
    let module_path = work.join("module.wasm");
    fs::write(&module_path, module)?;
    let wasm2c_version = tool_version(session, "wasm2c-version", wasm2c)?;
    let wasm2c_sha256 = hash_file(wasm2c)?;
    let runtime = wabt.join("wasm2c/wasm-rt-impl.c");
    let memory_runtime = wabt.join("wasm2c/wasm-rt-mem-impl.c");
    let runtime_sha256 = hash_file(&runtime)?;
    let memory_runtime_sha256 = hash_file(&memory_runtime)?;
    let mut command = Command::new(wasm2c);
    command
        .current_dir(work)
        .arg(&module_path)
        .arg("-o")
        .arg("module.c");
    let output = session.run("wasm2c", &mut command)?;
    ensure!(
        process_passed(&output),
        "wasm2c failed: {} ({})",
        first_stderr(&output),
        output.status.label()
    );
    let module_c = work.join("module.c");
    let module_h = work.join("module.h");
    ensure!(module_c.is_file(), "wasm2c produced no C file");
    ensure!(module_h.is_file(), "wasm2c produced no header");
    let host = work.join("host.c");
    fs::write(&host, host_source(case))?;
    let expected = case.expected();
    let mut observations = Vec::new();
    for optimization in [0_u8, 2] {
        let binary = work.join(format!("wasm2c-o{optimization}"));
        let mut build = Command::new(c_compiler);
        build
            .current_dir(work)
            .args(["-std=c11"])
            .arg(format!("-O{optimization}"))
            .arg("-I")
            .arg(wabt.join("wasm2c"))
            .arg("-I")
            .arg(work)
            .arg(&module_c)
            .arg(&host)
            .arg(&runtime)
            .arg(&memory_runtime)
            .arg("-lm")
            .arg("-o")
            .arg(&binary);
        let output = session.run(&format!("wasm2c-c-o{optimization}"), &mut build)?;
        ensure!(
            process_passed(&output),
            "The wasm2c C did not compile at O{optimization}: {} ({})",
            first_stderr(&output),
            output.status.label()
        );
        let mut run = Command::new(&binary);
        let output = session.run(&format!("wasm2c-run-o{optimization}"), &mut run)?;
        ensure!(
            process_passed(&output),
            "The wasm2c binary did not run at O{optimization}: {} ({})",
            first_stderr(&output),
            output.status.label()
        );
        let values = parse_values(&output.stdout);
        observations.push(Observation {
            route: format!("wasm2c-o{optimization}"),
            matched: values.as_deref() == Some(expected.as_slice()),
            values,
        });
    }
    let mut engines = Vec::new();
    for strategy in engines_spec
        .split(',')
        .map(str::trim)
        .filter(|strategy| !strategy.is_empty())
    {
        let (name, version, mode) = crate::wasm::engine_identity(strategy)?;
        let values = crate::wasm::run_encoded(case, module, strategy)?;
        let matched = values == expected;
        observations.push(Observation {
            route: format!("wasm-{strategy}"),
            values: Some(values),
            matched,
        });
        engines.push(serde_json::json!({
            "strategy": strategy,
            "name": name,
            "version": version,
            "mode": mode,
        }));
    }
    let relative = |path: &Path| {
        path.strip_prefix(&session.root)
            .map(|path| path.display().to_string())
            .unwrap_or_default()
    };
    let tools = serde_json::json!({
        "wasm2c": wasm2c.display().to_string(),
        "wasm2c_version": wasm2c_version,
        "wasm2c_sha256": wasm2c_sha256,
        "wasm_rt_impl_sha256": runtime_sha256,
        "wasm_rt_mem_impl_sha256": memory_runtime_sha256,
        "c_compiler": c_compiler,
        "engines": engines,
    });
    let artifacts = serde_json::json!({
        "module": relative(&module_path),
        "module_c": relative(&module_c),
        "module_h": relative(&module_h),
        "host": relative(&host),
        "binaries": [
            relative(&work.join("wasm2c-o0")),
            relative(&work.join("wasm2c-o2")),
        ],
    });
    Ok(Check {
        observations,
        tools,
        artifacts,
        module_sha256,
    })
}

fn replay(session: &mut Session, retained: &Path, options: &Options) -> Result<bool> {
    let retained_report: serde_json::Value = serde_json::from_slice(
        &fs::read(retained.join("wasm2c.json"))
            .with_context(|| format!("Read the retained output {}", retained.display()))?,
    )
    .context("Decode the retained wasm2c report")?;
    let case_rel = retained_report
        .get("case")
        .and_then(serde_json::Value::as_str)
        .context("The retained report has no Case")?;
    let case: Case = serde_json::from_slice(
        &fs::read(retained.join(case_rel))
            .with_context(|| format!("Read the retained Case {case_rel}"))?,
    )
    .context("Decode the retained Case")?;
    let module_rel = retained_report
        .get("artifacts")
        .and_then(|artifacts| artifacts.get("module"))
        .and_then(serde_json::Value::as_str)
        .context("The retained report has no module")?;
    let module = fs::read(retained.join(module_rel))
        .with_context(|| format!("Read the retained module {module_rel}"))?;
    let original_module_sha256 = blake3::hash(&module).to_hex().to_string();
    let expected = case.expected();
    let (wasm2c, wabt) = match validate_tools(options) {
        Ok(tools) => tools,
        Err(error) => {
            session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "outcome": Outcome::Unavailable,
                    "detail": format!("{error:#}"),
                }),
                false,
            )?;
            return Ok(false);
        }
    };
    let work = session.root.join("replay");
    fs::create_dir_all(&work)?;
    let check = match check_module(
        session,
        &work,
        &case,
        &module,
        &wasm2c,
        &wabt,
        &options.c_compiler,
        &options.engines,
    ) {
        Ok(check) => check,
        Err(error) => {
            session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "outcome": Outcome::Fail,
                    "detail": format!("{error:#}"),
                }),
                false,
            )?;
            return Ok(false);
        }
    };
    let passed = check
        .observations
        .iter()
        .all(|observation| observation.matched);
    let outcome = if passed { Outcome::Pass } else { Outcome::Fail };
    let report = Report {
        schema: 1,
        outcome,
        case: case_rel.to_owned(),
        module_sha256: check.module_sha256.clone(),
        original_module_sha256: Some(original_module_sha256),
        expected,
        observations: check.observations,
        tools: check.tools,
        artifacts: check.artifacts,
        detail: if passed {
            "The retained module and Case matched every route".to_owned()
        } else {
            "The retained module and Case differed on at least one route".to_owned()
        },
    };
    session.write("replay.json", &report)?;
    session.finish(
        &serde_json::json!({
            "schema": 1,
            "outcome": outcome,
            "replay": "replay.json",
            "observations": report.observations.len(),
        }),
        passed,
    )
}

fn host_source(case: &Case) -> String {
    let inputs = case
        .inputs
        .iter()
        .map(|[a, b]| format!("        {{{a}u, {b}u}},\n"))
        .collect::<String>();
    let mut setup = String::new();
    let mut output = String::new();
    if let Some(buffers) = &case.buffers {
        let words = buffers
            .input
            .iter()
            .map(|word| format!("        0x{word:016x}ull,\n"))
            .collect::<String>();
        setup = format!(
            "    wasm_rt_memory_t* memory = w2c_module_memory(&instance);\n    const uint64_t buffer_input[] = {{\n{words}    }};\n    memcpy(memory->data, buffer_input, sizeof(buffer_input));\n"
        );
        let offset = crate::wasm::BUFFER_OUTPUT_OFFSET / 8;
        output = format!(
            "    for (size_t index = 0; index < {}; ++index) {{\n        printf(\"%\" PRIu64 \"\\n\", ((const uint64_t*)memory->data)[{offset} + index]);\n    }}\n",
            buffers.output_len
        );
    }
    format!(
        "#include \"module.h\"\n#include <inttypes.h>\n#include <stdint.h>\n#include <stdio.h>\n#include <string.h>\n\nint main(void) {{\n    wasm_rt_init();\n    w2c_module instance;\n    wasm2c_module_instantiate(&instance);\n{setup}    const uint64_t inputs[][2] = {{\n{inputs}    }};\n    for (size_t index = 0; index < sizeof(inputs) / sizeof(inputs[0]); ++index) {{\n        printf(\"%\" PRIu64 \"\\n\", (uint64_t)w2c_module_generated(&instance, inputs[index][0], inputs[index][1]));\n{output}    }}\n    wasm2c_module_free(&instance);\n    wasm_rt_free();\n    return 0;\n}}\n"
    )
}

fn parse_values(stdout: &str) -> Option<Vec<u64>> {
    stdout
        .split_whitespace()
        .map(str::parse::<u64>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()
}

fn first_stderr(output: &super::ProcessOutput) -> String {
    output
        .stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no diagnostic")
        .to_owned()
}

fn tool_version(session: &mut Session, label: &str, binary: &Path) -> Result<String> {
    let mut command = Command::new(binary);
    command.arg("--version");
    let output = session.run(label, &mut command)?;
    Ok(output
        .stdout
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned())
}
