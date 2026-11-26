//! Synthesize admitted combinational RTL and retain comparable measurements.
//!
//! One pinned Yosys `synth` flow maps the candidate to generic cells.
//! The retained netlist is simulated with the same concrete vectors.
//! A Yosys miter checks the admitted RTL against the mapped netlist.
//! Generic cell counts are measurements. Mapped site use, routed timing,
//! and power stay unsupported because this profile pins no part or cell library.

use super::rtl_equivalence::{
    declares_module, inputs, interface_reasons, parameter_problems, repeated_candidate,
    repeated_parameter, same_closure, signed_scale, testbench,
};
use super::rtl_source::{
    BundleFile, BundleRoot, binding as digest_binding, retained_files, source_copy,
};
use super::{CommonOptions, Outcome, Session, find_tool, hash_file};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

pub(super) const SCHEMA: u32 = 1;
pub(super) const PROFILE: &str = "synthesized-netlist-v1";
pub(super) const TARGET: &str = "yosys-generic-synth-v1";
const TRUST: &str = "Yosys mapped the supplied RTL to generic internal cells, and the netlist passed simulation and a SAT miter. This is not a silicon, FPGA-bitstream, or timing proof. It is not a Lean or HOL kernel proof.";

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
    /// Top module name in every source closure.
    #[arg(long, default_value = "signed_scale")]
    pub module: String,
    /// Frozen scalar contract.
    #[arg(long, default_value = "signed-scale", value_parser = ["signed-scale"])]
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
    target: String,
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

/// One measurement at its actual stage.
#[derive(Debug, Serialize)]
struct Measurement {
    candidate: usize,
    metric: String,
    stage: String,
    outcome: Outcome,
    value: Option<u64>,
    source: String,
    detail: String,
}

#[derive(Debug, Serialize)]
struct Netlist {
    candidate: usize,
    file: String,
    sha256: String,
    script: String,
    cells: u64,
    wires: u64,
    cell_types: Value,
    elapsed_ms: u128,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    target: &'static str,
    request: Value,
    contract: Value,
    tools: Value,
    netlists: Vec<Netlist>,
    observations: Vec<Observation>,
    measurements: Vec<Measurement>,
    replay_of: Option<PathBuf>,
    netlist_variation: Option<Value>,
    outcome: Outcome,
    /// The first cause, so a reader of the top level sees it.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    trust_boundary: &'static str,
}

impl Report {
    fn observe(
        &mut self,
        candidate: usize,
        stage: &str,
        outcome: Outcome,
        detail: impl Into<String>,
    ) {
        let detail = detail.into();
        if outcome != Outcome::Pass && self.detail.is_none() {
            self.detail = Some(super::sentence(detail.clone()));
        }
        self.observations.push(Observation {
            candidate,
            stage: stage.to_owned(),
            outcome,
            detail,
        });
        if outcome != Outcome::Pass
            && (self.outcome == Outcome::Pass || self.outcome == Outcome::Unverified)
        {
            self.outcome = outcome;
        }
    }

    /// Record one explicit unsupported measurement, which never passes as support.
    fn unsupported(
        &mut self,
        candidate: usize,
        metric: &str,
        stage: &str,
        detail: impl Into<String>,
    ) {
        self.measurements.push(Measurement {
            candidate,
            metric: metric.to_owned(),
            stage: stage.to_owned(),
            outcome: Outcome::Unsupported,
            value: None,
            source: "The pinned profile does not name this metric.".to_owned(),
            detail: detail.into(),
        });
    }
}

/// A synthesis failure names either a candidate defect or an engine error.
fn synthesis_outcome(output: &ProcessOutput) -> Outcome {
    if output.status == ProcessStatus::Success {
        return Outcome::Pass;
    }
    if output.stderr.contains("problems in 'check -assert'") {
        return Outcome::Fail;
    }
    if output.stderr.contains("is not part of the design") {
        return Outcome::Fail;
    }
    if output.stderr.contains("ERROR:") {
        return Outcome::HarnessError;
    }
    Outcome::from_process(output)
}

