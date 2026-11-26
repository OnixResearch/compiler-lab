//! Admit external combinational RTL candidates against fixed signed-shift contracts.
//!
//! Boundary simulation compares each candidate with a Rust bit-vector reference.
//! A controlled Yosys output-equality miter checks every two-state input valuation.
//! This command does not inherit the lab's Lean or HOL kernel classification.

use super::rtl_source::{
    BundleFile, BundleRoot, binding as digest_binding, retained_files, source_copy,
};
use super::{CommonOptions, Outcome, Session, find_tool, hash_file};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SCHEMA: u32 = 1;
const PROFILE: &str = "combinational-equivalence-v1";
const TRUST: &str = "Simulations and a Yosys SAT equivalence check ran on the supplied RTL. This is not a Lean or HOL kernel proof, and it does not establish the Rust reference implementation.";

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Frozen reference RTL source.
    #[arg(long, conflicts_with = "replay")]
    pub reference: Option<PathBuf>,
    /// More reference source that the closure reads.
    #[arg(long, conflicts_with = "replay")]
    pub reference_include: Vec<PathBuf>,
    /// Candidate RTL source. Repeat for independent implementations.
    #[arg(long, required_unless_present = "replay", conflicts_with = "replay")]
    pub candidate: Vec<PathBuf>,
    /// More candidate source that the closure reads.
    #[arg(long, conflicts_with = "replay")]
    pub candidate_include: Vec<PathBuf>,
    /// Top module name in both reference and candidate sources.
    #[arg(long, default_value = "signed_scale")]
    pub module: String,
    /// Frozen scalar contract.
    #[arg(long, default_value = "signed-scale", value_parser = ["signed-scale", "signed-scale-word"])]
    pub contract: String,
    /// Refuse a source closure or contract whose binding differs from this digest.
    #[arg(long)]
    pub expect_binding_sha256: Option<String>,
    /// Shared parameter. Repeat as NAME=VALUE.
    #[arg(long, allow_hyphen_values = true)]
    pub parameter: Vec<String>,
    /// Replay a retained request and its copied source closure.
    #[arg(long)]
    pub replay: Option<PathBuf>,
    #[arg(long, default_value = "yosys")]
    pub yosys: String,
    #[arg(long, default_value = "iverilog")]
    pub iverilog: String,
    #[arg(long, default_value = "vvp")]
    pub vvp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Request {
    schema: u32,
    contract: String,
    module: String,
    parameters: Vec<String>,
    binding_sha256: String,
    reference: Vec<BundleFile>,
    candidate: Vec<BundleFile>,
    trust_boundary: String,
}

#[derive(Debug, Serialize)]
struct Observation {
    candidate: usize,
    stage: String,
    outcome: Outcome,
    detail: String,
}

#[derive(Debug, Serialize)]
struct Witness {
    candidate: usize,
    input: [u64; 2],
    expected: u64,
    actual: u64,
    replay_actual: Option<u64>,
    replay_outcome: Outcome,
    reproduced: bool,
    replay_detail: String,
}

struct Simulation {
    stage: &'static str,
    outcome: Outcome,
    detail: String,
    values: Vec<u64>,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    request: Value,
    contract: Value,
    tools: Value,
    observations: Vec<Observation>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    witnesses: Vec<Witness>,
    outcome: Outcome,
    /// The first cause, so a reader of the top level sees it.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    trust_boundary: &'static str,
    replay_of: Option<PathBuf>,
}

impl Report {
    fn observe(
        &mut self,
        candidate: usize,
        stage: &str,
        outcome: Outcome,
        detail: impl Into<String>,
    ) {
        let detail = super::sentence(detail.into());
        self.observations.push(Observation {
            candidate,
            stage: stage.to_owned(),
            outcome,
            detail: detail.clone(),
        });
        if outcome != Outcome::Pass
            && (self.outcome == Outcome::Pass || self.outcome == Outcome::Unverified)
        {
            self.outcome = outcome;
        }
        if outcome != Outcome::Pass && self.detail.is_none() {
            self.detail = Some(detail);
        }
    }
}

pub(super) fn signed_scale(x: u64, y: u64) -> u64 {
    ((x as i64) >> (y & 63)) as u64
}

fn signed_scale_word(x: u64, y: u64) -> u64 {
    (((x as u32 as i32) >> (y & 31)) as i64) as u64
}

fn evaluator(contract: &str) -> fn(u64, u64) -> u64 {
    match contract {
        "signed-scale" => signed_scale,
        "signed-scale-word" => signed_scale_word,
        _ => unreachable!("The shift contract passes admission before evaluation"),
    }
}

pub(super) fn inputs() -> Vec<(u64, u64)> {
    let boundaries = [0, 1, 63, 64, 65, u64::MAX, 1 << 63, (1 << 63) - 1];
    let mut values = Vec::new();
    for x in boundaries {
        for y in boundaries {
            values.push((x, y));
        }
    }
    values
}

fn binding(request: &Request) -> Result<String> {
    digest_binding(&json!({
        "schema": request.schema,
        "contract": request.contract,
        "module": request.module,
        "parameters": request.parameters,
        "reference": request.reference,
        "candidate": request.candidate,
    }))
}

fn request_for(root: &BundleRoot) -> Result<Request> {
    let request_path = root.file("request.json")?;
    let request: Request = serde_json::from_slice(&fs::read(&request_path)?)
        .with_context(|| format!("Decode {}", request_path.display()))?;
    ensure!(
        request.schema == SCHEMA,
        "The retained request schema {} is unsupported. This profile supports schema {}.",
        request.schema,
        SCHEMA
    );
    let actual = binding(&request)?;
    ensure!(
        actual == request.binding_sha256,
        "The source closure digest {} does not match the retained binding {}",
        actual,
        request.binding_sha256
    );
    let problems = parameter_problems(&request.parameters);
    ensure!(
        problems.is_empty(),
        "The retained parameter {} is not a valid NAME=VALUE entry",
        shown(&problems[0])
    );
    if let Some(name) = repeated_parameter(&request.parameters) {
        anyhow::bail!("The retained parameter name {name} repeats");
    }
    root.verify_sources(&request.reference, &request.candidate)?;
    Ok(request)
}

fn tool_report(session: &mut Session, options: &Options) -> Result<Value> {
    let mut tools = serde_json::Map::new();
    for (role, program, args) in [
        ("yosys", &options.yosys, &["-V"][..]),
        ("iverilog", &options.iverilog, &["-V"][..]),
        ("vvp", &options.vvp, &["-V"][..]),
    ] {
        let path = find_tool(program).with_context(|| format!("Find the {role} tool"))?;
        let mut command = Command::new(&path);
        command.args(args);
        let output = session.run(&format!("{role}-identity"), &mut command)?;
        tools.insert(
            role.to_owned(),
            json!({
                "path": path,
                "sha256": hash_file(&path)?,
                "version": output.stdout.trim(),
                "outcome": Outcome::from_process(&output),
            }),
        );
    }
    Ok(Value::Object(tools))
}

pub(super) fn testbench(module: &str, parameters: &[String]) -> String {
    testbench_for(module, parameters, &inputs())
}

fn testbench_for(module: &str, parameters: &[String], values: &[(u64, u64)]) -> String {
    use std::fmt::Write;
    let mut source = format!(
        "module lab_tb; reg [63:0] x; reg [63:0] y; wire [63:0] out; {module} dut(.x(x),.y(y),.out(out));\n",
    );
    for parameter in parameters {
        let Some((name, value)) = parameter_binding(parameter) else {
            continue;
        };
        writeln!(source, "defparam dut.{name} = {value};").unwrap();
    }
    source.push_str("initial begin\n");
    for (x, y) in values {
        writeln!(
            source,
            "x=64'h{x:016x}; y=64'h{y:016x}; #1; $display(\"%0d\", out);"
        )
        .unwrap();
    }
    source.push_str("end\nendmodule\n");
    source
}

