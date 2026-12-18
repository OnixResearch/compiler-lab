//! Native Rust checks for narrow scalar results and full 128-bit words.

mod native;
mod wide;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use compiler_lab::case::{Case as ScalarCase, OBSERVED_SCHEMA, SCHEMA as SCALAR_SCHEMA};
use compiler_lab::source_backend::parse_values;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const BUNDLE_SCHEMA: u32 = 1;

#[derive(Parser)]
#[command(about = "Check, replay, or reduce an integer width case")]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    Capabilities,
    Check {
        #[arg(long)]
        case: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, value_enum, default_value = "native-rust")]
        backend: Backend,
        #[arg(long, default_value = "rustc")]
        rustc: String,
        #[arg(long, value_enum, default_value = "none")]
        control: Control,
    },
    Replay {
        #[arg(long)]
        bundle: PathBuf,
    },
    Reduce {
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Backend {
    NativeRust,
    ScalarModel,
}

impl Backend {
    fn schemas(self) -> &'static [u32] {
        match self {
            Self::NativeRust => &[SCALAR_SCHEMA, OBSERVED_SCHEMA, wide::SCHEMA],
            Self::ScalarModel => &[SCALAR_SCHEMA, OBSERVED_SCHEMA],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Control {
    None,
    DropHighInput,
    DropHighOutput,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case", deny_unknown_fields)]
enum Lane {
    NativeRust { tool: native::Tool, flags: Vec<String> },
    ScalarModel,
}

impl Lane {
    fn open(backend: Backend, rustc: &str) -> Result<Self> {
        Ok(match backend {
            Backend::NativeRust => Self::NativeRust {
                tool: native::Tool::resolve(rustc)?,
                flags: native::FLAGS.iter().map(|flag| (*flag).into()).collect(),
            },
            Backend::ScalarModel => Self::ScalarModel,
        })
    }

    fn backend(&self) -> Backend {
        match self {
            Self::NativeRust { .. } => Backend::NativeRust,
            Self::ScalarModel => Backend::ScalarModel,
        }
    }

    fn recheck(&self) -> Result<()> {
        if let Self::NativeRust { tool, .. } = self {
            ensure!(*self == Self::open(Backend::NativeRust, &tool.requested)?, "retained native compiler identity or flags differ");
        }
        Ok(())
    }
}

#[derive(Debug)]
enum Case {
    Scalar(ScalarCase),
    Wide(wide::Case),
}

impl Case {
    fn decode(bytes: &[u8], backend: Backend, control: Control) -> Result<Self> {
        #[derive(Deserialize)]
        struct Header {
            schema: u32,
        }
        ensure!(bytes.iter().copied().find(|byte| !byte.is_ascii_whitespace()) == Some(b'{'), "case must be a JSON object");
        let Header { schema } = serde_json::from_slice(bytes).context("decode case discriminator")?;
        ensure!(backend.schemas().contains(&schema), "unsupported: {backend:?} does not support case schema {schema}");
        if schema == wide::SCHEMA {
            let case: wide::Case = serde_json::from_slice(bytes)?;
            case.validate()?;
            Ok(Self::Wide(case))
        } else {
            ensure!(control == Control::None, "high-limb controls require a wide case");
            let case: ScalarCase = serde_json::from_slice(bytes)?;
            case.validate()?;
            Ok(Self::Scalar(case))
        }
    }

    fn schema(&self) -> u32 {
        match self {
            Self::Scalar(case) => case.schema,
            Self::Wide(case) => case.schema,
        }
    }

    fn word_bits(&self) -> u16 {
        match self {
            Self::Scalar(_) => 64,
            Self::Wide(_) => 128,
        }
    }

    fn source(&self, control: Control) -> String {
        match self {
            Self::Scalar(case) => case.to_rust(),
            Self::Wide(case) => case.rust_source(control == Control::DropHighInput),
        }
    }

    fn observe(&self, lane: &Lane, control: Control, source: &str) -> Result<Observation> {
        let stdout = match lane {
            Lane::NativeRust { tool, .. } => Some(tool.run(source)?),
            Lane::ScalarModel => None,
        };
        Ok(match self {
            Self::Scalar(case) => Observation::Scalar {
                expected: case.expected(),
                observed: stdout.as_ref().map(|text| parse_values(text, case.output_word_count())).transpose()?,
                stdout,
            },
            Self::Wide(case) => {
                let stdout = stdout.context("wide case requires native Rust output")?;
                let expected: Vec<_> = case.inputs.iter().map(|&row| case.interpret(row)).collect();
                let mut observed = wide::decode_output(&stdout, case.inputs.len())?;
                if control == Control::DropHighOutput {
                    for word in &mut observed {
                        word.hi = 0;
                    }
                }
                let mut differences = Vec::new();
                for (row, ((&input, &expected), &observed)) in case.inputs.iter().zip(&expected).zip(&observed).enumerate() {
                    for (limb, differs) in [(Limb::Hi, expected.hi != observed.hi), (Limb::Lo, expected.lo != observed.lo)] {
                        if differs {
                            differences.push(Difference { row, input, limb, expected, observed });
                        }
                    }
                }
                Observation::Wide { expected, observed, differences, stdout }
            }
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Limb {
    Hi,
    Lo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Difference {
    row: usize,
    input: [wide::Word; 2],
    limb: Limb,
    expected: wide::Word,
    observed: wide::Word,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case", deny_unknown_fields)]
enum Observation {
    Scalar { expected: Vec<u64>, observed: Option<Vec<u64>>, stdout: Option<String> },
    Wide {
        expected: Vec<wide::Word>,
        observed: Vec<wide::Word>,
        differences: Vec<Difference>,
        stdout: String,
    },
}

impl Observation {
    fn differs(&self) -> bool {
        match self {
            Self::Scalar { expected, observed, .. } => observed.as_ref().is_some_and(|values| values != expected),
            Self::Wide { differences, .. } => !differences.is_empty(),
        }
    }

    fn differences(&self) -> &[Difference] {
        match self {
            Self::Scalar { .. } => &[],
            Self::Wide { differences, .. } => differences,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reduction {
    parent_case_blake3: String,
    parent_source_blake3: String,
    kept_steps: Vec<usize>,
    witness: Difference,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    case_schema: u32,
    word_bits: u16,
    case_blake3: String,
    source_blake3: String,
    runner_blake3: String,
    lane: Lane,
    control: Control,
    observation: Observation,
    reduction: Option<Reduction>,
}

impl Manifest {
    fn bind(case: &Case, bytes: &[u8], source: &str, lane: Lane, control: Control, observation: Observation) -> Self {
        Self {
            schema: BUNDLE_SCHEMA,
            case_schema: case.schema(),
            word_bits: case.word_bits(),
            case_blake3: digest(bytes),
            source_blake3: digest(source.as_bytes()),
            runner_blake3: runner_digest(),
            lane,
            control,
            observation,
            reduction: None,
        }
    }
}

fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn runner_digest() -> String {
    let mut hasher = blake3::Hasher::new();
    for source in [
        include_bytes!("main.rs").as_slice(),
        include_bytes!("native.rs").as_slice(),
        include_bytes!("wide.rs").as_slice(),
        include_bytes!("../../src/case.rs").as_slice(),
        include_bytes!("../../src/evaluator.rs").as_slice(),
        include_bytes!("../../src/integer.rs").as_slice(),
    ] {
        hasher.update(&(source.len() as u64).to_le_bytes());
        hasher.update(source);
    }
    hasher.finalize().to_hex().to_string()
}

fn save(out: &Path, bytes: &[u8], source: &str, manifest: &Manifest, parent: Option<&[u8]>) -> Result<()> {
    let json = serde_json::to_vec_pretty(manifest)?;
    fs::create_dir(out).with_context(|| format!("create new bundle at {}", out.display()))?;
    fs::write(out.join("case.json"), bytes)?;
    fs::write(out.join("case.rs"), source)?;
    if let Some(parent) = parent {
        fs::write(out.join("parent-case.json"), parent)?;
    }
    fs::write(out.join("manifest.json"), json)?;
    Ok(())
}

fn check(bytes: &[u8], out: &Path, backend: Backend, rustc: &str, control: Control) -> Result<Manifest> {
    let case = Case::decode(bytes, backend, control)?;
    let lane = Lane::open(backend, rustc)?;
    let source = case.source(control);
    let observation = case.observe(&lane, control, &source)?;
    let manifest = Manifest::bind(&case, bytes, &source, lane, control, observation);
    save(out, bytes, &source, &manifest, None)?;
    Ok(manifest)
}

fn replay(bundle: &Path) -> Result<(Case, Manifest, Vec<u8>)> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(bundle.join("manifest.json"))?)?;
    ensure!(manifest.schema == BUNDLE_SCHEMA, "unsupported bundle schema {}", manifest.schema);
    ensure!(manifest.runner_blake3 == runner_digest(), "retained runner identity differs");
    let bytes = fs::read(bundle.join("case.json"))?;
    ensure!(manifest.case_blake3 == digest(&bytes), "retained case bytes differ");
    let case = Case::decode(&bytes, manifest.lane.backend(), manifest.control)?;
    ensure!(manifest.case_schema == case.schema() && manifest.word_bits == case.word_bits(), "retained case interpretation differs");
    let source = case.source(manifest.control);
    ensure!(fs::read(bundle.join("case.rs"))? == source.as_bytes() && manifest.source_blake3 == digest(source.as_bytes()), "retained Rust source differs");
    match &manifest.reduction {
        Some(reduction) => {
            check_lineage(bundle, &case, &manifest, reduction)?;
            ensure!(manifest.observation.differences().contains(&reduction.witness), "retained reduction witness differs");
        }
        None => ensure!(!bundle.join("parent-case.json").try_exists()?, "missing reduction identity"),
    }
    manifest.lane.recheck()?;
    let observation = case.observe(&manifest.lane, manifest.control, &source)?;
    ensure!(observation == manifest.observation, "retained observation differs");
    Ok((case, manifest, bytes))
}

fn check_lineage(bundle: &Path, case: &Case, manifest: &Manifest, reduction: &Reduction) -> Result<()> {
    let parent_bytes = fs::read(bundle.join("parent-case.json"))?;
    ensure!(reduction.parent_case_blake3 == digest(&parent_bytes), "retained parent case bytes differ");
    let parent = Case::decode(&parent_bytes, manifest.lane.backend(), manifest.control)?;
    ensure!(reduction.parent_source_blake3 == digest(parent.source(manifest.control).as_bytes()), "retained parent source identity differs");
    let (Case::Wide(case), Case::Wide(parent)) = (case, parent) else { bail!("reduction requires wide cases") };
    ensure!(case.seed == parent.seed && case.inputs == parent.inputs, "retained parent and child inputs or seed differ");
    let indices = &reduction.kept_steps;
    ensure!(indices.len() == case.steps.len() && indices.windows(2).all(|pair| pair[0] < pair[1]) &&
        indices.iter().zip(&case.steps).all(|(&index, step)| parent.steps.get(index) == Some(step)),
        "retained step indices do not identify the child steps"
    );
    Ok(())
}

fn reduce(bundle: &Path, out: &Path) -> Result<Manifest> {
    let (Case::Wide(mut case), old, parent_bytes) = replay(bundle)? else { bail!("reduction requires a wide case") };
    let witness = *old.observation.differences().first().context("reduction requires a failing limb")?;
    let mut kept_steps: Vec<_> = (0..case.steps.len()).collect();
    let mut source = case.rust_source(old.control == Control::DropHighInput);
    let mut observation = old.observation;
    // Keep the exact witness. Stop when every step is necessary for it.
    loop {
        let mut removed = false;
        for index in (0..case.steps.len()).rev() {
            let step = case.steps.remove(index);
            let trial = Case::Wide(case);
            let candidate_source = trial.source(old.control);
            let candidate = trial.observe(&old.lane, old.control, &candidate_source)?;
            let Case::Wide(recovered) = trial else { unreachable!() };
            case = recovered;
            if candidate.differences().contains(&witness) {
                kept_steps.remove(index);
                source = candidate_source;
                observation = candidate;
                removed = true;
            } else {
                case.steps.insert(index, step);
            }
        }
        if !removed {
            break;
        }
    }
    let mut bytes = serde_json::to_vec_pretty(&case)?;
    bytes.push(b'\n');
    let mut manifest = Manifest::bind(&Case::Wide(case), &bytes, &source, old.lane, old.control, observation);
    manifest.reduction = Some(Reduction {
        parent_case_blake3: old.case_blake3,
        parent_source_blake3: old.source_blake3,
        kept_steps,
        witness,
    });
    save(out, &bytes, &source, &manifest, Some(&parent_bytes))?;
    Ok(manifest)
}

fn run() -> Result<ExitCode> {
    let (manifest, check) = match Cli::parse().command {
        Action::Capabilities => {
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                "native_rust": {"schemas": Backend::NativeRust.schemas(), "narrow_bits": compiler_lab::integer::NARROW_BITS, "word_bits": [64, 128]},
                "scalar_model": {"schemas": Backend::ScalarModel.schemas(), "narrow_bits": compiler_lab::integer::NARROW_BITS, "word_bits": [64]},
            }))?);
            return Ok(ExitCode::SUCCESS);
        }
        Action::Check { case, out, backend, rustc, control } => (self::check(&fs::read(case)?, &out, backend, &rustc, control)?, true),
        Action::Replay { bundle } => (replay(&bundle)?.1, false),
        Action::Reduce { bundle, out } => (reduce(&bundle, &out)?, false),
    };
    println!("{}", serde_json::to_string_pretty(&manifest)?);
    Ok(if check && manifest.observation.differs() { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
