//! Check one branch-arm edit on the original case's ordered inputs.

mod backend;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use compiler_lab::case::{Buffers, Case};
use compiler_lab::integer::Op;
use compiler_lab::evaluator::Step;
use compiler_lab::semantic_trace::{self, Target, Trace};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const SCHEMA: u32 = 1;

#[derive(Parser)]
#[command(about = "Check or replay a branch variant on frozen inputs")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Check {
        #[arg(long)]
        case: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value = "rustc")]
        rustc: String,
        #[arg(long, value_enum, default_value = "none")]
        control: Control,
        /// Two unsigned words for a model diagnostic outside the frozen set.
        #[arg(long, action = clap::ArgAction::Set, num_args = 2, value_names = ["X", "Y"])]
        outside: Option<Vec<u64>>,
    },
    Replay {
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Control {
    None,
    /// Edit a reached arm. The model must reject the control fixture.
    TakenArm,
    /// Flip one candidate buffer word after a successful run and parse.
    BufferOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Arm {
    Then,
    Else,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    step: usize,
    arm: Arm,
    before: Op,
    after: Op,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frozen {
    case_schema: u32,
    case_blake3: String,
    source_blake3: String,
    evaluator: String,
    inputs: Vec<[u64; 2]>,
    buffers: Option<Buffers>,
    observation: String,
    step_count: usize,
    checksum_updates_per_row: Option<usize>,
    stride: usize,
    expected: Vec<u64>,
    traces: Vec<Trace>,
}

impl Frozen {
    fn bind(case: &Case, source: &str) -> Result<Self> {
        let every_step = case.observes_every_step();
        let expected = case.expected();
        let traces = case.inputs.iter().copied()
            .map(|input| semantic_trace::trace(case, input))
            .collect::<Result<Vec<_>>>()?;
        ensure!(traces.iter().zip(expected.chunks_exact(case.output_stride()))
            .all(|(trace, row)| trace.result == row[0]), "Trace and model return words differ");
        Ok(Self {
            case_schema: case.schema,
            case_blake3: semantic_trace::case_digest(case)?,
            source_blake3: digest(source),
            evaluator: semantic_trace::evaluator_identity(),
            inputs: case.inputs.clone(),
            buffers: case.buffers.clone(),
            observation: if every_step { "every_step" } else { "final" }.into(),
            step_count: case.steps.len(),
            checksum_updates_per_row: every_step.then_some(case.steps.len()),
            stride: case.output_stride(),
            expected,
            traces,
        })
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    settings: backend::Settings,
    control: Control,
    outside: Option<[u64; 2]>,
    frozen: Frozen,
    edit: Option<Edit>,
    variant_case_blake3: Option<String>,
    variant_source_blake3: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct Difference {
    row: usize,
    input: [u64; 2],
    // Word 0 is the return. Word 1 is the first buffer word.
    word: usize,
    left: u64,
    right: u64,
}

fn compare(left: &[u64], right: &[u64], frozen: &Frozen) -> Option<Difference> {
    compare_words(left, right, &frozen.inputs, frozen.stride)
}

fn compare_words(left: &[u64], right: &[u64], inputs: &[[u64; 2]], stride: usize) -> Option<Difference> {
    assert_eq!(left.len(), inputs.len() * stride);
    assert_eq!(right.len(), left.len());
    left.iter().zip(right).enumerate().find_map(|(index, (&left, &right))| {
        let row = index / stride;
        (left != right).then(|| Difference { row, input: inputs[row], word: index % stride, left, right })
    })
}

// The two arms share their immediate and operand. Change only one operation.
fn choose_edit(case: &Case, frozen: &Frozen, control: Control) -> Option<Edit> {
    let mut reached = vec![[false; 2]; case.steps.len()];
    for event in frozen.traces.iter().flat_map(|trace| &trace.events) {
        match event.target {
            Target::BranchTaken { step } => reached[step][0] = true,
            Target::BranchFallthrough { step } => reached[step][1] = true,
            _ => {}
        }
    }
    for (step, instruction) in case.steps.iter().enumerate() {
        let Step::Branch { then_op, else_op, .. } = *instruction else { continue };
        for (index, (arm, before)) in [(Arm::Then, then_op), (Arm::Else, else_op)].into_iter().enumerate() {
            if reached[step][index] == (control == Control::TakenArm) {
                let after = if before == Op::Add { Op::Sub } else { Op::Add };
                return Some(Edit { step, arm, before, after });
            }
        }
    }
    None
}

fn variant_of(case: &Case, edit: &Edit) -> Case {
    let mut variant = case.clone();
    let Step::Branch { then_op, else_op, .. } = &mut variant.steps[edit.step] else { unreachable!() };
    *match edit.arm { Arm::Then => then_op, Arm::Else => else_op } = edit.after;
    variant
}

fn digest(source: &str) -> String {
    blake3::hash(source.as_bytes()).to_hex().to_string()
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).with_context(|| format!("Read {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("Decode {}", path.display()))
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn retain_case(dir: &Path, case: &Case, source: &str) -> Result<()> {
    fs::create_dir(dir)?;
    write_json(&dir.join("case.json"), case)?;
    fs::write(dir.join("case.rs"), source)?;
    Ok(())
}

fn check_source(path: &Path, source: &str) -> Result<()> {
    ensure!(fs::read(path)? == source.as_bytes(), "Retained source differs at {}", path.display());
    Ok(())
}

fn outside_report(original: &Case, variant: &Case, input: [u64; 2]) -> serde_json::Value {
    let mut original = original.clone();
    let mut variant = variant.clone();
    original.inputs = vec![input];
    variant.inputs = vec![input];
    let original_words = original.expected();
    let variant_words = variant.expected();
    json!({
        "scope": "diagnostic_only",
        "input": input,
        "original": original_words,
        "variant": variant_words,
        "difference": compare_words(&original_words, &variant_words, &[input], original.output_stride()),
    })
}

fn check(
    original: Case,
    settings: backend::Settings,
    control: Control,
    outside: Option<[u64; 2]>,
    retained: Option<(&Path, Manifest)>,
    out: &Path,
) -> Result<&'static str> {
    original.validate()?;
    settings.validate()?;
    if let Some(input) = outside {
        ensure!(!original.inputs.contains(&input), "Diagnostic input belongs to the frozen set");
    }
    ensure!(control != Control::BufferOnly || original.output_stride() > 1,
        "The buffer-only control needs an output buffer word");
    let original_source = original.to_rust();
    let frozen = Frozen::bind(&original, &original_source)?;
    let edit = choose_edit(&original, &frozen, control);
    let variant = edit.as_ref().map(|edit| variant_of(&original, edit));
    if let Some(variant) = &variant { variant.validate()?; }
    let variant_source = variant.as_ref().map(Case::to_rust);
    let pair = variant.as_ref().zip(variant_source.as_deref());
    let manifest = Manifest {
        schema: SCHEMA,
        settings,
        control,
        outside,
        frozen,
        edit,
        variant_case_blake3: variant.as_ref().map(semantic_trace::case_digest).transpose()?,
        variant_source_blake3: variant_source.as_deref().map(digest),
    };
    if let Some((bundle, previous)) = retained {
        ensure!(manifest == previous, "Replay binding or deterministic edit differs from the retained manifest");
        check_source(&bundle.join("original/case.rs"), &original_source)?;
        if let Some((variant, source)) = pair {
            ensure!(&read_json::<Case>(&bundle.join("variant/case.json"))? == variant,
                "Retained variant differs from the deterministic edit");
            check_source(&bundle.join("variant/case.rs"), source)?;
        } else {
            ensure!(!bundle.join("variant").exists(), "Ineligible bundle contains a variant");
        }
        let parent = out.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
        ensure!(!fs::canonicalize(parent)?.starts_with(fs::canonicalize(bundle)?),
            "Replay output must be outside the retained bundle");
    }
    fs::create_dir(out).with_context(|| format!("Reserve new bundle directory {}", out.display()))?;
    let out = fs::canonicalize(out)?;
    retain_case(&out.join("original"), &original, &original_source)?;
    write_json(&out.join("manifest.json"), &manifest)?;

    let frozen = &manifest.frozen;
    let mut report = json!({"schema": SCHEMA, "scope": "frozen_inputs_only"});
    let status = if let Some((variant, source)) = pair {
        retain_case(&out.join("variant"), variant, source)?;
        let variant_words = variant.expected();
        let difference = compare(&frozen.expected, &variant_words, frozen);
        write_json(&out.join("model.json"), &json!({
            "original": frozen.expected,
            "variant": variant_words,
            "original_vs_variant": difference,
        }))?;
        if let Some(input) = outside {
            report["outside"] = outside_report(&original, variant, input);
        }
        if difference.is_some() {
            "invalid_model_pair"
        } else if control == Control::TakenArm {
            "ineffective_taken_arm_control"
        } else {
            backend::check_pair(&out, &manifest, &variant_words)?
        }
    } else {
        write_json(&out.join("model.json"), &json!({"original": frozen.expected}))?;
        "no_eligible_variant"
    };
    report["status"] = json!(status);
    write_json(&out.join("report.json"), &report)?;
    Ok(status)
}

fn run(command: Command) -> Result<&'static str> {
    match command {
        Command::Check { case, out, rustc, control, outside } => check(
            read_json(&case)?, backend::Settings::new(rustc), control,
            outside.map(|words| [words[0], words[1]]), None, &out,
        ),
        Command::Replay { bundle, out } => {
            let manifest: Manifest = read_json(&bundle.join("manifest.json"))?;
            ensure!(manifest.schema == SCHEMA, "Unsupported branch variant bundle schema");
            check(
                read_json(&bundle.join("original/case.json"))?, manifest.settings.clone(),
                manifest.control, manifest.outside, Some((&bundle, manifest)), &out,
            )
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(status) => {
            println!("{status}");
            match status {
                "frozen_agreement" | "no_eligible_variant" => ExitCode::SUCCESS,
                "unusable_compilation" | "unusable_reference" | "unavailable_compiler" => ExitCode::from(2),
                _ => ExitCode::from(1),
            }
        }
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::from(2)
        }
    }
}