fn simulated(
    session: &mut Session,
    options: &Options,
    parameters: &[String],
    candidate: usize,
    files: &[PathBuf],
    directory: &Path,
    witness: Option<(u64, u64)>,
) -> Result<Simulation> {
    let boundary;
    let single;
    let values: &[(u64, u64)] = if let Some(input) = witness {
        single = [input];
        &single
    } else {
        boundary = inputs();
        &boundary
    };
    let is_witness = witness.is_some();
    let label = if is_witness { "witness" } else { "simulation" };
    let bench = if is_witness { "witness" } else { "testbench" };
    let testbench_path = directory.join(format!("{bench}-{candidate}.v"));
    fs::write(
        &testbench_path,
        testbench_for(&options.module, parameters, values),
    )?;
    let artifact_name = if is_witness { "witness" } else { "candidate" };
    let artifact = directory.join(format!("{artifact_name}-{candidate}.vvp"));
    let mut compile = Command::new(&options.iverilog);
    compile
        .args(["-g2012", "-o"])
        .arg(&artifact)
        .args(files)
        .arg(&testbench_path);
    let output = session.run(
        &format!("candidate-{candidate}-{label}-build"),
        &mut compile,
    )?;
    let outcome = Outcome::from_process(&output);
    if outcome != Outcome::Pass {
        let first = output
            .stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default();
        return Ok(Simulation {
            stage: "build",
            outcome: Outcome::HarnessError,
            detail: if first.is_empty() {
                "The Icarus build failed, and it captured no message".to_owned()
            } else {
                super::sentence(format!("The Icarus build failed: {first}"))
            },
            values: Vec::new(),
        });
    }
    let mut execute = Command::new(&options.vvp);
    execute.arg(&artifact);
    let output = session.run(&format!("candidate-{candidate}-{label}"), &mut execute)?;
    let outcome = Outcome::from_process(&output);
    if outcome != Outcome::Pass {
        return Ok(Simulation {
            stage: "simulation",
            outcome,
            detail: format!("vvp: {}", output.stderr.trim()),
            values: Vec::new(),
        });
    }
    let decoded = match crate::source_backend::parse_values(&output.stdout, values.len()) {
        Ok(values) => values,
        Err(error) => {
            return Ok(Simulation {
                stage: "simulation",
                outcome: Outcome::HarnessError,
                detail: format!("The simulation output is malformed: {error:#}"),
                values: Vec::new(),
            });
        }
    };
    let evaluate = evaluator(&options.contract);
    if let Some(index) = decoded
        .iter()
        .zip(values)
        .position(|(actual, &(x, y))| *actual != evaluate(x, y))
    {
        let (x, y) = values[index];
        return Ok(Simulation {
            stage: "simulation",
            outcome: Outcome::Fail,
            detail: format!(
                "Simulation mismatch at input {:?}: expected {}, observed {}",
                (x, y),
                evaluate(x, y),
                decoded[index],
            ),
            values: decoded,
        });
    }
    Ok(Simulation {
        stage: "simulation",
        outcome: Outcome::Pass,
        detail: format!("Icarus agreed on {} boundary inputs.", values.len()),
        values: decoded,
    })
}

/// The Yosys assert failure names the unproven cells.
pub(super) fn unproven_cells(stderr: &str) -> bool {
    stderr.contains("unproven $equiv cells in 'equiv_status -assert'")
}

/// A shared parameter carries one trimmed name and value for tool text.
pub(super) fn parameter_binding(parameter: &str) -> Option<(&str, &str)> {
    parameter
        .split_once('=')
        .map(|(name, value)| (name.trim(), value.trim()))
}

/// A shared parameter name occurs once.
pub(super) fn repeated_parameter(parameters: &[String]) -> Option<String> {
    let mut names = std::collections::BTreeSet::new();
    for parameter in parameters {
        if let Some((name, _)) = parameter.split_once('=')
            && !names.insert(name.trim())
        {
            return Some(name.trim().to_owned());
        }
    }
    None
}

/// A shared parameter carries one nonempty name and value.
pub(super) fn parameter_problems(parameters: &[String]) -> Vec<String> {
    parameters
        .iter()
        .filter(|parameter| match parameter.split_once('=') {
            Some((name, value)) => {
                name.trim().is_empty()
                    || value.trim().is_empty()
                    || name.chars().any(char::is_control)
                    || value.chars().any(char::is_control)
                    || value.contains('=')
            }
            None => true,
        })
        .cloned()
        .collect()
}

/// A parameter shown on one line, with control characters escaped.
pub(super) fn shown(parameter: &str) -> String {
    parameter.escape_default().to_string()
}

/// One source token, with comments absent and quoted text intact.
fn source_token<'a>(text: &'a str, position: &mut usize) -> Option<(usize, &'a str)> {
    let bytes = text.as_bytes();
    while let Some(&byte) = bytes.get(*position) {
        if byte.is_ascii_whitespace() {
            *position += 1;
        } else if bytes[*position..].starts_with(b"//") {
            *position += 2;
            while bytes
                .get(*position)
                .is_some_and(|byte| !matches!(*byte, b'\r' | b'\n'))
            {
                *position += 1;
            }
        } else if bytes[*position..].starts_with(b"/*") {
            let Some(end) = text[*position + 2..].find("*/") else {
                *position = text.len();
                return None;
            };
            *position += end + 4;
        } else {
            break;
        }
    }
    let start = *position;
    match *bytes.get(start)? {
        b'"' => {
            *position += 1;
            while let Some(&byte) = bytes.get(*position) {
                *position += 1;
                if byte == b'\\' {
                    *position += usize::from(*position < bytes.len());
                } else if byte == b'"' {
                    break;
                }
            }
        }
        b'\\' => {
            *position += 1;
            while bytes
                .get(*position)
                .is_some_and(|byte| !byte.is_ascii_whitespace())
            {
                *position += 1;
            }
        }
        byte if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') => {
            *position += 1;
            while bytes
                .get(*position)
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'$'))
            {
                *position += 1;
            }
        }
        _ => *position += text[*position..].chars().next()?.len_utf8(),
    }
    Some((start, &text[start..*position]))
}

/// The byte bounds of a module keyword and its exact logical name.
fn module_declaration(text: &str, module: &str) -> Option<(usize, usize)> {
    let module = module.strip_prefix('\\').unwrap_or(module);
    let mut position = 0;
    while let Some((start, token)) = source_token(text, &mut position) {
        if token != "module" {
            continue;
        }
        let (_, name) = source_token(text, &mut position)?;
        if name.strip_prefix('\\').unwrap_or(name) != module {
            continue;
        }
        let after = &text[position..];
        if let Some(&byte) = after.as_bytes().first()
            && !byte.is_ascii_whitespace()
            && !matches!(byte, b'(' | b'#')
            && !after.starts_with("/*")
            && !after.starts_with("//")
        {
            continue;
        }
        return Some((start, position));
    }
    None
}

/// One closure file declares the top module once.
pub(super) fn declares_module(text: &str, module: &str) -> bool {
    module_declaration(text, module).is_some()
}

/// One closure admitted twice proves one thing twice.
pub(super) fn repeated_candidate(files: &[super::rtl_source::BundleFile], index: usize) -> bool {
    fn digests(files: &[super::rtl_source::BundleFile], index: usize) -> Vec<String> {
        let mut list: Vec<String> = files
            .iter()
            .filter(|file| file.candidate_index == index)
            .map(|file| file.sha256.clone())
            .collect();
        list.sort_unstable();
        list
    }
    let mine = digests(files, index);
    !mine.is_empty() && (0..index).any(|earlier| digests(files, earlier) == mine)
}

