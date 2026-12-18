//! Pinned LLVM stages for the optimization pilot.
//!
//! One frozen toolset optimizes, checks, compiles, links, and executes every module.
//! Alive2 checks LLVM refinement. Code generation, the linker, and the host stay trusted.
//! Native outputs are concrete observations on the frozen workload only.

use super::super::llvm_translation::{Verdict, alive};
use super::super::{Session, hash_file, process_passed, tools};
use super::graph::word;
use super::{Check, Status, sha256};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use object::{Object, ObjectSection, ObjectSymbol, SectionKind, SymbolKind};
use serde::Serialize;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The runner protocol that the generated harness prints.
pub(super) const PROTOCOL: &str = "optimization-pilot-kernel-batch-v1";

/// One identified external tool.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Tool {
    pub(super) name: &'static str,
    pub(super) path: PathBuf,
    pub(super) blake3: String,
    pub(super) version: String,
    pub(super) llvm_major: Option<u32>,
    pub(super) llvm_version: Option<String>,
}

/// Locate a tool and record its identity from `--version`.
pub(super) fn identify(
    session: &mut Session,
    explicit: Option<&Path>,
    name: &'static str,
) -> Result<Tool> {
    let path = tools::locate(explicit, name)?.canonicalize()?;
    let mut command = Command::new(&path);
    command.arg("--version");
    let output = session.run(&format!("{name}-version"), &mut command)?;
    ensure!(
        process_passed(&output),
        "The {name} identity command at {} did not complete",
        path.display()
    );
    let version = format!("{}{}", output.stdout, output.stderr);
    Ok(Tool {
        name,
        blake3: hash_file(&path)?,
        llvm_major: alive::llvm_major(&version),
        llvm_version: llvm_version(&version),
        path,
        version,
    })
}

/// Read the complete LLVM release that an LLVM tool or Clang reports.
pub(super) fn llvm_version(version: &str) -> Option<String> {
    ["LLVM version ", "clang version "]
        .iter()
        .find_map(|marker| {
            let (_, tail) = version.split_once(marker)?;
            let release = tail.split_whitespace().next()?;
            (release.split('.').count() == 3
                && release
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())))
            .then(|| release.to_owned())
        })
}

/// The frozen backend settings that every side build uses.
pub(super) struct Settings<'a> {
    pub(super) function: &'a str,
    pub(super) triple: &'a str,
    pub(super) cpu: &'a str,
    pub(super) opt_passes: &'a str,
    pub(super) artifact_llc: &'a [String],
    pub(super) observation_llc: &'a [String],
    pub(super) harness_clang: &'a [String],
    pub(super) smt_timeout_ms: u64,
    pub(super) warmups: u32,
    pub(super) samples: u32,
    pub(super) repetitions: u32,
}

/// The four tools of one run.
pub(super) struct Toolset {
    pub(super) alive: Result<Tool, String>,
    pub(super) opt: Result<Tool, String>,
    pub(super) llc: Result<Tool, String>,
    pub(super) clang: Result<Tool, String>,
}

impl Toolset {
    /// Report each identity or its error.
    pub(super) fn report(&self) -> Value {
        let entry = |tool: &Result<Tool, String>| match tool {
            Ok(tool) => json!(tool),
            Err(error) => json!({"error": error}),
        };
        json!({
            "alive-tv": entry(&self.alive),
            "opt": entry(&self.opt),
            "llc": entry(&self.llc),
            "clang": entry(&self.clang),
        })
    }
}