fn binding(request: &Request) -> Result<String> {
    digest_binding(&json!({
        "schema": request.schema,
        "contract": request.contract,
        "module": request.module,
        "parameters": request.parameters,
        "target": request.target,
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
    ensure!(
        request.target == TARGET,
        "The retained request target is {}, not {TARGET}",
        request.target
    );
    let problems = super::rtl_equivalence::parameter_problems(&request.parameters);
    ensure!(
        problems.is_empty(),
        "The retained parameter {} is not a valid NAME=VALUE entry",
        problems[0]
    );
    if let Some(name) = super::rtl_equivalence::repeated_parameter(&request.parameters) {
        anyhow::bail!("The retained parameter name {name} repeats");
    }
    root.verify_sources(&request.reference, &request.candidate)?;
    Ok(request)
}

/// Locate the Yosys simulation models for its internal cells.
fn simcells(yosys: &Path) -> Result<PathBuf> {
    let prefix = yosys
        .parent()
        .and_then(Path::parent)
        .context("The Yosys binary needs a prefix directory")?;
    for candidate in [
        prefix.join("share/yosys/simcells.v"),
        prefix.join("lib/yosys/simcells.v"),
    ] {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    anyhow::bail!("The Yosys installation has no simcells.v, so the netlist cannot run in Icarus")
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
    let yosys = find_tool(&options.yosys).context("Find the yosys tool")?;
    let models = simcells(&yosys)?;
    tools.insert(
        "simcells".to_owned(),
        json!({
            "path": models,
            "sha256": hash_file(&models)?,
            "role": "Yosys simulation models for internal cells",
        }),
    );
    Ok(Value::Object(tools))
}

/// Synthesize one candidate and retain its mapped netlist and counts.
fn synthesize(
    session: &mut Session,
    options: &Options,
    parameters: &[String],
    candidate: usize,
    files: &[PathBuf],
    directory: &Path,
) -> Result<(Netlist, Outcome, String)> {
    use std::fmt::Write;
    let script = directory.join(format!("synth-{candidate}.ys"));
    let netlist = directory.join(format!("netlist-{candidate}.v"));
    let stats = directory.join(format!("stat-{candidate}.json"));
    let mut text = String::new();
    for path in files {
        writeln!(text, "read_verilog {}", path.display()).unwrap();
    }
    writeln!(text, "hierarchy -check -top {}", options.module).unwrap();
    for parameter in parameters {
        let (name, value) = super::rtl_equivalence::parameter_binding(parameter)
            .with_context(|| format!("The parameter {parameter} has no value"))?;
        writeln!(text, "chparam -set {name} {value} {}", options.module).unwrap();
    }
    writeln!(text, "synth -top {} -flatten", options.module).unwrap();
    text.push_str("check -assert\n");
    writeln!(text, "tee -o {} stat -json", stats.display()).unwrap();
    writeln!(text, "write_verilog -noattr -noexpr {}", netlist.display()).unwrap();
    fs::write(&script, &text)?;
    let start = Instant::now();
    let mut command = Command::new(&options.yosys);
    command.args(["-q", "-s"]).arg(&script);
    let output = session.run(&format!("candidate-{candidate}-synthesis"), &mut command)?;
    let elapsed = start.elapsed().as_millis();
    let outcome = synthesis_outcome(&output);
    if outcome != Outcome::Pass {
        return Ok((
            Netlist {
                candidate,
                file: String::new(),
                sha256: String::new(),
                script: text,
                cells: 0,
                wires: 0,
                cell_types: json!({}),
                elapsed_ms: elapsed,
            },
            outcome,
            match output
                .stderr
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
            {
                Some(line) => format!("Yosys synthesis failed: {line}"),
                None => format!(
                    "Yosys synthesis stopped with {}, and it captured no message",
                    output.status.label()
                ),
            },
        ));
    }
    ensure!(
        netlist.is_file() && stats.is_file(),
        "The synthesis flow produced no netlist or count record"
    );
    let netlist_text = fs::read_to_string(&netlist)?;
    ensure!(
        !netlist_text.contains("blackbox") && !netlist_text.contains("$unknown"),
        "The mapped netlist has an unresolved black box or unknown cell"
    );
    let stats: Value = serde_json::from_slice(&fs::read(&stats)?)
        .with_context(|| format!("Decode {}", stats.display()))?;
    let cells = stats
        .pointer("/design/num_cells")
        .and_then(Value::as_u64)
        .context("The synthesis count record has no cell total")?;
    let wires = stats
        .pointer("/design/num_wires")
        .and_then(Value::as_u64)
        .context("The synthesis count record has no wire total")?;
    let mut cell_types = serde_json::Map::new();
    if let Some(modules) = stats.get("modules").and_then(Value::as_object) {
        for module in modules.values() {
            if let Some(counts) = module.get("num_cells_by_type").and_then(Value::as_object) {
                for (name, count) in counts {
                    let value = count.as_u64().unwrap_or(0);
                    let entry = cell_types.entry(name.clone()).or_insert_with(|| json!(0));
                    *entry = json!(entry.as_u64().unwrap_or(0) + value);
                }
            }
        }
    }
    Ok((
        Netlist {
            candidate,
            file: format!("netlist-{candidate}.v"),
            sha256: hash_file(&netlist)?,
            script: text,
            cells,
            wires,
            cell_types: Value::Object(cell_types),
            elapsed_ms: elapsed,
        },
        Outcome::Pass,
        format!("Yosys mapped the candidate to {cells} cells and {wires} wires."),
    ))
}

/// Prove the admitted RTL and the mapped netlist equivalent on every input.
fn netlist_equivalence(
    session: &mut Session,
    options: &Options,
    parameters: &[String],
    candidate: usize,
    reference: &[PathBuf],
    netlist: &Path,
    directory: &Path,
) -> Result<(Outcome, String)> {
    use std::fmt::Write;
    let script = directory.join(format!("equivalence-{candidate}.ys"));
    let mut text = String::new();
    for path in reference {
        writeln!(text, "read_verilog {}", path.display()).unwrap();
    }
    for parameter in parameters {
        let (name, value) = super::rtl_equivalence::parameter_binding(parameter)
            .with_context(|| format!("The parameter {parameter} has no value"))?;
        writeln!(text, "chparam -set {name} {value} {}", options.module).unwrap();
    }
    writeln!(text, "prep -top {} -flatten", options.module).unwrap();
    writeln!(text, "rename {} gold", options.module).unwrap();
    text.push_str("design -stash gold\ndesign -reset\n");
    writeln!(text, "read_verilog -icells {}", netlist.display()).unwrap();
    writeln!(text, "prep -top {} -flatten", options.module).unwrap();
    writeln!(text, "rename {} gate", options.module).unwrap();
    text.push_str(
        "design -stash gate\ndesign -copy-from gold -as gold gold\ndesign -copy-from gate -as gate gate\nequiv_make gold gate equiv\nhierarchy -top equiv\nequiv_simple\nequiv_status -assert\n",
    );
    fs::write(&script, &text)?;
    let mut command = Command::new(&options.yosys);
    command.args(["-q", "-s"]).arg(&script);
    let output = session.run(
        &format!("candidate-{candidate}-netlist-equivalence"),
        &mut command,
    )?;
    Ok(match Outcome::from_process(&output) {
        Outcome::Pass => (
            Outcome::Pass,
            "Yosys proved the admitted RTL and the mapped netlist equivalent on every input valuation under generic cell semantics.".to_owned(),
        ),
        Outcome::Fail if !super::rtl_equivalence::unproven_cells(&output.stderr) => (
            Outcome::HarnessError,
            format!(
                "Yosys could not elaborate the request: {}",
                output.stderr.trim()
            ),
        ),
        outcome => (
            outcome,
            format!(
                "Yosys did not prove the netlist equivalence: {}",
                output.stderr.trim()
            ),
        ),
    })
}

/// Simulate the retained netlist with the frozen concrete vectors.
fn netlist_simulation(
    session: &mut Session,
    options: &Options,
    candidate: usize,
    netlist: &Path,
    models: &Path,
    directory: &Path,
) -> Result<(Outcome, String)> {
    let bench = directory.join(format!("testbench-{candidate}.v"));
    // Synthesis already applied each parameter, so the netlist declares none.
    fs::write(&bench, testbench(&options.module, &[]))?;
    let artifact = directory.join(format!("netlist-{candidate}.vvp"));
    let mut compile = Command::new(&options.iverilog);
    compile
        .args(["-g2012", "-o"])
        .arg(&artifact)
        .arg(netlist)
        .arg(models)
        .arg(&bench);
    let output = session.run(
        &format!("candidate-{candidate}-netlist-build"),
        &mut compile,
    )?;
    let outcome = Outcome::from_process(&output);
    if outcome != Outcome::Pass {
        let stderr = output.stderr.trim();
        let outcome = if super::rtl_equivalence::undeclared_parameter(stderr) {
            Outcome::HarnessError
        } else {
            outcome
        };
        return Ok((
            outcome,
            format!("Icarus did not build the netlist: {stderr}"),
        ));
    }
    let mut execute = Command::new(&options.vvp);
    execute.arg(&artifact);
    let output = session.run(
        &format!("candidate-{candidate}-netlist-simulation"),
        &mut execute,
    )?;
    let outcome = Outcome::from_process(&output);
    if outcome != Outcome::Pass {
        return Ok((
            outcome,
            format!("vvp did not execute the netlist: {}", output.stderr.trim()),
        ));
    }
    let expected = inputs()
        .into_iter()
        .map(|(x, y)| signed_scale(x, y))
        .collect::<Vec<_>>();
    let decoded = crate::source_backend::parse_values(&output.stdout, expected.len())
        .map_err(|error| anyhow::anyhow!("The netlist output is malformed: {error:#}"))?;
    if decoded != expected {
        let index = decoded
            .iter()
            .zip(&expected)
            .position(|(actual, expected)| actual != expected)
            .unwrap_or(0);
        return Ok((
            Outcome::Fail,
            format!(
                "Retained-netlist simulation mismatch at input {:?}: expected {}, observed {}.",
                inputs()[index],
                expected[index],
                decoded[index]
            ),
        ));
    }
    Ok((
        Outcome::Pass,
        format!(
            "The retained netlist agreed on all {} boundary inputs.",
            expected.len()
        ),
    ))
}

pub fn run(mut options: Options) -> Result<bool> {
    ensure!(
        !options.module.trim().is_empty(),
        "The --module name needs a nonempty value"
    );
    options.module = options.module.trim().to_owned();
    for program in [&mut options.yosys, &mut options.iverilog, &mut options.vvp] {
        *program = program.trim().to_owned();
    }
    let mut session = options.common.session()?;
    let replay_of = options.replay.clone();
    let retained_root = options.replay.as_deref().map(BundleRoot::new).transpose()?;
    let (request, reference, candidate_files) = if let Some(bundle) = &retained_root {
        let request = request_for(bundle)?;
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
                .context("Pass --reference to name the reference source path")?]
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
            super::rtl_equivalence::shown(&problems[0])
        );
        if let Some(name) = repeated_parameter(&options.parameter) {
            anyhow::bail!("A shared parameter name repeats: {name}");
        }
        let request = Request {
            schema: SCHEMA,
            contract: options.contract.clone(),
            module: options.module.clone(),
            parameters: options.parameter.clone(),
            target: TARGET.to_owned(),
            binding_sha256: String::new(),
            reference: retained_files(&session.root, "reference", 0, &reference_paths)?,
            candidate: candidate_files,
            trust_boundary: TRUST.to_owned(),
        };
        let request = Request {
            binding_sha256: binding(&request)?,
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
        target: TARGET,
        request: serde_json::to_value(&request)?,
        contract: json!({
            "id": request.contract,
            "reference": "Rust bit-vector signed two's complement right shift.",
            "module": request.module,
            "ports": "64-bit x, 64-bit y, 64-bit out",
            "domain": "All 2^128 input valuations.",
            "parameters": request.parameters,
            "cell_model": "Generic Yosys internal cells after `synth` and `abc` mapping. No characterized library.",
            "constraints": "None. This profile declares no clock, area, or timing constraint.",
            "implementation_seed": "None. Yosys synthesis is deterministic for the pinned tool.",
            "replay_prerequisites": ["yosys", "iverilog", "vvp"],
            "simulation_inputs": inputs().len(),
        }),
        tools: json!({}),
        netlists: Vec::new(),
        observations: Vec::new(),
        measurements: Vec::new(),
        replay_of,
        netlist_variation: None,
        outcome: Outcome::Unverified,
        detail: None,
        trust_boundary: TRUST,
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
    let parameters = request.parameters.clone();
    for (index, files) in candidate_files.iter().enumerate() {
        let directory = root.join(format!("candidate{index}"));
        fs::create_dir_all(&directory)?;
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
            0 => vec![format!("The closure declares no module {}", options.module)],
            _ => vec![format!("The closure declares {} twice", options.module)],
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
        let (netlist, outcome, detail) = synthesize(
            &mut session,
            &options,
            &parameters,
            index,
            files,
            &directory,
        )?;
        report.observe(index, "synthesis", outcome, detail);
        if outcome != Outcome::Pass {
            continue;
        }
        report.measurements.push(Measurement {
            candidate: index,
            metric: "generic-cells".to_owned(),
            stage: "generic-synthesis".to_owned(),
            outcome: Outcome::Pass,
            value: Some(netlist.cells),
            source: format!(
                "The Yosys `stat` pass after `synth -top {} -flatten`.",
                options.module
            ),
            detail: "Cell count after generic mapping. It is not mapped site use or silicon area."
                .to_owned(),
        });
        report.measurements.push(Measurement {
            candidate: index,
            metric: "generic-wires".to_owned(),
            stage: "generic-synthesis".to_owned(),
            outcome: Outcome::Pass,
            value: Some(netlist.wires),
            source: format!(
                "The Yosys `stat` pass after `synth -top {} -flatten`.",
                options.module
            ),
            detail: "Wire count after generic mapping.".to_owned(),
        });
        for (metric, detail) in [
            (
                "mapped-site-use",
                "No FPGA part or characterized cell library is pinned, so this profile names no site use.",
            ),
            (
                "routed-timing",
                "No place-and-route flow or static timing tool with complete constraints is pinned.",
            ),
            ("power-estimate", "No power-estimate flow is pinned."),
        ] {
            report.unsupported(index, metric, "implementation", detail);
        }
        let netlist_path = directory.join(&netlist.file);
        report.netlists.push(netlist);
        let models = simcells(&find_tool(&options.yosys).context("Find the yosys tool")?)?;
        let (simulation, detail) = netlist_simulation(
            &mut session,
            &options,
            index,
            &netlist_path,
            &models,
            &directory,
        )?;
        report.observe(index, "netlist-simulation", simulation, detail);
        if simulation != Outcome::Pass {
            continue;
        }
        let (equivalence, detail) = netlist_equivalence(
            &mut session,
            &options,
            &parameters,
            index,
            &reference,
            &netlist_path,
            &directory,
        )?;
        report.observe(index, "netlist-equivalence", equivalence, detail);
    }
    if report.observations.is_empty() {
        report.outcome = Outcome::Unverified;
        report.detail = Some(super::sentence(
            "The request names no candidate, so no comparison exists".to_owned(),
        ));
    }
    session.write("synthesis.json", &report)?;
    if let Some(root) = &retained_root {
        let mut variation = Vec::new();
        if let Ok(path) = root.file("synthesis.json")
            && let Ok(bytes) = fs::read(path)
            && let Ok(retained) = serde_json::from_slice::<Value>(&bytes)
            && let Some(files) = retained.get("netlists").and_then(Value::as_array)
        {
            for netlist in &report.netlists {
                if let Some(retained) = files
                    .iter()
                    .find(|item| {
                        item.get("candidate").and_then(Value::as_u64)
                            == Some(netlist.candidate as u64)
                    })
                    .and_then(|item| item.get("sha256"))
                    .and_then(Value::as_str)
                {
                    variation.push(json!({
                        "candidate": netlist.candidate,
                        "retained_sha256": retained,
                        "fresh_sha256": netlist.sha256,
                        "identical": retained == netlist.sha256,
                    }));
                }
            }
        }
        report.netlist_variation = Some(Value::Array(variation));
        session.write("synthesis.json", &report)?;
    }
    let passed = report.outcome == Outcome::Pass
        && report
            .observations
            .iter()
            .all(|item| item.outcome == Outcome::Pass);
    if passed {
        report.detail = Some(pass_detail(&report.observations));
    }
    session.finish(&report, passed)
}

/// The pass sentence names the stages, the counts, and the unsupported metrics.
fn pass_detail(observations: &[Observation]) -> String {
    let stages: Vec<&str> = observations
        .iter()
        .map(|observation| observation.stage.as_str())
        .collect();
    format!(
        "Every candidate passed {} stages: {}. The site use, routed timing, and power estimate stay unsupported.",
        stages.len(),
        stages.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first failing observation reaches the top level.
    #[test]
    fn the_first_failing_observation_reaches_the_top_level() {
        let mut report = Report {
            schema: 1,
            profile: "test",
            target: "test",
            request: serde_json::json!({}),
            contract: serde_json::json!({}),
            tools: serde_json::json!({}),
            netlists: Vec::new(),
            observations: Vec::new(),
            measurements: Vec::new(),
            replay_of: None,
            netlist_variation: None,
            outcome: Outcome::Unverified,
            detail: None,
            trust_boundary: "test",
        };
        report.observe(0, "interface", Outcome::Unsupported, "no module");
        report.observe(1, "synthesis", Outcome::Fail, "also absent");
        assert_eq!(report.detail.as_deref(), Some("no module."));
        assert_eq!(report.observations[0].candidate, 0);
        assert_eq!(report.observations[0].stage, "interface");
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["detail"], "no module.");
    }

    /// A synthesis failure names either a candidate defect or an engine error.
    #[test]
    fn a_synthesis_failure_keeps_its_cause() {
        fn output(status: ProcessStatus, stderr: &str) -> ProcessOutput {
            ProcessOutput {
                peak_group_rss_bytes: None,
                termination: crate::process::ProcessTermination::unknown(
                    crate::process::UnknownTermination::Unavailable,
                ),
                status,
                exit_code: None,
                stdout_utf8: Some(true),
                stderr_utf8: Some(true),
                stdout_raw: None,
                stderr_raw: None,
                stdout: String::new(),
                stderr: stderr.to_owned(),
                elapsed_ms: 0,
            }
        }
        let defect = "Warning: found logic loop\nERROR: Found 64 problems in 'check -assert'.";
        assert_eq!(
            synthesis_outcome(&output(ProcessStatus::Failure, defect)),
            Outcome::Fail
        );
        let incomplete = "ERROR: Module `\\absent_shifter' referenced in module `\\signed_scale' is not part of the design.";
        assert_eq!(
            synthesis_outcome(&output(ProcessStatus::Failure, incomplete)),
            Outcome::Fail
        );
        let engine = "ERROR: Module `nope' not found!";
        assert_eq!(
            synthesis_outcome(&output(ProcessStatus::Failure, engine)),
            Outcome::HarnessError
        );
        assert_eq!(
            synthesis_outcome(&output(ProcessStatus::Success, "")),
            Outcome::Pass
        );
        assert_eq!(
            synthesis_outcome(&output(ProcessStatus::Timeout, "no error marker")),
            Outcome::Timeout
        );
    }

    fn request() -> Request {
        Request {
            schema: SCHEMA,
            contract: "signed-scale".to_owned(),
            module: "signed_scale".to_owned(),
            parameters: Vec::new(),
            target: TARGET.to_owned(),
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

    use std::path::PathBuf;
    use tempfile::TempDir;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/validation/rtl_synthesis/fixtures")
    }

    fn options(out: PathBuf, candidates: &[&str]) -> Options {
        Options {
            common: CommonOptions {
                out,
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 120_000,
                max_storage_mib: 2048,
                min_free_mib: 1024,
                check_lifecycle: false,
            },
            reference: Some(fixtures().join("reference.v")),
            reference_include: Vec::new(),
            candidate: candidates
                .iter()
                .map(|name| fixtures().join(format!("{name}.v")))
                .collect(),
            candidate_include: Vec::new(),
            module: "signed_scale".to_owned(),
            contract: "signed-scale".to_owned(),
            expect_binding_sha256: None,
            parameter: Vec::new(),
            replay: None,
            yosys: "yosys".to_owned(),
            iverilog: "iverilog".to_owned(),
            vvp: "vvp".to_owned(),
        }
    }

    fn load(path: &Path) -> Value {
        serde_json::from_slice(&fs::read(path.join("report.json")).unwrap()).unwrap()
    }

    /// A shared parameter reaches the netlist simulation.
    #[test]
    fn a_shared_parameter_reaches_the_netlist_simulation() {
        let temp = TempDir::new().unwrap();
        let mut selected = options(temp.path().join("run"), &["candidate-parameter"]);
        selected.parameter = vec!["MASK=0".to_owned()];
        assert!(!run(selected).unwrap());
        let report = load(&temp.path().join("run"));
        assert_eq!(report["outcome"], "fail");
        let detail = report["detail"].as_str().unwrap();
        assert!(
            detail.contains("Retained-netlist simulation mismatch at input (1, 1)"),
            "{detail}"
        );
    }

    /// Two equivalent candidates synthesize, simulate, and prove equivalence.
    #[test]
    fn equivalent_candidates_synthesize_and_retain_measurements() {
        let temp = TempDir::new().unwrap();
        let selected = options(
            temp.path().join("pass"),
            &["candidate-direct", "candidate-mask"],
        );
        assert!(run(selected).unwrap());
        let report = load(&temp.path().join("pass"));
        assert_eq!(report["outcome"], "pass");
        assert_eq!(report["passed"], true);
        assert_eq!(report["target"], TARGET);
        assert_eq!(report["netlists"].as_array().unwrap().len(), 2);
        for netlist in report["netlists"].as_array().unwrap() {
            assert!(netlist["sha256"].as_str().unwrap().len() == 64);
            assert!(netlist["cells"].as_u64().unwrap() > 0);
            assert!(netlist["wires"].as_u64().unwrap() > 0);
            assert!(netlist["script"].as_str().unwrap().contains("synth -top"));
            assert!(netlist["cell_types"].is_object());
        }
        let stages = report["observations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["stage"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            stages,
            [
                "synthesis",
                "netlist-simulation",
                "netlist-equivalence",
                "synthesis",
                "netlist-simulation",
                "netlist-equivalence",
            ]
        );
        assert!(
            report["observations"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["outcome"] == "pass")
        );
        let measurements = report["measurements"].as_array().unwrap();
        for metric in ["generic-cells", "generic-wires"] {
            let item = measurements
                .iter()
                .find(|item| item["metric"] == metric)
                .unwrap();
            assert_eq!(item["outcome"], "pass");
            assert_eq!(item["stage"], "generic-synthesis");
            assert!(item["value"].as_u64().unwrap() > 0);
        }
        for metric in ["mapped-site-use", "routed-timing", "power-estimate"] {
            for item in measurements.iter().filter(|item| item["metric"] == metric) {
                assert_eq!(item["outcome"], "unsupported");
                assert!(item["value"].is_null());
                assert!(item["source"].is_string());
            }
        }
        let contract = &report["contract"];
        assert!(
            contract["cell_model"]
                .as_str()
                .unwrap()
                .contains("Generic Yosys internal cells")
        );
        assert!(contract["constraints"].as_str().unwrap().contains("None"));
        let models = &report["tools"]["simcells"];
        assert!(models["sha256"].as_str().unwrap().len() == 64);
        assert_eq!(report["netlist_variation"], Value::Null);
    }

    /// Wrong, black-box, and looping candidates cannot enter the comparison.
    #[test]
    fn candidate_controls_fail_at_their_own_stage() {
        for (candidate, stage, outcome) in [
            ("bad-signedness", "netlist-simulation", "fail"),
            ("bad-shift-mask", "netlist-simulation", "fail"),
            ("bad-outside-vectors", "netlist-equivalence", "fail"),
            ("blackbox", "synthesis", "fail"),
            ("loop", "synthesis", "fail"),
        ] {
            let temp = TempDir::new().unwrap();
            let out = temp.path().join(candidate);
            assert!(
                !run(options(out.clone(), &[candidate])).unwrap(),
                "{candidate}"
            );
            let report = load(&out);
            let observations = report["observations"].as_array().unwrap();
            let last = observations.last().unwrap();
            assert_eq!(last["stage"], stage, "{candidate}");
            assert_eq!(last["outcome"], outcome, "{candidate}");
            assert_eq!(report["passed"], false, "{candidate}");
            assert_eq!(report["outcome"], outcome, "{candidate}");
        }
    }

    /// A fresh replay reruns the flow and reports netlist digests.
    #[test]
    fn a_replay_reruns_the_flow_and_reports_digest_variation() {
        let temp = TempDir::new().unwrap();
        let first = temp.path().join("first");
        assert!(run(options(first.clone(), &["candidate-direct"])).unwrap());
        let retained = load(&first);
        let mut replay = options(temp.path().join("replay"), &[]);
        replay.reference = None;
        replay.candidate = Vec::new();
        replay.replay = Some(first.clone());
        assert!(run(replay).unwrap());
        let report = load(&temp.path().join("replay"));
        assert_eq!(report["outcome"], "pass");
        let row = &report["netlist_variation"].as_array().unwrap()[0];
        assert_eq!(row["identical"], true);
        assert_eq!(
            row["retained_sha256"],
            retained["netlists"][0]["sha256"].clone()
        );
        let tampered = temp.path().join("tampered");
        let temp2 = TempDir::new().unwrap();
        copy_tree(&first, &tampered);
        fs::write(
            tampered.join("source/candidate0/candidate0-0000.v"),
            "module signed_scale(input [63:0] x, input [63:0] y, output [63:0] out); assign out = x; endmodule\n",
        )
        .unwrap();
        let mut replay = options(temp2.path().join("replay"), &[]);
        replay.reference = None;
        replay.candidate = Vec::new();
        replay.replay = Some(tampered);
        assert!(run(replay).is_err());
    }

    /// A caller-supplied binding refuses a changed closure.
    #[test]
    fn a_changed_binding_refuses_the_request() {
        let temp = TempDir::new().unwrap();
        let first = temp.path().join("first");
        assert!(run(options(first.clone(), &["candidate-direct"])).unwrap());
        let request: Value =
            serde_json::from_slice(&fs::read(first.join("request.json")).unwrap()).unwrap();
        let mut selected = options(temp.path().join("second"), &["candidate-direct"]);
        selected.expect_binding_sha256 = Some("0".repeat(64));
        assert!(run(selected).is_err());
        let mut selected = options(temp.path().join("third"), &["candidate-direct"]);
        selected.expect_binding_sha256 =
            Some(request["binding_sha256"].as_str().unwrap().to_owned());
        assert!(run(selected).unwrap());
    }

    fn copy_tree(source: &Path, destination: &Path) {
        fs::create_dir_all(destination).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let target = destination.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), &target).unwrap();
            }
        }
    }

    #[test]
    fn a_binding_tracks_sources_parameters_and_the_target() {
        let base = binding(&request()).unwrap();
        let mut changed = request();
        changed.candidate[0].sha256 = "c".repeat(64);
        assert_ne!(base, binding(&changed).unwrap());
        let mut changed = request();
        changed.parameters.push("WIDTH=64".to_owned());
        assert_ne!(base, binding(&changed).unwrap());
        let mut changed = request();
        changed.target = "another-flow".to_owned();
        assert_ne!(base, binding(&changed).unwrap());
        let mut changed = request();
        changed.module = "another_top".to_owned();
        assert_ne!(base, binding(&changed).unwrap());
    }
}