/// Two closures with the same names and digests prove nothing.
pub(super) fn same_closure(
    reference: &[super::rtl_source::BundleFile],
    candidate: &[super::rtl_source::BundleFile],
) -> bool {
    fn digests(files: &[super::rtl_source::BundleFile]) -> Vec<String> {
        let mut digests: Vec<String> = files.iter().map(|file| file.sha256.clone()).collect();
        digests.sort_unstable();
        digests
    }
    !reference.is_empty() && digests(reference) == digests(candidate)
}

/// A build failure is not a behavioural mismatch.
/// The pass sentence names the evidence that holds.
fn pass_detail() -> &'static str {
    "Every candidate agreed on the boundary inputs, and Yosys proved each candidate equivalent to the reference on every input valuation."
}

/// A shared parameter that no module declares is a caller argument.
pub(super) fn undeclared_parameter(stderr: &str) -> bool {
    stderr.contains("not found in `lab_tb.dut")
}

/// One declared width for one named port in the top module body.
fn port_width(text: &str, direction: &str, name: &str) -> Option<u64> {
    const DIRECTIONS: [&str; 3] = ["input", "output", "inout"];
    const MODIFIERS: &[&str] = &[
        "wire", "reg", "logic", "bit", "signed", "unsigned", "var", "tri", "tri0", "tri1", "wand",
        "wor", "triand", "trior", "uwire", "supply0", "supply1", "scalared", "vectored",
    ];
    let mut position = 0;
    let mut selected = false;
    let mut width = Some(1_u64);
    let mut range_seen = false;
    let mut in_range = false;
    let mut name_seen = false;
    let mut in_subroutine = false;
    let mut in_initializer = false;
    let mut initializer_depth = 0usize;
    while let Some((_, token)) = source_token(text, &mut position) {
        if in_initializer {
            match token {
                "(" | "[" | "{" => initializer_depth += 1,
                ")" | "]" | "}" if initializer_depth > 0 => initializer_depth -= 1,
                "," if initializer_depth == 0 => {
                    in_initializer = false;
                    name_seen = false;
                    range_seen = false;
                }
                ")" | ";" if initializer_depth == 0 => {
                    in_initializer = false;
                    selected = false;
                }
                _ => {}
            }
            continue;
        }
        if matches!(token, "function" | "task") {
            in_subroutine = true;
            selected = false;
            continue;
        }
        if matches!(token, "endfunction" | "endtask") {
            in_subroutine = false;
            continue;
        }
        if in_subroutine {
            continue;
        }
        if DIRECTIONS.contains(&token) {
            selected = token == direction;
            width = Some(1);
            range_seen = false;
            in_range = false;
            name_seen = false;
            continue;
        }
        if !selected {
            continue;
        }
        match token {
            ")" | ";" => selected = false,
            "," => {
                if in_range {
                    width = None;
                }
                in_range = false;
                range_seen = false;
                name_seen = false;
            }
            "[" => {
                if !name_seen {
                    let dimension = range_width(text, &mut position);
                    width = if range_seen {
                        width
                            .zip(dimension)
                            .and_then(|(width, dimension)| width.checked_mul(dimension))
                    } else {
                        dimension
                    };
                    range_seen = true;
                    in_range = dimension.is_none();
                } else {
                    in_range = true;
                }
            }
            "]" => {
                if !in_range {
                    width = None;
                    range_seen = true;
                }
                in_range = false;
            }
            _ if in_range => {}
            "=" if name_seen => {
                in_initializer = true;
                initializer_depth = 0;
            }
            _ if !name_seen && MODIFIERS.contains(&token) => {}
            _ if !name_seen => {
                if token.strip_prefix('\\').unwrap_or(token) == name {
                    return if matches!(source_token(text, &mut position), Some((_, "["))) {
                        None
                    } else {
                        width
                    };
                }
                name_seen = true;
            }
            _ => {}
        }
    }
    None
}

/// A decimal bound starts with a digit and can contain underscore separators.
fn decimal_bound(text: &str) -> Option<u64> {
    let (&first, rest) = text.as_bytes().split_first()?;
    if !first.is_ascii_digit() {
        return None;
    }
    rest.iter()
        .try_fold(u64::from(first - b'0'), |value, &byte| match byte {
            b'_' => Some(value),
            b'0'..=b'9' => value.checked_mul(10)?.checked_add(u64::from(byte - b'0')),
            _ => None,
        })
}

/// One optional sign precedes a decimal bound.
fn range_bound(text: &str, position: &mut usize) -> Option<(bool, u64)> {
    let (negative, token) = match source_token(text, position)?.1 {
        "-" => (true, source_token(text, position)?.1),
        "+" => (false, source_token(text, position)?.1),
        token => (false, token),
    };
    Some((negative, decimal_bound(token)?))
}

/// Consume literal bounds only when their width is representable.
fn range_width(text: &str, position: &mut usize) -> Option<u64> {
    let mut cursor = *position;
    let (top_negative, top) = range_bound(text, &mut cursor)?;
    if source_token(text, &mut cursor)?.1 != ":" {
        return None;
    }
    let (bottom_negative, bottom) = range_bound(text, &mut cursor)?;
    if source_token(text, &mut cursor)?.1 != "]" {
        return None;
    }
    let distance = if top_negative == bottom_negative {
        top.abs_diff(bottom)
    } else {
        top.checked_add(bottom)?
    };
    let width = distance.checked_add(1)?;
    *position = cursor;
    Some(width)
}

/// A range counts its bits whatever the order, and a later name inherits.
#[test]
fn a_range_counts_its_bits() {
    let ascending = "module m(input [0:63] x);\nendmodule\n";
    assert_eq!(port_width(ascending, "input", "x"), Some(64));
    let descending = "module m(input [63:0] x);\nendmodule\n";
    assert_eq!(port_width(descending, "input", "x"), Some(64));
    let byte = "module m(output [7:0] y);\nendmodule\n";
    assert_eq!(port_width(byte, "output", "y"), Some(8));
    let single = "module m(input z);\nendmodule\n";
    assert_eq!(port_width(single, "input", "z"), Some(1));
    let continued = "module m(input [63:0] x, y, output out);\nendmodule\n";
    assert_eq!(port_width(continued, "input", "y"), Some(64));
    let mixed = "module m(input [63:0] x, input [7:0] y);\nendmodule\n";
    assert_eq!(port_width(mixed, "input", "y"), Some(8));
    for span in [
        "[6_3:0_0]",
        "[0_0:6__3]",
        "[63_:0_]",
        "[0_0_6_3:0_0_0]",
        "[+63:+0]",
        "[31:-32]",
        "[-32:31]",
        "[-1:-64]",
        "[63:-0]",
    ] {
        let source = format!("module m(input {span} x, y);\nendmodule\n");
        for port in ["x", "y"] {
            assert_eq!(
                port_width(&source, "input", port),
                Some(64),
                "{span}: {port}"
            );
        }
    }
}

#[test]
fn packed_widths_multiply_and_unpacked_arrays_refuse() {
    for (ranges, expected) in [
        ("[7:0][7:0]", Some(64)),
        ("[0:7][2:9]", Some(64)),
        ("[3:0][3:0][3:0]", Some(64)),
        ("[63:0][0:0]", Some(64)),
        ("[63:0][1:0]", Some(128)),
        ("[18446744073709551614:0][1:0]", None),
        ("[0:0][18446744073709551614:0]", Some(u64::MAX)),
        ("[7:0][WIDTH:0]", None),
        ("[WIDTH:0][7:0]", None),
    ] {
        let source =
            format!("module m(input signed {ranges} x, y, input [63:0] next);\nendmodule\n");
        assert_eq!(port_width(&source, "input", "x"), expected, "{ranges}");
        assert_eq!(port_width(&source, "input", "y"), expected, "{ranges}");
        assert_eq!(port_width(&source, "input", "next"), Some(64), "{ranges}");
    }
    for name in ["x [1:0]", r"\x [1:0]", "x /* dimension */ [1:0]"] {
        let source = format!("module m(input [63:0] {name}, y, input [63:0] next);\nendmodule\n");
        assert_eq!(port_width(&source, "input", "x"), None, "{name}");
        assert_eq!(port_width(&source, "input", "y"), Some(64), "{name}");
        assert_eq!(port_width(&source, "input", "next"), Some(64), "{name}");
    }
}