/// Generate the harness that every native artifact shares.
pub(super) fn harness_source(
    function: &str,
    inputs: &[[u64; 2]],
    settings: &Settings<'_>,
) -> String {
    let mut table = String::new();
    for pair in inputs {
        table.push_str(&format!(
            "    {{UINT64_C({}), UINT64_C({})}},\n",
            pair[0], pair[1]
        ));
    }
    format!(
        r#"#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

extern uint64_t {function}(uint64_t, uint64_t);

static const uint64_t inputs[][2] = {{
{table}}};
#define INPUTS (sizeof(inputs) / sizeof(inputs[0]))
static volatile uint64_t sink;

static uint64_t batch(unsigned repetitions) {{
    uint64_t total = 0;
    for (unsigned repetition = 0; repetition < repetitions; ++repetition) {{
        for (size_t index = 0; index < INPUTS; ++index) {{
            total ^= {function}(inputs[index][0], inputs[index][1]);
        }}
    }}
    return total;
}}

int main(int argc, char **argv) {{
    if (argc != 2 || (strcmp(argv[1], "values") != 0 && strcmp(argv[1], "measure") != 0)) {{
        fputs("Usage: runner values|measure\n", stderr);
        return 2;
    }}
    for (size_t index = 0; index < INPUTS; ++index) {{
        printf("VALUE %zu %" PRIu64 "\n", index, {function}(inputs[index][0], inputs[index][1]));
    }}
    if (strcmp(argv[1], "values") == 0) {{
        return 0;
    }}
    printf("BENCH-META protocol={PROTOCOL} clock=CLOCK_MONOTONIC_RAW warmups={warmups} batch=%zu repetitions={repetitions} samples={samples}\n", (size_t)INPUTS);
    for (unsigned warmup = 0; warmup < {warmups}u; ++warmup) {{
        sink ^= batch({repetitions}u);
    }}
    for (unsigned sample = 0; sample < {samples}u; ++sample) {{
        struct timespec start, end;
        if (clock_gettime(CLOCK_MONOTONIC_RAW, &start) != 0) return 3;
        uint64_t total = batch({repetitions}u);
        if (clock_gettime(CLOCK_MONOTONIC_RAW, &end) != 0) return 3;
        sink ^= total;
        unsigned long long elapsed = (unsigned long long)(end.tv_sec - start.tv_sec) * 1000000000ULL
            + (unsigned long long)(end.tv_nsec - start.tv_nsec);
        printf("BENCH %u %zu %llu\n", sample, (size_t)INPUTS * {repetitions}u, elapsed);
    }}
    return 0;
}}
"#,
        warmups = settings.warmups,
        repetitions = settings.repetitions,
        samples = settings.samples,
    )
}

/// The parsed runner output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RunnerOutput {
    pub(super) values: Vec<u64>,
    pub(super) samples_ns: Vec<u64>,
}

/// Parse the exact runner records. Every missing, extra, or malformed record is an error.
pub(super) fn parse_runner(
    stdout: &str,
    inputs: usize,
    measured: bool,
    settings: &Settings<'_>,
) -> Result<RunnerOutput> {
    let mut lines = stdout.lines();
    let mut values = Vec::with_capacity(inputs);
    for index in 0..inputs {
        let line = lines
            .next()
            .with_context(|| format!("The runner returned {index} of {inputs} value records"))?;
        let value = line
            .strip_prefix(&format!("VALUE {index} "))
            .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
            .with_context(|| format!("The runner value record {index} is malformed: {line:?}"))?
            .parse::<u64>()
            .with_context(|| format!("The runner value record {index} is outside the u64 range"))?;
        values.push(value);
    }
    let mut samples_ns = Vec::new();
    if measured {
        let meta = format!(
            "BENCH-META protocol={PROTOCOL} clock=CLOCK_MONOTONIC_RAW warmups={} batch={inputs} repetitions={} samples={}",
            settings.warmups, settings.repetitions, settings.samples
        );
        ensure!(
            lines.next() == Some(meta.as_str()),
            "The runner benchmark metadata differs from the frozen measurement"
        );
        let calls = inputs as u64 * u64::from(settings.repetitions);
        for sample in 0..settings.samples {
            let line = lines.next().with_context(|| {
                format!(
                    "The runner returned {sample} of {} samples",
                    settings.samples
                )
            })?;
            let elapsed = line
                .strip_prefix(&format!("BENCH {sample} {calls} "))
                .and_then(|elapsed| elapsed.parse::<u64>().ok())
                .filter(|elapsed| *elapsed > 0)
                .with_context(|| {
                    format!("The runner sample record {sample} is malformed: {line:?}")
                })?;
            samples_ns.push(elapsed);
        }
    }
    ensure!(
        lines.next().is_none(),
        "The runner returned an extra record"
    );
    Ok(RunnerOutput { values, samples_ns })
}

/// The exact machine code of one function in a relocatable object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct MachineCode {
    pub(super) sha256: String,
    pub(super) bytes: usize,
    pub(super) hex: String,
    pub(super) section: String,
    pub(super) relocations: usize,
}

/// Capture the function bytes from an x86-64 ELF relocatable object.
pub(super) fn machine_code(bytes: &[u8], function: &str) -> Result<MachineCode> {
    let file = object::File::parse(bytes)?;
    ensure!(
        file.architecture() == object::Architecture::X86_64,
        "The object is not x86-64"
    );
    ensure!(
        file.kind() == object::ObjectKind::Relocatable,
        "The input is not a relocatable object"
    );
    let symbols: Vec<_> = file
        .symbols()
        .filter(|symbol| symbol.name().ok() == Some(function) && !symbol.is_undefined())
        .collect();
    ensure!(
        symbols.len() == 1,
        "The object does not define {function} once"
    );
    let symbol = &symbols[0];
    ensure!(
        symbol.kind() == SymbolKind::Text,
        "The {function} symbol is not code"
    );
    let index = symbol
        .section_index()
        .context("The function has no section")?;
    let section = file.section_by_index(index)?;
    ensure!(
        section.kind() == SectionKind::Text,
        "The function section is not code"
    );
    let start = symbol
        .address()
        .checked_sub(section.address())
        .context("The function starts before its section")?;
    let end = start
        .checked_add(symbol.size())
        .context("The function range overflows")?;
    let data = section.data()?;
    ensure!(
        symbol.size() > 0 && end <= data.len() as u64,
        "The function range lies outside its section"
    );
    let code = &data[start as usize..end as usize];
    let relocations = section
        .relocations()
        .filter(|(offset, _)| (start..end).contains(offset))
        .count();
    Ok(MachineCode {
        sha256: sha256(code),
        bytes: code.len(),
        hex: code.iter().map(|byte| format!("{byte:02x}")).collect(),
        section: section.name()?.to_owned(),
        relocations,
    })
}

/// One Alive2 run and its classification.
#[derive(Debug, Clone, Serialize)]
pub(super) struct AliveRun {
    pub(super) direction: String,
    pub(super) command: String,
    pub(super) status: Status,
    /// The shared Alive2 classification before any witness replay.
    pub(super) classification: String,
    pub(super) detail: String,
    pub(super) elapsed_ms: u64,
    pub(super) counterexample: Option<[String; 2]>,
    pub(super) witness: Option<Value>,
}

/// Map one Alive2 verdict onto the claim vocabulary.
pub(super) fn verdict_status(verdict: Verdict) -> Status {
    match verdict {
        Verdict::Correct => Status::SemanticValidation,
        Verdict::Incorrect | Verdict::CounterexampleUnreproduced => Status::Refuted,
        Verdict::Timeout => Status::Timeout,
        Verdict::Unsupported => Status::Unsupported,
        Verdict::BoundedOnly
        | Verdict::Unproved
        | Verdict::Unavailable
        | Verdict::ReferenceFailure
        | Verdict::StorageLimit
        | Verdict::HarnessError => Status::Unknown,
    }
}

/// Check one refinement direction with the pinned Alive2.
pub(super) fn check_refinement(
    session: &mut Session,
    alive: &Tool,
    clang: Option<&Tool>,
    settings: &Settings<'_>,
    directory: &Path,
    (direction, label): (&str, &str),
    (source, target): (&Path, &Path),
) -> Result<AliveRun> {
    let mut command = Command::new(&alive.path);
    command
        .current_dir(directory)
        .arg(source)
        .arg(target)
        .arg(format!("-func={}", settings.function))
        .arg("-always-verify")
        .arg("-disable-undef-input")
        .arg("-disable-poison-input")
        .arg(format!("-smt-to={}", settings.smt_timeout_ms));
    let output = session.run(label, &mut command)?;
    let verdict = alive::classify(&output, false);
    let status = verdict_status(verdict);
    let mut run = AliveRun {
        direction: direction.to_owned(),
        command: label.to_owned(),
        status,
        classification: format!("{verdict:?}"),
        detail: alive_detail(&output, status),
        elapsed_ms: output.elapsed_ms,
        counterexample: None,
        witness: None,
    };
    if status == Status::Refuted {
        let text = format!("{}\n{}", output.stdout, output.stderr);
        let source_text = fs::read_to_string(directory.join(source))?;
        match alive::counterexample(&source_text, &text, settings.function) {
            Some(inputs) => {
                run.counterexample = Some([word(inputs[0]), word(inputs[1])]);
                run.witness = Some(match clang {
                    Some(clang) => replay_witness(
                        session, clang, settings, directory, label, source, target, inputs,
                    )?,
                    None => {
                        json!({"outcome": "unknown", "detail": "The witness replay needs the pinned Clang, and it is unavailable."})
                    }
                });
            }
            None => {
                run.witness = Some(
                    json!({"outcome": "absent", "detail": "Alive2 supplied no concrete pair of u64 inputs."}),
                );
            }
        }
    }
    Ok(run)
}