/// Only module port declarations supply directions, names, and literal widths.
#[test]
fn port_declarations_ignore_non_port_tokens() {
    let good = "module m(input [63:0] x, input [63:0] y, output [63:0] out);\nendmodule\n";
    for source in [
        good.replace("(input", "(/* input [7:0] x, output [7:0] out */ input"),
        good.replace("m(", r#"m#(parameter LABEL = "input [7:0] x, output [7:0] out")("#),
        good.replace("m(", "m#(parameter input$x = 0, parameter output$out = 0)("),
        good.replace("input [63:0] x", "input /* [7:0] */ [63:0] x"),
        good.replace("[63:0]", "[63/* high */:/* low */0]"),
        good.replace("input [63:0] x, input [63:0] y", "input [63:0] x, /* [7:0] */ y"),
        good.replace("input [63:0] x", r"input [63:0] \x "),
        "module m(x, y, out);\nfunction [63:0] helper; input [7:0] x; helper = x; endfunction\ninput [63:0] x, y; output [63:0] out;\nendmodule\n".to_owned(),
        "module m(x, y, out);\ntask helper; input [7:0] x; begin end endtask\ninput [63:0] x, y; output [63:0] out;\nendmodule\n".to_owned(),
        "module m(x, y, out);\n/* input [7:0] x */ input [63:0] x, y; output [63:0] out;\nendmodule\n".to_owned(),
    ] {
        assert!(interface_reasons(&source, "m").is_empty(), "{source:?}");
    }
    for source in [
        "module m(input [63:0] y /* x */);\nendmodule\n",
        r#"module m(input [63:0] y = "x"); endmodule"#,
        "module m#(parameter x = 0)(input [63:0] y = helper(1, x)); endmodule",
        "module m(y); input [63:0] y; wire [63:0] x; endmodule",
        "module m(y); function [63:0] helper; input [63:0] x; helper = x; endfunction input [63:0] y; endmodule",
    ] {
        assert_eq!(port_width(source, "input", "x"), None, "{source:?}");
    }
}

#[test]
fn invalid_ranges_do_not_inherit_widths() {
    for span in [
        "[WIDTH:0]",
        "[18446744073709551615:0]",
        "[0:18446744073709551615]",
        "[18446744073709551616:0]",
        "[18_446_744_073_709_551_616:0]",
        "[18_446_744_073_709_551_615:0_0]",
        "[_63:0]",
        r"[\6_3 :0]",
        "[6x_3:0]",
        "[-18446744073709551615:1]",
        "[-1:18446744073709551615]",
        "[-9223372036854775808:9223372036854775807]",
        "[-18446744073709551616:-1]",
        "[--1:62]",
        "[-WIDTH:0]",
        "[+_63:0]",
        "[-:0]",
        "[63:-]",
        "[63:]",
        "[63:0",
        "] [63:0]",
    ] {
        let source = format!(
            "module m(input signed [63:0] x, {span} y, z, input [63:0] next);\nendmodule\n"
        );
        assert_eq!(port_width(&source, "input", "x"), Some(64), "{span}");
        assert_eq!(port_width(&source, "input", "y"), None, "{span}");
        assert_eq!(port_width(&source, "input", "z"), None, "{span}");
        assert_eq!(port_width(&source, "input", "next"), Some(64), "{span}");
    }
}

#[test]
fn range_widths_preserve_representable_boundary_values() {
    for (span, expected) in [
        ("[0:0]", 1),
        ("[18446744073709551615:18446744073709551615]", 1),
        ("[18446744073709551615:18446744073709551552]", 64),
        ("[18446744073709551552:18446744073709551615]", 64),
        ("[18446744073709551614:0]", u64::MAX),
        ("[0:18446744073709551614]", u64::MAX),
        (
            "[18_446_744_073_709_551_615:18_446_744_073_709_551_552]",
            64,
        ),
        ("[0_0:18_446_744_073_709_551_614]", u64::MAX),
        ("[-0:+0]", 1),
        ("[-18446744073709551615:-18446744073709551552]", 64),
        ("[-9223372036854775807:9223372036854775807]", u64::MAX),
    ] {
        let mut position = 1;
        assert_eq!(range_width(span, &mut position), Some(expected), "{span}");
    }
}

/// The top module body alone, so a neighbouring module cannot answer for it.
fn top_body<'a>(text: &'a str, module: &str) -> Option<&'a str> {
    let (start, mut search) = module_declaration(text, module)?;
    while let Some((at, token)) = source_token(text, &mut search) {
        if token == "endmodule" {
            return Some(&text[start..at]);
        }
    }
    None
}

/// The frozen contract names one 64-bit port set.
pub(super) fn interface_reasons(text: &str, module: &str) -> Vec<String> {
    let Some(body) = top_body(text, module) else {
        return vec![format!("The candidate source declares no module {module}")];
    };
    let mut reasons = Vec::new();
    for (port, direction) in [("x", "input"), ("y", "input"), ("out", "output")] {
        match port_width(body, direction, port) {
            None => reasons.push(format!(
                "The candidate port {port} has no supported {direction} declaration"
            )),
            Some(64) => {}
            Some(width) => reasons.push(format!(
                "The candidate port {port} is {width} bits rather than 64"
            )),
        }
    }
    reasons
}

fn counterexample_words(path: &Path) -> Result<[u64; 4]> {
    let model: Value = serde_json::from_reader(fs::File::open(path)?)?;
    let signals = model["signal"]
        .as_array()
        .context("The formal witness has no signals")?;
    let mut words = [None; 4];
    for signal in signals {
        let index = match signal["name"].as_str() {
            Some("in_x") => 0,
            Some("in_y") => 1,
            Some("gold_out") => 2,
            Some("gate_out") => 3,
            _ => continue,
        };
        ensure!(words[index].is_none(), "The formal witness repeats a word");
        let bits = signal["data"][0]
            .as_str()
            .context("The formal witness word is absent")?;
        ensure!(
            bits.len() == 64 && bits.bytes().all(|byte| matches!(byte, b'0' | b'1')),
            "The formal witness word must contain 64 defined bits"
        );
        words[index] = Some(u64::from_str_radix(bits, 2)?);
    }
    Ok([
        words[0].context("The formal witness omits x")?,
        words[1].context("The formal witness omits y")?,
        words[2].context("The formal witness omits the reference result")?,
        words[3].context("The formal witness omits the candidate result")?,
    ])
}