fn alive_detail(output: &ProcessOutput, status: Status) -> String {
    match output.status {
        ProcessStatus::Timeout => {
            return "The Alive2 process reached the process timeout.".to_owned();
        }
        ProcessStatus::StorageLimit => {
            return "The Alive2 process reached the storage limit.".to_owned();
        }
        _ => {}
    }
    let text = format!("{}\n{}", output.stdout, output.stderr);
    let error = text
        .lines()
        .find(|line| line.starts_with("ERROR:"))
        .map(str::trim);
    match (status, error) {
        (Status::SemanticValidation, _) => {
            "Alive2 reports one correct transformation for every concrete u64 input pair."
                .to_owned()
        }
        (Status::Refuted, Some(error)) => format!("Alive2 refutes the refinement: {error}"),
        (Status::Refuted, None) => "Alive2 refutes the refinement.".to_owned(),
        (_, Some(error)) => format!("Alive2 reached no conclusion: {error}"),
        _ => "Alive2 reached no conclusion. See the retained command output.".to_owned(),
    }
}

/// Execute both exact modules at one checker witness through unoptimized code generation.
#[allow(clippy::too_many_arguments)]
fn replay_witness(
    session: &mut Session,
    clang: &Tool,
    settings: &Settings<'_>,
    directory: &Path,
    label: &str,
    source: &Path,
    target: &Path,
    inputs: [u64; 2],
) -> Result<Value> {
    let driver = directory.join(format!("{label}-witness.c"));
    fs::write(
        &driver,
        format!(
            "#include <inttypes.h>\n#include <stdint.h>\n#include <stdio.h>\nextern uint64_t {f}(uint64_t, uint64_t);\nint main(void) {{ printf(\"%\" PRIu64 \"\\n\", {f}(UINT64_C({}), UINT64_C({}))); return 0; }}\n",
            inputs[0],
            inputs[1],
            f = settings.function
        ),
    )?;
    let mut results = Vec::new();
    for (side, module) in [("source", source), ("target", target)] {
        let binary = directory.join(format!("{label}-witness-{side}"));
        let mut command = Command::new(&clang.path);
        command
            .current_dir(directory)
            .arg("-O0")
            .arg("-Wno-override-module")
            .arg(module)
            .arg(&driver)
            .arg("-o")
            .arg(&binary);
        let built = session.run(&format!("{label}-witness-{side}-build"), &mut command)?;
        if !process_passed(&built) {
            return Ok(
                json!({"outcome": "unknown", "inputs": [word(inputs[0]), word(inputs[1])],
                "detail": format!("The {side} witness program did not build.")}),
            );
        }
        let executed = session.run(
            &format!("{label}-witness-{side}-execute"),
            &mut Command::new(&binary),
        )?;
        let value = executed
            .stdout
            .strip_suffix('\n')
            .and_then(|line| line.parse::<u64>().ok());
        match (process_passed(&executed), value) {
            (true, Some(value)) => results.push(value),
            _ => {
                return Ok(
                    json!({"outcome": "unknown", "inputs": [word(inputs[0]), word(inputs[1])],
                    "detail": format!("The {side} witness program returned no valid u64 record.")}),
                );
            }
        }
    }
    let reproduced = results[0] != results[1];
    Ok(json!({
        "outcome": if reproduced { "reproduced" } else { "not-reproduced" },
        "inputs": [word(inputs[0]), word(inputs[1])],
        "source": word(results[0]),
        "target": word(results[1]),
        "build": "Pinned Clang at -O0 without IR optimization, one driver per module.",
        "detail": if reproduced {
            "Both exact modules execute at the checker witness and return different values."
        } else {
            "The native values agree at the checker witness. The refutation stays symbolic, for example a poison result."
        },
    }))
}

/// The evidence of one side build: unoptimized observation, optimization, and native artifact.
#[derive(Debug, Clone, Serialize)]
pub(super) struct SideBuild {
    pub(super) module_sha256: String,
    pub(super) observation: Observed,
    pub(super) optimized: Option<Artifact>,
    pub(super) optimisation_check: Option<AliveRun>,
    pub(super) artifact_object: Option<Artifact>,
    pub(super) machine_code: Option<MachineCode>,
    pub(super) artifact: Observed,
    pub(super) settings_sha256: String,
    pub(super) costs_ms: Value,
    pub(super) stops: Vec<String>,
}

/// One retained file identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Artifact {
    pub(super) path: String,
    pub(super) sha256: String,
}

/// One executed runner, or why it did not execute.
#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct Observed {
    /// The stop class when the runner did not complete. A completed runner has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) stopped: Option<Status>,
    pub(super) values: Vec<String>,
    pub(super) samples_ns: Vec<u64>,
    pub(super) per_call_ns: Option<Value>,
    pub(super) detail: String,
}

impl Observed {
    fn stop(status: Status, detail: impl Into<String>) -> Self {
        Self {
            stopped: Some(status),
            detail: detail.into(),
            ..Self::default()
        }
    }

    /// The observed words, when the runner completed.
    pub(super) fn words(&self) -> Option<Vec<u64>> {
        if self.stopped.is_some() || self.values.is_empty() {
            return None;
        }
        self.values
            .iter()
            .map(|value| super::graph::hex_word(value).ok())
            .collect()
    }
}

fn status_of(output: &ProcessOutput) -> Status {
    match output.status {
        ProcessStatus::Timeout => Status::Timeout,
        _ => Status::Unknown,
    }
}

fn first_line(text: &str) -> &str {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim()
}

/// The shared harness object of one run.
pub(super) struct Harness {
    pub(super) object: PathBuf,
    pub(super) source: Artifact,
    pub(super) artifact: Artifact,
}

/// Compile the shared harness once with the pinned Clang.
pub(super) fn build_harness(
    session: &mut Session,
    clang: &Tool,
    settings: &Settings<'_>,
    inputs: &[[u64; 2]],
) -> Result<std::result::Result<Harness, Check>> {
    let directory = session.root.join("harness");
    fs::create_dir_all(&directory)?;
    let source = harness_source(settings.function, inputs, settings);
    fs::write(directory.join("harness.c"), &source)?;
    let mut command = Command::new(&clang.path);
    command
        .current_dir(&directory)
        .args(settings.harness_clang)
        .arg(format!("--target={}", settings.triple))
        .arg(format!("-march={}", settings.cpu))
        .args(["-c", "harness.c", "-o", "harness.o"]);
    let output = session.run("harness-compile", &mut command)?;
    if !process_passed(&output) {
        return Ok(Err(Check::new(
            status_of(&output),
            "pinned Clang",
            format!(
                "The shared harness did not compile: {}",
                first_line(&output.stderr)
            ),
        )));
    }
    Ok(Ok(Harness {
        object: directory.join("harness.o"),
        source: Artifact {
            path: "harness/harness.c".to_owned(),
            sha256: sha256(source.as_bytes()),
        },
        artifact: Artifact {
            path: "harness/harness.o".to_owned(),
            sha256: sha256(&fs::read(directory.join("harness.o"))?),
        },
    }))
}

/// The frozen tools that one side build needs.
pub(super) struct Backend<'a> {
    pub(super) opt: &'a Tool,
    pub(super) llc: &'a Tool,
    pub(super) clang: &'a Tool,
    pub(super) alive: Option<&'a Tool>,
    pub(super) harness: &'a Harness,
}