fn equivalence(
    session: &mut Session,
    options: &Options,
    parameters: &[String],
    candidate: usize,
    reference: &[PathBuf],
    files: &[PathBuf],
    directory: &Path,
) -> Result<(Outcome, String, Option<Witness>)> {
    use std::fmt::Write;
    let script = directory.join(format!("equivalence-{candidate}.ys"));
    let model = directory.join(format!("counterexample-{candidate}.json"));
    let mut text = String::new();
    for (paths, name) in [(reference, "gold"), (files, "gate")] {
        for path in paths {
            writeln!(text, "read_verilog \"{}\"", path.display()).unwrap();
        }
        for parameter in parameters {
            if let Some((name, value)) = parameter_binding(parameter) {
                writeln!(text, "chparam -set {name} {value} {}", options.module).unwrap();
            }
        }
        writeln!(text, "prep -top {} -flatten", options.module).unwrap();
        writeln!(text, "rename {} {name}", options.module).unwrap();
        writeln!(text, "design -stash {name}\ndesign -reset").unwrap();
    }
    text.push_str(
        "design -copy-from gold -as gold gold\ndesign -copy-from gate -as gate gate\n\
         miter -equiv -make_outputs -flatten gold gate equivalence_miter\n\
         hierarchy -top equivalence_miter\nchformal -remove\nopt_clean\ncheck -assert\n",
    );
    writeln!(
        text,
        "sat -prove trigger 0 -show-inputs -show-outputs -dump_json \"{}\"",
        model.display()
    )
    .unwrap();
    fs::write(&script, text)?;
    let mut command = Command::new(&options.yosys);
    command.arg("-s").arg(&script);
    let output = session.run(&format!("candidate-{candidate}-equivalence"), &mut command)?;
    let outcome = Outcome::from_process(&output);
    if outcome != Outcome::Pass {
        return Ok((
            if outcome == Outcome::Fail {
                Outcome::HarnessError
            } else {
                outcome
            },
            format!(
                "Yosys did not complete the controlled miter: {}",
                output.stderr.trim()
            ),
            None,
        ));
    }
    let verdict = output
        .stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("SAT proof finished"));
    match verdict {
        Some(line) if line.ends_with("no model found: SUCCESS!") => {
            return Ok((
                Outcome::Pass,
                "Yosys proved the reference and candidate equivalent on every input valuation."
                    .to_owned(),
                None,
            ));
        }
        Some(line) if line.ends_with("model found: FAIL!") => {}
        _ => {
            return Ok((
                Outcome::Unverified,
                "Yosys stated no complete all-input proof or concrete counterexample.".to_owned(),
                None,
            ));
        }
    }
    let [x, y, expected, actual] = match counterexample_words(&model) {
        Ok(words) => words,
        Err(error) => {
            return Ok((
                Outcome::HarnessError,
                format!("The formal witness is malformed: {error:#}"),
                None,
            ));
        }
    };
    if expected != evaluator(&options.contract)(x, y) || expected == actual {
        return Ok((
            Outcome::HarnessError,
            "The formal witness does not refute the fixed independent shift contract.".to_owned(),
            None,
        ));
    }
    let replay = simulated(
        session,
        options,
        parameters,
        candidate,
        files,
        directory,
        Some((x, y)),
    )?;
    let replay_actual = replay.values.first().copied();
    let reproduced = replay.outcome == Outcome::Fail && replay_actual == Some(actual);
    let replay_outcome = if reproduced {
        Outcome::Pass
    } else if matches!(replay.outcome, Outcome::Pass | Outcome::Fail) {
        Outcome::Unverified
    } else {
        replay.outcome
    };
    let witness = Witness {
        candidate,
        input: [x, y],
        expected,
        actual,
        replay_actual,
        replay_outcome,
        reproduced,
        replay_detail: replay.detail,
    };
    Ok((
        if reproduced {
            Outcome::Fail
        } else {
            replay_outcome
        },
        if reproduced {
            format!(
                "Yosys found a counterexample to all-input equivalence, and Icarus reproduced the same violation in {}.",
                model.display()
            )
        } else {
            format!(
                "The formal counterexample in {} did not reproduce as the same concrete violation.",
                model.display()
            )
        },
        Some(witness),
    ))
}

/// A shared module name needs a nonempty value.
fn refusals(options: &Options) -> Result<()> {
    ensure!(
        !options.module.trim().is_empty(),
        "The --module name needs a nonempty value"
    );
    ensure!(
        matches!(
            options.contract.as_str(),
            "signed-scale" | "signed-scale-word"
        ),
        "The frozen shift contract is unsupported"
    );
    Ok(())
}