/// Build, check, and execute one admitted module.
pub(super) fn build_side(
    session: &mut Session,
    backend: &Backend<'_>,
    settings: &Settings<'_>,
    directory: &Path,
    module: &[u8],
    inputs: usize,
    workload_sha256: &str,
) -> Result<SideBuild> {
    fs::create_dir_all(directory)?;
    fs::write(directory.join("module.ll"), module)?;
    let relative = directory
        .strip_prefix(&session.root)
        .context("The side directory lies outside the run")?
        .to_string_lossy()
        .into_owned();
    let label = relative.replace('/', "-");
    let settings_sha256 = sha256(
        serde_json::to_string(&json!({
            "opt": backend.opt.blake3, "llc": backend.llc.blake3, "clang": backend.clang.blake3,
            "passes": settings.opt_passes, "artifact_llc": settings.artifact_llc,
            "observation_llc": settings.observation_llc, "triple": settings.triple, "cpu": settings.cpu,
            "harness": backend.harness.artifact.sha256, "workload": workload_sha256,
            "warmups": settings.warmups, "samples": settings.samples, "repetitions": settings.repetitions,
        }))?
        .as_bytes(),
    );
    let mut costs = serde_json::Map::new();
    let mut build = SideBuild {
        module_sha256: sha256(module),
        observation: Observed::default(),
        optimized: None,
        optimisation_check: None,
        artifact_object: None,
        machine_code: None,
        artifact: Observed::default(),
        settings_sha256,
        costs_ms: Value::Null,
        stops: Vec::new(),
    };

    build.observation = compile_and_run(
        session,
        backend,
        settings,
        directory,
        &format!("{label}-observation"),
        ("module.ll", "observation.o", "observation-runner"),
        settings.observation_llc,
        false,
        inputs,
        &mut costs,
    )?;

    let mut command = Command::new(&backend.opt.path);
    command
        .current_dir(directory)
        .arg("-S")
        .arg(format!("-passes={}", settings.opt_passes))
        .args(["module.ll", "-o", "optimized.ll"]);
    let optimized = session.run(&format!("{label}-opt"), &mut command)?;
    costs.insert("opt".into(), json!(optimized.elapsed_ms));
    if !process_passed(&optimized) {
        let detail = format!(
            "The pinned opt did not optimize the module: {}",
            first_line(&optimized.stderr)
        );
        build.stops.push(detail.clone());
        build.artifact = Observed::stop(status_of(&optimized), detail);
        build.costs_ms = Value::Object(costs);
        return Ok(build);
    }
    let optimized_path = directory.join("optimized.ll");
    build.optimized = Some(Artifact {
        path: format!("{relative}/optimized.ll"),
        sha256: sha256(&fs::read(&optimized_path)?),
    });
    if let Some(alive) = backend.alive {
        let check = check_refinement(
            session,
            alive,
            Some(backend.clang),
            settings,
            directory,
            (
                "module-to-optimized",
                &format!("{label}-alive2-optimisation"),
            ),
            (Path::new("module.ll"), Path::new("optimized.ll")),
        )?;
        costs.insert("alive2".into(), json!(check.elapsed_ms));
        build.optimisation_check = Some(check);
    }
    build.artifact = compile_and_run(
        session,
        backend,
        settings,
        directory,
        &format!("{label}-artifact"),
        ("optimized.ll", "artifact.o", "artifact-runner"),
        settings.artifact_llc,
        true,
        inputs,
        &mut costs,
    )?;
    let object_path = directory.join("artifact.o");
    if object_path.is_file() {
        let bytes = fs::read(&object_path)?;
        build.artifact_object = Some(Artifact {
            path: format!("{relative}/artifact.o"),
            sha256: sha256(&bytes),
        });
        match machine_code(&bytes, settings.function) {
            Ok(code) => build.machine_code = Some(code),
            Err(error) => build.stops.push(format!(
                "The artifact machine code is not readable: {error:#}"
            )),
        }
    }
    build.costs_ms = Value::Object(costs);
    session.check_storage()?;
    Ok(build)
}