pub fn run(mut options: Options) -> Result<bool> {
    refusals(&options)?;
    options.module = options.module.trim().to_owned();
    for program in [&mut options.yosys, &mut options.iverilog, &mut options.vvp] {
        *program = program.trim().to_owned();
    }
    let mut session = options.common.session()?;
    let replay_of = options.replay.clone();
    let (request, reference, candidate_files) = if let Some(root) = &options.replay {
        let bundle = BundleRoot::new(root)?;
        let request = request_for(&bundle)?;
        ensure!(
            request.contract == options.contract,
            "The replay request contract is {}, not {}",
            request.contract,
            options.contract
        );
        ensure!(
            request.module == options.module,
            "The replay request module is {}, not {}",
            request.module,
            options.module
        );
        bundle.copy_sources(&session.root, &request.reference, &request.candidate)?;
        let reference = request
            .reference
            .iter()
            .map(|file| {
                session
                    .root
                    .join("source")
                    .join(&file.role)
                    .join(&file.name)
            })
            .collect::<Vec<_>>();
        let mut candidates: std::collections::BTreeMap<usize, Vec<PathBuf>> =
            std::collections::BTreeMap::new();
        for file in &request.candidate {
            candidates.entry(file.candidate_index).or_default().push(
                session
                    .root
                    .join("source")
                    .join(&file.role)
                    .join(&file.name),
            );
        }
        (
            request,
            reference,
            candidates.into_values().collect::<Vec<_>>(),
        )
    } else {
        let reference_paths = source_copy(
            &mut session,
            "reference",
            &[options
                .reference
                .clone()
                .context("The reference path is absent")?]
            .into_iter()
            .chain(options.reference_include.iter().cloned())
            .collect::<Vec<_>>(),
        )?;
        let mut candidates = Vec::new();
        for path in &options.candidate {
            let paths = [path.clone()]
                .into_iter()
                .chain(options.candidate_include.iter().cloned())
                .collect::<Vec<_>>();
            candidates.push(source_copy(
                &mut session,
                &format!("candidate{}", candidates.len()),
                &paths,
            )?);
        }
        let mut candidate_files = Vec::new();
        for (index, files) in candidates.iter().enumerate() {
            candidate_files.extend(retained_files(
                &session.root,
                &format!("candidate{index}"),
                index,
                files,
            )?);
        }
        let problems = parameter_problems(&options.parameter);
        ensure!(
            problems.is_empty(),
            "The shared parameter {} is not a valid NAME=VALUE entry",
            shown(&problems[0])
        );
        if let Some(name) = repeated_parameter(&options.parameter) {
            anyhow::bail!("A shared parameter name repeats: {name}");
        }
        let request = Request {
            schema: SCHEMA,
            contract: options.contract.clone(),
            module: options.module.clone(),
            parameters: options.parameter.clone(),
            binding_sha256: String::new(),
            reference: retained_files(&session.root, "reference", 0, &reference_paths)?,
            candidate: candidate_files,
            trust_boundary: TRUST.to_owned(),
        };
        let binding = binding(&request)?;
        let request = Request {
            binding_sha256: binding,
            ..request
        };
        (request, reference_paths, candidates)
    };
    session.write("request.json", &request)?;
    if let Some(expected) = &options.expect_binding_sha256 {
        ensure!(
            expected == &request.binding_sha256,
            "The source closure digest {} does not match the expected binding {expected}",
            request.binding_sha256
        );
    }
    let root = session.root.clone();
    let mut report = Report {
        schema: SCHEMA,
        profile: PROFILE,
        request: serde_json::to_value(&request)?,
        contract: json!({
            "id": request.contract,
            "reference": if request.contract == "signed-scale-word" {
                "Rust signed low-32-bit right shift with 64-bit sign extension."
            } else {
                "Rust bit-vector signed two's complement right shift."
            },
            "module": request.module,
            "ports": "64-bit x, 64-bit y, 64-bit out",
            "domain": "All 2^128 input valuations.",
            "precondition": "None.",
            "signedness": "signed two's complement",
            "shift_mask": if request.contract == "signed-scale-word" { 31 } else { 63 },
            "operand_bits": if request.contract == "signed-scale-word" { 32 } else { 64 },
            "result_bits": 64,
            "candidate_assertions": "Ignored. Only the controlled output-equality miter defines the obligation.",
            "parameters": request.parameters,
            "replay_prerequisites": ["yosys", "iverilog", "vvp"],
            "simulation_inputs": inputs().len(),
        }),
        tools: json!({}),
        observations: Vec::new(),
        witnesses: Vec::new(),
        outcome: Outcome::Unverified,
        detail: None,
        trust_boundary: TRUST,
        replay_of,
    };
    session.write("contract.json", &report.contract)?;
    report.tools = match tool_report(&mut session, &options) {
        Ok(tools) => tools,
        Err(error) => {
            report.observe(
                0,
                "tools",
                Outcome::from_error(&error),
                format!("{error:#}"),
            );
            session.finish(&report, false)?;
            return Ok(false);
        }
    };
    report.outcome = Outcome::Pass;
    let parameters = &request.parameters;
    for (index, files) in candidate_files.iter().enumerate() {
        let candidate: Vec<super::rtl_source::BundleFile> = request
            .candidate
            .iter()
            .filter(|file| file.candidate_index == index)
            .cloned()
            .collect();
        if repeated_candidate(&request.candidate, index) {
            report.observe(
                index,
                "identity",
                Outcome::Unsupported,
                "The candidate closure repeats an earlier candidate, so it proves nothing",
            );
            continue;
        }
        if same_closure(&request.reference, &candidate) {
            report.observe(
                index,
                "identity",
                Outcome::Unsupported,
                "The candidate closure matches the reference closure, so it proves nothing",
            );
            continue;
        }
        let mut tops = Vec::new();
        for file in files {
            let text = fs::read_to_string(file)?;
            if declares_module(&text, &options.module) {
                tops.push(text);
            }
        }
        let interface = match tops.len() {
            1 => interface_reasons(&tops[0], &options.module),
            0 => vec![format!(
                "The candidate {index} closure declares no module {}",
                options.module
            )],
            count => vec![format!(
                "The candidate {index} closure declares {} {count} times",
                options.module
            )],
        };
        if !interface.is_empty() {
            report.observe(
                index,
                "interface",
                Outcome::Unsupported,
                interface.join(" "),
            );
            continue;
        }
        let simulation = simulated(
            &mut session,
            &options,
            parameters,
            index,
            files,
            &root,
            None,
        )?;
        let simulation_outcome = simulation.outcome;
        report.observe(
            index,
            simulation.stage,
            simulation_outcome,
            simulation.detail,
        );
        if simulation_outcome != Outcome::Pass && simulation_outcome != Outcome::Fail {
            continue;
        }
        if simulation.stage == "build" {
            continue;
        }
        let (equivalence, detail, witness) = equivalence(
            &mut session,
            &options,
            parameters,
            index,
            &reference,
            files,
            &root,
        )?;
        report.observe(index, "equivalence", equivalence, detail);
        if let Some(witness) = witness {
            report.observe(
                index,
                "witness-replay",
                witness.replay_outcome,
                if witness.reproduced {
                    "Icarus reproduced the exact formal counterexample."
                } else {
                    "The exact formal counterexample lacks a successful concrete replay."
                },
            );
            report.witnesses.push(witness);
        }
    }
    if report.observations.is_empty() {
        report.outcome = Outcome::Unverified;
        report.detail = Some(super::sentence(
            "The request names no candidate, so no comparison exists".to_owned(),
        ));
    }
    let passed = report.outcome == Outcome::Pass
        && report
            .observations
            .iter()
            .all(|item| item.outcome == Outcome::Pass);
    if passed {
        report.detail = Some(pass_detail().to_owned());
    }
    session.finish(&report, passed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_shifts_preserve_low_word_sign_and_mask_the_count() {
        for (x, y, expected) in [
            (0xffff_ffff_7fff_ffff, 0, 0x7fff_ffff),
            (0x0000_0000_8000_0000, 0, 0xffff_ffff_8000_0000),
            (0xdead_beef_8000_0000, 31, u64::MAX),
            (0x0000_0000_8000_0000, 32, 0xffff_ffff_8000_0000),
            (0x0000_0000_8000_0000, 63, u64::MAX),
            (0x0000_0000_7fff_ffff, 31, 0),
            (0xffff_ffff_0000_0001, 64, 1),
        ] {
            assert_eq!(signed_scale_word(x, y), expected, "x={x:x}, y={y}");
        }
    }

    fn request() -> Request {
        Request {
            schema: SCHEMA,
            contract: "signed-scale".to_owned(),
            module: "signed_scale".to_owned(),
            parameters: Vec::new(),
            binding_sha256: String::new(),
            reference: vec![BundleFile {
                role: "reference".to_owned(),
                candidate_index: 0,
                name: "reference-0000.v".to_owned(),
                sha256: "a".repeat(64),
            }],
            candidate: vec![BundleFile {
                role: "candidate0".to_owned(),
                candidate_index: 0,
                name: "candidate0-0000.v".to_owned(),
                sha256: "b".repeat(64),
            }],
            trust_boundary: TRUST.to_owned(),
        }
    }

    /// A replay must reuse the parameters that the run recorded.
    #[test]
    fn a_replay_reuses_the_recorded_parameters() {
        let directory = tempfile::tempdir().unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/validation/rtl_equivalence/fixtures");
        let first = directory.path().join("first");
        let options = Options {
            common: CommonOptions {
                out: first.clone(),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 120_000,
                max_storage_mib: 2048,
                min_free_mib: 1024,
                check_lifecycle: false,
            },
            reference: Some(root.join("reference.v")),
            reference_include: Vec::new(),
            candidate: vec![root.join("candidate-parameter.v")],
            candidate_include: Vec::new(),
            module: "signed_scale".to_owned(),
            contract: "signed-scale".to_owned(),
            expect_binding_sha256: None,
            parameter: vec!["MASK=0".to_owned()],
            replay: None,
            yosys: "yosys".to_owned(),
            iverilog: "iverilog".to_owned(),
            vvp: "vvp".to_owned(),
        };
        assert!(!run(options.clone()).unwrap());
        let recorded: Value =
            serde_json::from_slice(&fs::read(first.join("report.json")).unwrap()).unwrap();
        assert_eq!(recorded["outcome"], "fail");
        assert_eq!(recorded["observations"][0]["stage"], "simulation");
        let mut replay = Options {
            reference: None,
            candidate: Vec::new(),
            parameter: Vec::new(),
            ..options.clone()
        };
        replay.common.out = directory.path().join("replay");
        replay.replay = Some(first.clone());
        assert!(!run(replay).unwrap());
        let replayed: Value =
            serde_json::from_slice(&fs::read(directory.path().join("replay/report.json")).unwrap())
                .unwrap();
        assert_eq!(replayed["outcome"], "fail");
        assert_eq!(replayed["observations"][0]["stage"], "simulation");
        assert_eq!(
            replayed["contract"]["parameters"],
            serde_json::json!(["MASK=0"])
        );
    }

    /// A repeated parameter name refuses before any tool runs.
    #[test]
    fn a_repeated_parameter_name_refuses() {
        assert_eq!(repeated_parameter(&[]), None);
        assert_eq!(repeated_parameter(&["MASK=63".to_owned()]), None);
        assert_eq!(
            repeated_parameter(&["MASK=63".to_owned(), "MASK=0".to_owned()]),
            Some("MASK".to_owned())
        );
        assert_eq!(
            repeated_parameter(&["MASK=63".to_owned(), " MASK=0".to_owned()]),
            Some("MASK".to_owned())
        );
        assert_eq!(
            repeated_parameter(&["MASK=63".to_owned(), "WIDTH=8".to_owned()]),
            None
        );
    }

    /// Each refusal and each behavioural claim keeps its own stage.
    #[test]
    /// A padded tool program name reaches the lane trimmed.
    #[test]
    fn a_padded_tool_program_name_still_runs() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/validation/rtl_equivalence/fixtures");
        let directory = tempfile::tempdir().unwrap();
        let out = directory.path().join("run");
        let options = Options {
            common: CommonOptions {
                out: out.clone(),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 120_000,
                max_storage_mib: 2048,
                min_free_mib: 1024,
                check_lifecycle: false,
            },
            reference: Some(root.join("reference.v")),
            reference_include: Vec::new(),
            candidate: vec![root.join("candidate-direct.v")],
            candidate_include: Vec::new(),
            module: "signed_scale".to_owned(),
            contract: "signed-scale".to_owned(),
            expect_binding_sha256: None,
            parameter: Vec::new(),
            replay: None,
            yosys: " yosys ".to_owned(),
            iverilog: " iverilog ".to_owned(),
            vvp: " vvp ".to_owned(),
        };
        assert!(run(options).unwrap());
        let report: Value =
            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["outcome"], "pass");
        assert_eq!(report["tools"]["yosys"]["outcome"], "pass");
    }

    /// A padded module name reaches the lane trimmed.
    #[test]
    fn a_padded_module_name_still_runs() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/validation/rtl_equivalence/fixtures");
        let directory = tempfile::tempdir().unwrap();
        let out = directory.path().join("run");
        let options = Options {
            common: CommonOptions {
                out: out.clone(),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 120_000,
                max_storage_mib: 2048,
                min_free_mib: 1024,
                check_lifecycle: false,
            },
            reference: Some(root.join("reference.v")),
            reference_include: Vec::new(),
            candidate: vec![root.join("candidate-direct.v")],
            candidate_include: Vec::new(),
            module: " signed_scale ".to_owned(),
            contract: "signed-scale".to_owned(),
            expect_binding_sha256: None,
            parameter: Vec::new(),
            replay: None,
            yosys: "yosys".to_owned(),
            iverilog: "iverilog".to_owned(),
            vvp: "vvp".to_owned(),
        };
        assert!(run(options).unwrap());
        let report: Value =
            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["request"]["module"], "signed_scale");
    }

    /// A shared parameter that no module declares is a caller argument.
    #[test]
    fn an_undeclared_shared_parameter_is_a_harness_error() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/validation/rtl_equivalence/fixtures");
        let directory = tempfile::tempdir().unwrap();
        let out = directory.path().join("run");
        let options = Options {
            common: CommonOptions {
                out: out.clone(),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 120_000,
                max_storage_mib: 2048,
                min_free_mib: 1024,
                check_lifecycle: false,
            },
            reference: Some(root.join("reference.v")),
            reference_include: Vec::new(),
            candidate: vec![root.join("candidate-direct.v")],
            candidate_include: Vec::new(),
            module: "signed_scale".to_owned(),
            contract: "signed-scale".to_owned(),
            expect_binding_sha256: None,
            parameter: vec!["MASK=63".to_owned()],
            replay: None,
            yosys: "yosys".to_owned(),
            iverilog: "iverilog".to_owned(),
            vvp: "vvp".to_owned(),
        };
        let passed = run(options).unwrap();
        assert!(!passed);
        let report: Value =
            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["outcome"], "harness_error");
        let detail = report["detail"].as_str().unwrap();
        assert!(detail.contains("not found in `lab_tb.dut"), "{detail}");
    }

    fn the_candidate_stages_keep_their_markers() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/validation/rtl_equivalence/fixtures");
        let case = |candidate: &str| -> (bool, Vec<(String, String)>, String) {
            let directory = tempfile::tempdir().unwrap();
            let out = directory.path().join("run");
            let options = Options {
                common: CommonOptions {
                    out: out.clone(),
                    toolchain: crate::PINNED_RUST.to_owned(),
                    timeout_ms: 120_000,
                    max_storage_mib: 2048,
                    min_free_mib: 1024,
                    check_lifecycle: false,
                },
                reference: Some(root.join("reference.v")),
                reference_include: Vec::new(),
                candidate: vec![root.join(format!("{candidate}.v"))],
                candidate_include: Vec::new(),
                module: "signed_scale".to_owned(),
                contract: "signed-scale".to_owned(),
                expect_binding_sha256: None,
                parameter: Vec::new(),
                replay: None,
                yosys: "yosys".to_owned(),
                iverilog: "iverilog".to_owned(),
                vvp: "vvp".to_owned(),
            };
            let passed = run(options).unwrap();
            let report: Value =
                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
            let stages: Vec<(String, String)> = report["observations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    (
                        item["stage"].as_str().unwrap().to_owned(),
                        item["outcome"].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            (
                passed,
                stages,
                report["outcome"].as_str().unwrap().to_owned(),
            )
        };
        let (passed, stages, outcome) = case("candidate-direct");
        assert!(passed);
        assert_eq!(outcome, "pass");
        assert_eq!(
            stages,
            [
                ("simulation".to_owned(), "pass".to_owned()),
                ("equivalence".to_owned(), "pass".to_owned()),
            ]
        );
        let (passed, stages, outcome) = case("candidate-broken");
        assert!(!passed);
        assert_eq!(outcome, "fail");
        assert_eq!(stages, [("build".to_owned(), "fail".to_owned())]);
        let (passed, stages, outcome) = case("reference");
        assert!(!passed);
        assert_eq!(outcome, "unsupported");
        assert_eq!(stages, [("identity".to_owned(), "unsupported".to_owned())]);
    }

    /// One closure admitted twice proves one thing twice.
    #[test]
    fn a_repeated_candidate_refuses() {
        let file = |index: usize, sha256: &str| super::super::rtl_source::BundleFile {
            role: format!("candidate{index}"),
            candidate_index: index,
            name: "candidate.v".to_owned(),
            sha256: sha256.to_owned(),
        };
        let files = [file(0, "aaa"), file(1, "aaa"), file(2, "bbb")];
        assert!(repeated_candidate(&files, 1));
        assert!(!repeated_candidate(&files, 2));
        assert!(!repeated_candidate(&files, 0));
    }

    /// A candidate with the reference bytes proves nothing.
    #[test]
    fn a_candidate_matching_the_reference_refuses() {
        let file = |name: &str, sha256: &str| super::super::rtl_source::BundleFile {
            role: "candidate0".to_owned(),
            candidate_index: 0,
            name: name.to_owned(),
            sha256: sha256.to_owned(),
        };
        assert!(same_closure(&[file("a.v", "aaa")], &[file("b.v", "aaa")]));
        assert!(same_closure(
            &[file("a.v", "aaa"), file("h.v", "bbb")],
            &[file("h.v", "bbb"), file("b.v", "aaa")]
        ));
        assert!(!same_closure(&[file("a.v", "aaa")], &[file("a.v", "ccc")]));
        assert!(!same_closure(&[file("a.v", "aaa")], &[]));
    }

    /// Valid declarations support both port syntax forms and exact module names.
    #[test]
    fn valid_declarations_keep_exact_module_names() {
        let good =
            "module signed_scale(input [63:0] x, input [63:0] y, output [63:0] out);\nendmodule\n";
        assert!(interface_reasons(good, "signed_scale").is_empty());
        let old_style = "module signed_scale(x, y, out);\n  input [63:0] x;\n  input [63:0] y;\n  output [63:0] out;\nendmodule\n";
        assert!(interface_reasons(old_style, "signed_scale").is_empty());
        let compact = "module signed_scale#(parameter MASK = 63)(input [63:0] x, input [63:0] y, output [63:0] out);\nendmodule\n";
        assert!(declares_module(compact, "signed_scale"));
        assert!(interface_reasons(compact, "signed_scale").is_empty());
        assert!(!declares_module(
            &compact.replace("signed_scale", "signed_scale_helper"),
            "signed_scale"
        ));
        assert!(declares_module(good, "signed_scale"));
        assert!(declares_module(good, "signed_scalex") == false);
        assert!(
            declares_module(
                "module signed_scale_helper(input [63:0] v);\nendmodule\n",
                "signed_scale"
            ) == false
        );
        for separator in [" ", "\t", "\n", "\r", "\r\n", "\x0c", " \t\r\n\x0c"] {
            for suffix in ["(", "\r\n(", "\x0c(", "#(parameter MASK = 63)("] {
                let source = format!(
                    "module{separator}signed_scale{suffix}input [63:0] x, input [63:0] y, output [63:0] out);\nendmodule\n"
                );
                assert!(declares_module(&source, "signed_scale"), "{source:?}");
                assert!(
                    interface_reasons(&source, "signed_scale").is_empty(),
                    "{source:?}"
                );
            }
        }
        let embedded = good.replace("signed_scale", "my_endmodule");
        assert!(declares_module(&embedded, "my_endmodule"));
        assert!(interface_reasons(&embedded, "my_endmodule").is_empty());
        for source in [
            "endmodule signed_scale(input [63:0] x);\n",
            "helpermodule signed_scale(input [63:0] x);\nendmodule\n",
            "module signed_scale$helper(input [63:0] x);\nendmodule\n",
            "module signed_scale\u{a0}(input [63:0] x);\nendmodule\n",
        ] {
            assert!(!declares_module(source, "signed_scale"), "{source:?}");
        }
    }

    /// Comments, strings, and identifier substrings do not mark module bounds.
    #[test]
    fn module_bounds_ignore_non_keyword_text() {
        let good =
            "module signed_scale(input [63:0] x, input [63:0] y, output [63:0] out);\nendmodule\n";
        for source in [
            good.replace(
                "signed_scale(",
                "signed_scale#(parameter endmodule_count = 0)(",
            ),
            good.replace(
                "signed_scale(",
                "signed_scale#(parameter count_endmodule = 0)(",
            ),
            good.replace(
                "signed_scale(",
                r#"signed_scale#(parameter LABEL = "endmodule")("#,
            ),
            good.replace(
                "signed_scale(",
                r#"signed_scale#(parameter LABEL = "quote\"endmodule")("#,
            ),
            good.replace(
                "signed_scale(",
                r#"signed_scale#(parameter LABEL = "slash\\endmodule")("#,
            ),
            good.replace(
                "signed_scale(",
                r"signed_scale#(parameter \endmodule_parameter = 0)(",
            ),
            good.replace(
                "module signed_scale(",
                "module/* boundary */signed_scale/* boundary */(",
            ),
            good.replace(
                "signed_scale(",
                "signed_scale#(/*\nendmodule\n*/parameter MASK = 63)(",
            ),
            format!("// module signed_scale(input [7:0] x); endmodule\n{good}"),
            format!("/* module signed_scale(input [7:0] x); endmodule */\n{good}"),
            format!("/* banner */ {}", good.replace('\n', " ")),
            format!("/* \u{3bb} endmodule */\n{good}"),
            good.replace("signed_scale(", r#"signed_scale#(parameter LABEL = "/*")("#)
                .replace('\n', " "),
            good.replace("signed_scale(", r#"signed_scale#(parameter LABEL = "//")("#)
                .replace('\n', " "),
            good.replace("module signed_scale(", r"module \signed_scale ("),
            good.replace("module signed_scale(", "module \\signed_scale\t("),
            good.replace(
                "module signed_scale(",
                r"module \signed_scale /* boundary */(",
            ),
        ] {
            for module in ["signed_scale", r"\signed_scale"] {
                assert!(declares_module(&source, module), "{module}: {source:?}");
                assert!(
                    interface_reasons(&source, module).is_empty(),
                    "{module}: {source:?}"
                );
            }
        }
        for source in [
            "// module signed_scale(input [63:0] x); endmodule\n",
            "/* module signed_scale(input [63:0] x); endmodule */",
            "/* module signed_scale(input [63:0] x); endmodule",
            r#""module signed_scale(input [63:0] x); endmodule""#,
            r#""module signed_scale"#,
            r#"module helper#(parameter LABEL = "module signed_scale")(); endmodule"#,
            r"module helper#(parameter \module signed_scale = 0)(); endmodule",
            r"module \signed_scale_helper (input [63:0] x); endmodule",
            r"module \signed_scalex (input [63:0] x); endmodule",
            r"\module signed_scale(input [63:0] x); endmodule",
        ] {
            for module in ["signed_scale", r"\signed_scale"] {
                assert!(!declares_module(source, module), "{module}: {source:?}");
            }
        }
    }

    /// A shared parameter needs one name and one value.
    #[test]
    fn a_malformed_parameter_refuses() {
        assert!(parameter_problems(&[]).is_empty());
        assert!(parameter_problems(&["MASK=63".to_owned()]).is_empty());
        assert_eq!(
            parameter_problems(&["WIDTH".to_owned()]),
            ["WIDTH".to_owned()]
        );
        assert_eq!(
            parameter_problems(&["WIDTH=".to_owned()]),
            ["WIDTH=".to_owned()]
        );
        assert_eq!(parameter_problems(&["=3".to_owned()]), ["=3".to_owned()]);
    }

    fn a_binding_tracks_sources_parameters_and_the_contract() {
        let base = binding(&request()).unwrap();
        let mut changed = request();
        changed.candidate[0].sha256 = "c".repeat(64);
        assert_ne!(base, binding(&changed).unwrap());
        let mut changed = request();
        changed.parameters.push("MASK=63".to_owned());
        assert_ne!(base, binding(&changed).unwrap());
        let mut changed = request();
        changed.module = "another_top".to_owned();
        assert_ne!(base, binding(&changed).unwrap());
    }

    #[test]
    fn the_hdl_pilot_receipt_matches_its_fixtures() -> Result<()> {
        use sha2::{Digest, Sha256};

        fn sha256_hex(bytes: &[u8]) -> String {
            let mut hasher = Sha256::new();
            hasher.update(bytes);
            format!("{:x}", hasher.finalize())
        }

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/ast_grep_hdl");
        let receipt: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("receipt.json"))?)?;
        assert_eq!(receipt["outcome"], "pass");
        assert_eq!(
            receipt["reference"]["sha256"],
            sha256_hex(&std::fs::read(root.join("reference.sv"))?)
        );
        assert_eq!(
            receipt["candidate"]["sha256"],
            sha256_hex(&std::fs::read(root.join("candidate.sv"))?)
        );
        assert_eq!(
            receipt["rule"]["sha256"],
            sha256_hex(&std::fs::read(root.join("rules/shift-mask.yml"))?)
        );
        for (name, entry) in receipt["fixtures"]
            .as_object()
            .expect("The receipt has fixture records")
        {
            let path = entry["path"].as_str().expect("A fixture has a path");
            assert_eq!(
                entry["sha256"],
                sha256_hex(&std::fs::read(root.join(path))?),
                "{name}"
            );
        }
        for name in [
            "logical_shift",
            "wrong_mask",
            "outside_vectors",
            "x_output",
        ] {
            let path = receipt["controls"][name]["path"]
                .as_str()
                .expect("A control has a path");
            assert_eq!(
                receipt["controls"][name]["sha256"],
                sha256_hex(&std::fs::read(root.join(path))?),
                "{name}"
            );
        }
        let header = receipt["header_control"]["path"]
            .as_str()
            .expect("The header rule has a path");
        assert_eq!(
            receipt["header_control"]["sha256"],
            sha256_hex(&std::fs::read(root.join(header))?)
        );
        let unsupported = receipt["unsupported_controls"]
            .as_array()
            .expect("The receipt has unsupported controls");
        assert_eq!(unsupported.len(), 3);
        assert!(unsupported
            .iter()
            .all(|control| control["outcome"] == "rejected"));
        Ok(())
    }

    #[test]
    fn the_signed_reference_uses_twos_complement_shift_masking() {
        assert_eq!(signed_scale(u64::MAX, 1), u64::MAX);
        assert_eq!(signed_scale(u64::MAX, 63), u64::MAX);
        assert_eq!(signed_scale(1 << 63, 1), 13_835_058_055_282_163_712);
        assert_eq!(signed_scale(5, 64), 5);
        assert_eq!(signed_scale(5, 65), 2);
    }
}