#[allow(clippy::too_many_arguments)]
fn compile_and_run(
    session: &mut Session,
    backend: &Backend<'_>,
    settings: &Settings<'_>,
    directory: &Path,
    label: &str,
    (input, object, runner): (&str, &str, &str),
    flags: &[String],
    measured: bool,
    inputs: usize,
    costs: &mut serde_json::Map<String, Value>,
) -> Result<Observed> {
    let stage = if measured { "artifact" } else { "observation" };
    let mut command = Command::new(&backend.llc.path);
    command
        .current_dir(directory)
        .args(flags)
        .arg(format!("-mtriple={}", settings.triple))
        .arg(format!("-mcpu={}", settings.cpu))
        .arg("-filetype=obj")
        .args([input, "-o", object]);
    let compiled = session.run(&format!("{label}-llc"), &mut command)?;
    costs.insert(format!("{stage}_llc"), json!(compiled.elapsed_ms));
    if !process_passed(&compiled) {
        return Ok(Observed::stop(
            status_of(&compiled),
            format!(
                "The pinned llc did not compile {input}: {}",
                first_line(&compiled.stderr)
            ),
        ));
    }
    let mut command = Command::new(&backend.clang.path);
    command
        .current_dir(directory)
        .arg(&backend.harness.object)
        .arg(object)
        .arg("-o")
        .arg(runner);
    let linked = session.run(&format!("{label}-link"), &mut command)?;
    costs.insert(format!("{stage}_link"), json!(linked.elapsed_ms));
    if !process_passed(&linked) {
        return Ok(Observed::stop(
            status_of(&linked),
            format!(
                "The pinned Clang did not link {runner}: {}",
                first_line(&linked.stderr)
            ),
        ));
    }
    let mut command = Command::new(directory.join(runner));
    command
        .current_dir(directory)
        .arg(if measured { "measure" } else { "values" });
    let executed = session.run(&format!("{label}-execute"), &mut command)?;
    costs.insert(format!("{stage}_execute"), json!(executed.elapsed_ms));
    if !process_passed(&executed) {
        return Ok(Observed::stop(
            status_of(&executed),
            format!("The {runner} process did not complete"),
        ));
    }
    match parse_runner(&executed.stdout, inputs, measured, settings) {
        Ok(output) => {
            let calls = inputs as f64 * f64::from(settings.repetitions);
            let per_call = summary(&output.samples_ns, calls);
            Ok(Observed {
                stopped: None,
                values: output.values.iter().map(|value| word(*value)).collect(),
                samples_ns: output.samples_ns,
                per_call_ns: per_call,
                detail: String::new(),
            })
        }
        Err(error) => Ok(Observed::stop(Status::Unknown, format!("{error:#}"))),
    }
}

/// Summarize per-call kernel time from raw batch samples.
pub(super) fn summary(samples_ns: &[u64], calls: f64) -> Option<Value> {
    if samples_ns.is_empty() || calls <= 0.0 {
        return None;
    }
    let mut sorted: Vec<f64> = samples_ns.iter().map(|ns| *ns as f64 / calls).collect();
    sorted.sort_by(f64::total_cmp);
    let median = if sorted.len() % 2 == 1 {
        sorted[sorted.len() / 2]
    } else {
        (sorted[sorted.len() / 2 - 1] + sorted[sorted.len() / 2]) / 2.0
    };
    Some(json!({
        "minimum": sorted[0],
        "median": median,
        "maximum": sorted[sorted.len() - 1],
        "calls_per_sample": calls,
    }))
}

/// Read the default data layout that the pinned Clang reports for the frozen triple.
pub(super) fn reported_data_layout(
    session: &mut Session,
    clang: &Tool,
    triple: &str,
) -> Result<std::result::Result<String, String>> {
    let directory = session.root.join("target-probe");
    fs::create_dir_all(&directory)?;
    fs::write(directory.join("probe.c"), "int compiler_lab_probe;\n")?;
    let mut command = Command::new(&clang.path);
    command
        .current_dir(&directory)
        .arg(format!("--target={triple}"))
        .args(["-S", "-emit-llvm", "probe.c", "-o", "probe.ll"]);
    let output = session.run("target-data-layout", &mut command)?;
    if !process_passed(&output) {
        return Ok(Err(format!(
            "The pinned Clang did not emit a target probe: {}",
            first_line(&output.stderr)
        )));
    }
    let text = fs::read_to_string(directory.join("probe.ll"))?;
    Ok(text
        .lines()
        .find_map(|line| line.strip_prefix("target datalayout = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .map(str::to_owned)
        .ok_or_else(|| "The target probe names no data layout".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings<'static> {
        Settings {
            function: "noble_i64",
            triple: "x86_64-unknown-linux-gnu",
            cpu: "x86-64",
            opt_passes: "default<O2>",
            artifact_llc: &[],
            observation_llc: &[],
            harness_clang: &[],
            smt_timeout_ms: 1000,
            warmups: 1,
            samples: 2,
            repetitions: 3,
        }
    }

    #[test]
    fn runner_records_must_be_exact() {
        let meta = format!(
            "BENCH-META protocol={PROTOCOL} clock=CLOCK_MONOTONIC_RAW warmups=1 batch=2 repetitions=3 samples=2"
        );
        let good = format!(
            "VALUE 0 7\nVALUE 1 18446744073709551615\n{meta}\nBENCH 0 6 120\nBENCH 1 6 90\n"
        );
        assert_eq!(
            parse_runner(&good, 2, true, &settings()).unwrap(),
            RunnerOutput {
                values: vec![7, u64::MAX],
                samples_ns: vec![120, 90]
            }
        );
        assert_eq!(
            parse_runner("VALUE 0 7\nVALUE 1 8\n", 2, false, &settings())
                .unwrap()
                .values,
            vec![7, 8]
        );
        for (stdout, measured, expected) in [
            ("VALUE 0 7\n".to_owned(), false, "1 of 2"),
            ("VALUE 0 7\nVALUE 2 8\n".to_owned(), false, "record 1"),
            (
                "VALUE 0 7\nVALUE 1 18446744073709551616\n".to_owned(),
                false,
                "u64 range",
            ),
            ("VALUE 0 7\nVALUE 1 -1\n".to_owned(), false, "record 1"),
            (
                "VALUE 0 7\nVALUE 1 8\nVALUE 2 9\n".to_owned(),
                false,
                "extra",
            ),
            (good.clone(), false, "extra"),
            ("VALUE 0 7\nVALUE 1 8\n".to_owned(), true, "metadata"),
            (good.replace("warmups=1", "warmups=0"), true, "metadata"),
            (good.replace("BENCH 1 6 90\n", ""), true, "1 of 2"),
            (
                good.replace("BENCH 1 6 90", "BENCH 1 6 0"),
                true,
                "sample record 1",
            ),
            (
                good.replace("BENCH 1 6 90", "BENCH 1 5 90"),
                true,
                "sample record 1",
            ),
            (
                good.replace("BENCH 1 6 90", "BENCH 0 6 90"),
                true,
                "sample record 1",
            ),
            (format!("{good}BENCH 2 6 90\n"), true, "extra"),
        ] {
            let error = parse_runner(&stdout, 2, measured, &settings()).unwrap_err();
            assert!(
                format!("{error:#}").contains(expected),
                "{stdout:?}: {error:#}"
            );
        }
    }

    #[test]
    fn checker_verdicts_keep_their_claim_classes() {
        assert_eq!(verdict_status(Verdict::Correct), Status::SemanticValidation);
        assert_eq!(
            verdict_status(Verdict::CounterexampleUnreproduced),
            Status::Refuted
        );
        assert_eq!(verdict_status(Verdict::Timeout), Status::Timeout);
        assert_eq!(verdict_status(Verdict::Unsupported), Status::Unsupported);
        for verdict in [
            Verdict::BoundedOnly,
            Verdict::Unproved,
            Verdict::Unavailable,
            Verdict::StorageLimit,
            Verdict::HarnessError,
        ] {
            assert_eq!(verdict_status(verdict), Status::Unknown, "{verdict:?}");
        }
    }

    #[test]
    fn every_tool_reports_one_complete_llvm_release() {
        assert_eq!(
            llvm_version("LLVM (http://llvm.org/):\n  LLVM version 21.1.8\n  Optimized build.\n")
                .as_deref(),
            Some("21.1.8")
        );
        assert_eq!(
            llvm_version("clang version 21.1.8\nTarget: x86_64-unknown-linux-gnu\n").as_deref(),
            Some("21.1.8")
        );
        assert_eq!(llvm_version("clang version 21.1.8git\n"), None);
        assert_eq!(llvm_version("alive-tv v21.0\n"), None);
    }

    #[test]
    fn the_kernel_summary_uses_per_call_time() {
        let value = summary(&[300, 100, 200], 10.0).unwrap();
        assert_eq!(value["minimum"], 10.0);
        assert_eq!(value["median"], 20.0);
        assert_eq!(value["maximum"], 30.0);
        assert_eq!(summary(&[100, 300], 10.0).unwrap()["median"], 20.0);
        assert!(summary(&[], 10.0).is_none());
    }

    #[test]
    fn the_harness_names_the_frozen_measurement() {
        let source = harness_source("noble_i64", &[[1, u64::MAX]], &settings());
        assert!(source.contains("{UINT64_C(1), UINT64_C(18446744073709551615)},"));
        assert!(source.contains("extern uint64_t noble_i64(uint64_t, uint64_t);"));
        assert!(source.contains(&format!(
            "protocol={PROTOCOL} clock=CLOCK_MONOTONIC_RAW warmups=1"
        )));
        assert!(source.contains("repetitions=3 samples=2"));
    }

    #[test]
    fn a_non_object_has_no_machine_code() {
        assert!(machine_code(b"not an object", "noble_i64").is_err());
    }
}
