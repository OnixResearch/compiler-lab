//! Teacher corpus records and canonical scalar and bounded-buffer identities.
mod linux_target;
mod overlap;
pub mod partition;
use crate::case::Case;
use crate::engine::NativeProgram;
use crate::validation::{CommonOptions, Outcome};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const SCHEMA: u32 = 1;
pub const FINAL_RULE: &str = "x XOR rotate_left_u64(y,17), modulo 2^64";
/// The case schema 2 result folds the accumulator after every step.
pub const OBSERVED_RULE: &str = "h XOR rotate_left_u64(y,17), modulo 2^64, where h starts at 0 \
     and becomes rotate_left_u64(h,7) XOR x after every step";
const CASE_INPUT_LIMIT: u64 = 1024 * 1024;

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[arg(long, required = true)]
    pub case: Vec<PathBuf>,
    #[arg(long, default_value = "speed", value_parser = ["none", "speed", "speed_and_size"])]
    pub optimization: String,
    #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u64).range(2..))]
    pub eval_modulus: u64,
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=1000))]
    pub attempt_budget: u32,
    #[arg(long, default_value_t = 0)]
    pub feedback_budget: u32,
    /// Add a round-trip-checked mnemonic assembly target beside the exact bytes.
    #[arg(long)]
    pub mnemonic_target: bool,
    /// Select the pinned disassembler for the mnemonic target.
    #[arg(long, default_value = "llvm-objdump")]
    pub disassembler: String,
    /// Select the pinned assembler for the mnemonic target.
    #[arg(long, default_value = "clang")]
    pub assembler: String,
}

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn file_digest(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut input = fs::File::open(path)
        .with_context(|| format!("The digest input is absent at {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 16 * 1024];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub fn specification(case: &Case) -> Value {
    let final_rule = if case.observes_every_step() {
        OBSERVED_RULE
    } else {
        FINAL_RULE
    };
    let mut specification = json!({"schema": SCHEMA, "word_bits": 64, "steps": case.steps,
        "arithmetic": "wrapping", "shift_mask": 63, "final_rule": final_rule});
    if case.observes_every_step() {
        specification["case_schema"] = json!(case.schema);
        specification["operands"] = json!(
            "mixed is y XOR immediate, constant is the immediate, \
            input is y, first is the first argument, saved reads a slot that a save step wrote, \
            and a slot without a save holds 0"
        );
        specification["narrow_rule"] = json!(
            "a narrow step applies its operation to the low \
            bits of x and of the operand, masks shift counts to bits - 1, and then sign-extends \
            or zero-extends the low bits of the result"
        );
        specification["division_rule"] = json!(
            "a zero divisor keeps x, and signed division \
            of the minimum by -1 keeps x"
        );
    }
    if let Some(buffers) = &case.buffers {
        specification["buffers"] = json!({"input_len": buffers.input.len(),
            "output_len": buffers.output_len, "output_initialization": "zero before each call",
            "observations": "return word followed by output words in index order",
            "arguments": "X0=x, X1=y, X2=read-only input pointer, X3=distinct writable output pointer"});
    }
    specification
}

pub fn semantic_identity(case: &Case) -> Result<String> {
    Ok(digest(&serde_json::to_vec(&specification(case))?))
}

pub fn structural_group(case: &Case) -> Result<String> {
    let mut operations = BTreeSet::new();
    let mut kinds = BTreeSet::new();
    for step in &case.steps {
        let value = serde_json::to_value(step)?;
        kinds.insert(
            value["kind"]
                .as_str()
                .context("The step kind is absent")?
                .to_owned(),
        );
        for key in ["op", "then_op", "else_op", "condition"] {
            if let Some(value) = value.get(key) {
                operations.insert(format!("{key}:{value}"));
            }
        }
        if let crate::evaluator::Step::Switch { cases, default } = step {
            for (_, op, _) in cases {
                operations.insert(format!("switch_arm_op:{}", serde_json::to_value(op)?));
            }
            operations.insert(format!(
                "switch_default_op:{}",
                serde_json::to_value(default.0)?
            ));
        }
    }
    let mut group = json!({"kinds": kinds, "operations": operations});
    if case.buffers.is_some() {
        group["buffered"] = json!(true);
    }
    Ok(serde_json::to_string(&group)?)
}

pub fn read_case(path: &Path) -> Result<Case> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|error| {
        crate::process::map_not_found(
            error,
            || format!("The case file is absent at {}", path.display()),
            || format!("The case file is unreadable at {}", path.display()),
        )
    })?;
    read_case_file(path, file)
}

fn read_case_file(path: &Path, file: fs::File) -> Result<Case> {
    let metadata = file
        .metadata()
        .with_context(|| format!("Inspect the case file {}", path.display()))?;
    ensure!(
        metadata.is_file(),
        "The case file is not a file at {}",
        path.display()
    );
    ensure!(
        metadata.len() <= CASE_INPUT_LIMIT,
        "The case file exceeds the input limit"
    );
    let bytes = read_case_bytes(file, metadata.len() as usize)
        .with_context(|| format!("Cannot read the case file {}", path.display()))?;
    ensure!(
        bytes.len() as u64 <= CASE_INPUT_LIMIT,
        "The case file exceeds the input limit"
    );
    decode_case(path, &bytes)
}

fn read_case_bytes(input: impl Read, capacity: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(capacity + 1);
    input.take(CASE_INPUT_LIMIT + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(crate) fn decode_case(path: &Path, bytes: &[u8]) -> Result<Case> {
    let case: Case = serde_json::from_slice(bytes)
        .with_context(|| format!("The case file does not decode at {}", path.display()))?;
    case.validate()
        .with_context(|| format!("The case file at {} fails validation", path.display()))?;
    Ok(case)
}

fn append_byte_directives(source: &mut String, bytes: &[u8]) {
    use std::fmt::Write;
    for chunk in bytes.chunks(16) {
        source.push_str(".byte ");
        for (index, byte) in chunk.iter().enumerate() {
            if index != 0 {
                source.push(',');
            }
            write!(source, "{byte}").expect("Writing to a String succeeds");
        }
        source.push('\n');
    }
}

/// One decoded instruction from the pinned disassembler.
struct DecodedInstruction {
    address: usize,
    text: String,
}

/// A failed tool names its status, exit state, and first stderr line.
fn tool_failure(label: &str, output: &crate::process::ProcessOutput) -> String {
    let exit = match output.exit_code {
        Some(code) => format!("exit code {code}"),
        None => "no exit code".to_owned(),
    };
    let message = output.stderr.trim();
    if message.is_empty() {
        format!("{label}: {}, {exit}", output.status.label())
    } else {
        format!("{label}: {}, {exit}: {message}", output.status.label())
    }
}

/// Return the declared mnemonic subtree status for one teacher artifact.
fn mnemonic_target(
    directory: &Path,
    entry: &str,
    target: &str,
    bytes: &[u8],
    options: &Options,
    timeout: std::time::Duration,
) -> Result<Value> {
    let tools = json!({
        "assembler": crate::source_backend::tool_identity(
            &options.assembler,
            &["--version"],
            timeout,
        ),
        "disassembler": crate::source_backend::tool_identity(
            &options.disassembler,
            &["--version"],
            timeout,
        ),
        "target": target,
        "entry": entry,
        "options": ["--target", "-c", "-d", "--no-show-raw-insn", "-s", "-j __text"],
    });
    if !target.starts_with("aarch64-apple-darwin") {
        return Ok(json!({
            "status": "unavailable",
            "reason": "The initial mnemonic fragment supports only aarch64-apple-darwin.",
            "tools": tools,
        }));
    }
    let byte_source = directory.join("teacher.s");
    let object = directory.join("teacher.o");
    let mut assemble = std::process::Command::new(&options.assembler);
    assemble
        .arg(format!("--target={target}"))
        .arg("-c")
        .arg(&byte_source)
        .arg("-o")
        .arg(&object);
    let assembled = match crate::process::run_command(&mut assemble, timeout) {
        Ok(output) => output,
        Err(error) => {
            return Ok(json!({
                "status": "unavailable",
                "reason": format!("The assembler did not start: {error}"),
                "tools": tools,
            }));
        }
    };
    if assembled.status != crate::process::ProcessStatus::Success {
        return Ok(json!({
            "status": "unavailable",
            "reason": tool_failure("The byte source did not assemble", &assembled),
            "tools": tools,
        }));
    }
    let mut disassemble = std::process::Command::new(&options.disassembler);
    disassemble.args(["-d", "--no-show-raw-insn"]).arg(&object);
    let listing = match crate::process::run_command(&mut disassemble, timeout) {
        Ok(output) => output,
        Err(error) => {
            return Ok(json!({
                "status": "unavailable",
                "reason": format!("The disassembler did not start: {error}"),
                "tools": tools,
            }));
        }
    };
    ensure!(
        listing.status == crate::process::ProcessStatus::Success,
        "{}",
        tool_failure("The pinned disassembler failed", &listing)
    );
    let mut decoded = Vec::new();
    for line in listing.stdout.lines() {
        let trimmed = line.trim_start();
        let Some((address, text)) = trimmed.split_once(':') else {
            continue;
        };
        if address.is_empty() || !address.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(address) = usize::from_str_radix(address, 16) else {
            continue;
        };
        let text = text.trim();
        if !text.is_empty() {
            decoded.push(DecodedInstruction {
                address,
                text: text.to_owned(),
            });
        }
    }
    if decoded.is_empty() {
        return Ok(json!({
            "status": "unavailable",
            "reason": "The disassembler decoded no instruction.",
            "tools": tools,
        }));
    }
    let addresses: BTreeSet<usize> = decoded.iter().map(|item| item.address).collect();
    let mut source = format!(".text\n.p2align 2\n.globl {entry}\n{entry}:\n");
    let mut invalid = None;
    for instruction in &decoded {
        let mut words = instruction.text.split_whitespace();
        let mnemonic = words.next().unwrap_or_default();
        let branch = matches!(mnemonic, "b" | "bl" | "cbz" | "cbnz" | "tbz" | "tbnz")
            || mnemonic.starts_with("b.");
        let mut rendered = instruction.text.clone();
        if branch || mnemonic == "adr" || mnemonic == "adrp" {
            let operands = instruction.text[mnemonic.len()..].to_owned();
            let mut rest = Vec::new();
            let mut labels = 0_usize;
            for token in operands.split_whitespace() {
                if token.starts_with('<') {
                    continue;
                }
                if let Some(value) = token.strip_prefix("0x")
                    && let Ok(address) = usize::from_str_radix(value, 16)
                    && addresses.contains(&address)
                {
                    rest.push(format!(".L{address:x}"));
                    labels += 1;
                } else {
                    rest.push(token.to_owned());
                }
            }
            if branch && labels != 1 {
                invalid = Some(format!("Ambiguous branch operand: {}", instruction.text));
            }
            rendered = format!("{mnemonic} {}", rest.join(" "));
        }
        source.push_str(&format!(".L{:x}:\n\t{rendered}\n", instruction.address));
    }
    if let Some(reason) = invalid {
        return Ok(json!({
            "status": "non-round-tripping",
            "reason": reason,
            "tools": tools,
        }));
    }
    let mnemonic_source = directory.join("teacher.mnemonic.s");
    fs::write(&mnemonic_source, &source)?;
    let mnemonic_object = directory.join("teacher.mnemonic.o");
    let mut reassemble = std::process::Command::new(&options.assembler);
    reassemble
        .arg(format!("--target={target}"))
        .arg("-c")
        .arg(&mnemonic_source)
        .arg("-o")
        .arg(&mnemonic_object);
    let rebuilt = match crate::process::run_command(&mut reassemble, timeout) {
        Ok(output) => output,
        Err(error) => {
            return Ok(json!({
                "status": "unavailable",
                "reason": format!("The assembler did not start: {error}"),
                "tools": tools,
            }));
        }
    };
    if rebuilt.status != crate::process::ProcessStatus::Success {
        return Ok(json!({
            "status": "non-round-tripping",
            "reason": tool_failure("The mnemonic source did not assemble", &rebuilt),
            "tools": tools,
        }));
    }
    let mut section_dump = std::process::Command::new(&options.disassembler);
    section_dump
        .args(["-s", "-j", "__text"])
        .arg(&mnemonic_object);
    let section = match crate::process::run_command(&mut section_dump, timeout) {
        Ok(output) => output,
        Err(error) => {
            return Ok(json!({
                "status": "unavailable",
                "reason": format!("The disassembler did not start: {error}"),
                "tools": tools,
            }));
        }
    };
    ensure!(
        section.status == crate::process::ProcessStatus::Success,
        "{}",
        tool_failure("The section dump failed", &section)
    );
    let mut rebuilt_bytes = Vec::new();
    for line in section.stdout.lines() {
        let trimmed = line.trim_start();
        let mut words = trimmed.split_whitespace();
        let Some(offset) = words.next() else {
            continue;
        };
        if offset.len() > 4 || !offset.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        for word in words.take(4) {
            if word.len() < 8 || !word.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                break;
            }
            rebuilt_bytes.extend(
                (0..word.len())
                    .step_by(2)
                    .map(|index| u8::from_str_radix(&word[index..index + 2], 16))
                    .collect::<Result<Vec<_>, _>>()?,
            );
        }
    }
    let admitted = rebuilt_bytes == bytes;
    Ok(json!({
        "status": if admitted { "admitted" } else { "non-round-tripping" },
        "reason": if admitted {
            "Reassembly reproduces the exact finalized artifact bytes.".to_owned()
        } else {
            format!("Reassembly produced {} bytes, not the {} finalized bytes.", rebuilt_bytes.len(), bytes.len())
        },
        "mnemonic_source": "teacher.mnemonic.s",
        "mnemonic_sha256": digest(source.as_bytes()),
        "rebuilt_sha256": digest(&rebuilt_bytes),
        "instructions": decoded.len(),
        "tools": tools,
    }))
}

pub fn run(options: Options) -> Result<bool> {
    let session = options.common.session()?;
    let timeout = std::time::Duration::from_millis(options.common.timeout_ms);
    let linux = linux_target::build_profile();
    if linux.is_some() {
        session.write(
            "linux-target-prerequisites.json",
            &linux_target::prerequisites()?,
        )?;
    }
    let teacher_executable = file_digest(&std::env::current_exe()?)?;
    let mut records: BTreeMap<String, (Case, Vec<Value>)> = BTreeMap::new();
    for path in &options.case {
        let case = read_case(path)?;
        let id = if linux.is_some() {
            digest(&serde_json::to_vec(&linux_target::linux_specification(
                &case,
            ))?)
        } else {
            semantic_identity(&case)?
        };
        let checker = json!({"seed": case.seed, "inputs": case.inputs, "buffers": case.buffers,
            "expected": case.expected(), "source_path": path});
        records
            .entry(id)
            .or_insert_with(|| (case, Vec::new()))
            .1
            .push(checker);
    }
    let mut entries = Vec::new();
    let mut groups: BTreeMap<String, Value> = BTreeMap::new();
    let mut failed = false;
    for (id, (case, mut checkers)) in records {
        let group = structural_group(&case)?;
        let group_hash = digest(group.as_bytes());
        let residue = u64::from_str_radix(&group_hash[..16], 16)? % options.eval_modulus;
        let split = if residue == 0 { "eval" } else { "train" };
        let entry = groups.entry(group_hash.clone()).or_insert_with(|| {
            json!({
            "structural_identity": group_hash, "definition": group, "split": split, "members": []})
        });
        entry["members"]
            .as_array_mut()
            .context("The group member list is absent")?
            .push(json!(id));
        let directory = format!("{split}/{id}");
        let record = (|| -> Result<Value> {
            let (program, artifact) =
                NativeProgram::compile_with_artifact(&case, &options.optimization)?;
            if artifact.target.contains("linux") {
                linux_target::Profile::for_target(&artifact.target)
                    .context("The teacher target has no supported GNU/Linux ABI profile")?
                    .check_teacher(&artifact)?;
            }
            let source = case.to_rust_probe("candidate");
            let entry = if artifact.target.contains("apple") {
                "_candidate"
            } else {
                "candidate"
            };
            let assembly = if let Some(profile) = linux {
                profile.byte_source(&artifact.bytes)
            } else {
                let mut assembly = format!(".text\n.p2align 2\n.globl {entry}\n{entry}:\n");
                append_byte_directives(&mut assembly, &artifact.bytes);
                assembly
            };
            fs::create_dir_all(session.root.join(&directory))?;
            fs::write(session.root.join(&directory).join("source.rs"), &source)?;
            fs::write(session.root.join(&directory).join("teacher.s"), &assembly)?;
            fs::write(
                session.root.join(&directory).join("final.bin"),
                &artifact.bytes,
            )?;
            let mnemonic = if !options.mnemonic_target {
                json!({"status": "not_requested", "reason": "Pass --mnemonic-target to add the experimental mnemonic view."})
            } else if let Some(profile) = linux {
                profile.mnemonic(&session.root.join(&directory), &artifact, &options, timeout)
            } else {
                mnemonic_target(
                    &session.root.join(&directory),
                    entry,
                    &artifact.target,
                    &artifact.bytes,
                    &options,
                    timeout,
                )?
            };
            session.write(&format!("{directory}/artifact.json"), &artifact)?;
            let mut agreement = true;
            let mut evidence_case = case.clone();
            for checker in &mut checkers {
                evidence_case.inputs = serde::Deserialize::deserialize(&checker["inputs"])?;
                evidence_case.buffers = serde::Deserialize::deserialize(&checker["buffers"])?;
                evidence_case.validate()?;
                let actual = program.execute(&evidence_case);
                let expected: Vec<u64> = serde::Deserialize::deserialize(&checker["expected"])?;
                agreement &= actual == expected;
                checker["teacher_actual"] = json!(actual);
            }
            session.write(&format!("{directory}/checker.json"), &checkers)?;
            let mut feedback_cases = Vec::new();
            for checker in &checkers {
                feedback_cases.push(Case {
                    schema: case.schema,
                    seed: serde::Deserialize::deserialize(&checker["seed"])?,
                    inputs: serde::Deserialize::deserialize(&checker["inputs"])?,
                    steps: case.steps.clone(),
                    buffers: serde::Deserialize::deserialize(&checker["buffers"])?,
                    contract: case.contract.clone(),
                });
            }
            let input_export = partition::Partition::create(
                feedback_cases,
                options.attempt_budget,
                options.feedback_budget,
            )?;
            input_export.write(&session.root.join(&directory))?;
            ensure!(
                agreement,
                "The teacher result differs from the independent evaluator"
            );
            let spec = if linux.is_some() {
                linux_target::linux_specification(&case)
            } else {
                specification(&case)
            };
            let compiler_input = case.to_clif()?;
            let mut record = json!({"schema": SCHEMA, "semantic_identity": id,
                "structural_group": group, "structural_identity": group_hash, "split": split,
                "source_language": "The source language is a canonical scalar or bounded-buffer case rendered as Rust.",
                "prompt": {"source": source, "specification": spec, "entry": entry,
                    "abi": artifact.call_convention, "target": artifact.target,
                    "target_features": artifact.isa_flags},
                "teacher": {"compiler": artifact.compiler, "optimization": artifact.optimization,
                    "flags": artifact.flags, "isa_flags": artifact.isa_flags, "compiler_input": compiler_input,
                    "compiler_input_kind": "Cranelift IR built from the Case",
                    "compiler_input_sha256": digest(compiler_input.as_bytes()),
                    "compiler_lab_executable_sha256": teacher_executable,
                    "assembly": assembly, "final_bytes": artifact.bytes,
                    "source_sha256": digest(source.as_bytes()),
                    "assembly_sha256": digest(assembly.as_bytes()),
                    "bytes_sha256": digest(&artifact.bytes),
                    "specification_sha256": digest(&serde_json::to_vec(&spec)?)},
                "assembly_format": "The assembly holds the exact finalized code and constants as assembler byte directives.",
                "mnemonic_target": mnemonic,
                "checker": "checker.json",
                "checker_sha256": file_digest(&session.root.join(&directory).join("checker.json"))?,
                "comparison": "comparison.json", "feedback": "feedback.json",
                "feedback_identity": input_export.partition.feedback_identity,
                "scored_identity": input_export.partition.scored_identity,
                "comparison_identity": input_export.partition.identity()?,
                "native_artifact_sha256": file_digest(&session.root.join(&directory).join("artifact.json"))?,
                "correctness_oracle": "independent case evaluator"});
            if let Some(profile) = linux {
                record["prompt"]["abi_contract"] = profile.contract(case.buffers.is_some());
                record["target_stages"] = profile.evidence(&artifact, &record["mnemonic_target"]);
            }
            session.write(&format!("{directory}/record.json"), &record)?;
            Ok(
                json!({"semantic_identity": id, "structural_identity": group_hash,
                "split": split, "record": format!("{directory}/record.json"),
                "record_sha256": file_digest(&session.root.join(&directory).join("record.json"))?, "outcome": "pass"}),
            )
        })();
        match record {
            Ok(value) => entries.push(value),
            Err(error) => {
                failed = true;
                entries.push(json!({"semantic_identity": id, "structural_identity": group_hash, "split": split,
                    "outcome": "teacher_failure", "detail": format!("{error:#}")}));
            }
        }
    }
    let mut report = json!({"schema": SCHEMA, "kind": "teacher_corpus",
        "outcome": corpus_outcome(failed).label(),
        "detail": corpus_detail(options.case.len(), &entries, failed),
        "deduplication": "The key holds canonical instructions and the final rule, without the seed or the checker inputs.",
        "structural_deduplication": "All constant, order, and repeat-count variants of one operation combination share one group and one split",
        "held_out_operation_combinations": groups.values().filter(|group| group["split"] == "eval").collect::<Vec<_>>(),
        "groups": groups,
        "split_rule": {"group": "instruction kinds and operation combinations, without constants or order",
            "eval_modulus": options.eval_modulus, "eval_residue": 0},
        "compiler_lab_executable_sha256": teacher_executable});
    if linux.is_some() {
        report["linux_target_prerequisites"] = json!("linux-target-prerequisites.json");
        report["linux_target_prerequisites_sha256"] =
            file_digest(&session.root.join("linux-target-prerequisites.json"))?.into();
    }
    report["byte_overlap"] = overlap::report(&session.root, &entries)?;
    report["records"] = Value::Array(entries);
    session.finish(&report, !failed)
}

/// The corpus outcome in the vocabulary that every report shares.
fn corpus_outcome(failed: bool) -> Outcome {
    if failed { Outcome::Fail } else { Outcome::Pass }
}

/// The first teacher failure names its cause, and a pass names the record count.
fn corpus_detail(cases: usize, entries: &[Value], failed: bool) -> String {
    if failed
        && let Some(entry) = entries
            .iter()
            .find(|entry| entry["outcome"] == "teacher_failure")
    {
        let identity = entry["semantic_identity"]
            .as_str()
            .unwrap_or("an unnamed case");
        let cause = entry["detail"].as_str().unwrap_or("no cause");
        return format!("The teacher failed for {identity}: {cause}.");
    }
    let noun = if entries.len() == 1 {
        "record"
    } else {
        "records"
    };
    let case_noun = if cases == 1 { "case" } else { "cases" };
    format!(
        "The teacher exported {} {noun} from {cases} {case_noun}.",
        entries.len()
    )
}

/// A pass names its record count, and a teacher failure names its cause.
#[test]
fn a_corpus_detail_names_its_state() {
    let passed = vec![json!({"outcome": "pass"})];
    assert_eq!(corpus_outcome(false).label(), "pass");
    assert_eq!(
        corpus_detail(1, &passed, false),
        "The teacher exported 1 record from 1 case."
    );
    assert_eq!(
        corpus_detail(2, &passed, false),
        "The teacher exported 1 record from 2 cases."
    );
    let failed = vec![
        json!({"outcome": "pass"}),
        json!({"outcome": "teacher_failure", "semantic_identity": "case-7", "detail": "The loop limit is zero"}),
    ];
    assert_eq!(corpus_outcome(true).label(), "fail");
    assert_eq!(
        corpus_detail(2, &failed, true),
        "The teacher failed for case-7: The loop limit is zero."
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evaluator::Step;
    use crate::integer::Op;

    fn case() -> Case {
        Case {
            buffers: None,
            contract: None,
            schema: crate::case::SCHEMA,
            seed: 1,
            inputs: vec![[0, 0]],
            steps: vec![Step::scalar(Op::Add, u64::MAX)],
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_open_case_file_cannot_be_a_fifo() -> Result<()> {
        use std::ffi::CString;
        use std::io::Write;
        use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt};

        let directory = tempfile::tempdir()?;
        let path = directory.path().join("case.json");
        let name = CString::new(path.as_os_str().as_bytes())?;
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)?;
        let mut writer = fs::OpenOptions::new().write(true).open(&path)?;
        writer.write_all(&serde_json::to_vec(&case())?)?;
        drop(writer);
        assert!(
            read_case_file(&path, file).is_err(),
            "An opened FIFO cannot supply a case"
        );
        Ok(())
    }

    #[test]
    fn case_files_preserve_exact_limit_bytes_and_regular_aliases() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("case.json");
        let original = case();
        let mut bytes = serde_json::to_vec(&original)?;
        bytes.resize(CASE_INPUT_LIMIT as usize, b' ');
        fs::write(&path, &bytes)?;
        let actual = read_case(&path)?;
        assert_eq!(actual.inputs, original.inputs);
        assert_eq!(semantic_identity(&actual)?, semantic_identity(&original)?);
        #[cfg(unix)]
        {
            let alias = directory.path().join("alias.json");
            std::os::unix::fs::symlink(&path, &alias)?;
            let actual = read_case(&alias)?;
            assert_eq!(actual.inputs, original.inputs);
            assert_eq!(semantic_identity(&actual)?, semantic_identity(&original)?);
        }
        bytes.push(b' ');
        fs::write(&path, bytes)?;
        assert!(read_case(&path).is_err());
        Ok(())
    }

    #[test]
    fn case_input_growth_stops_at_the_byte_limit() -> Result<()> {
        use std::io::{Seek, Write};

        let directory = tempfile::tempdir()?;
        let path = directory.path().join("case.json");
        let mut bytes = serde_json::to_vec(&case())?;
        bytes.resize(CASE_INPUT_LIMIT as usize, b' ');
        fs::write(&path, &bytes)?;
        let mut file = fs::File::open(&path)?;
        let capacity = file.metadata()?.len() as usize;
        bytes.fill(b' ');
        fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(&bytes)?;
        let captured = read_case_bytes(&mut file, capacity)?;
        assert_eq!(captured.len() as u64, CASE_INPUT_LIMIT + 1);
        assert_eq!(file.stream_position()?, CASE_INPUT_LIMIT + 1);
        Ok(())
    }

    /// A scalar and branch case round-trip their mnemonic targets.
    #[ignore = "Needs clang, llvm-objdump, and an aarch64 Apple target"]
    #[test]
    fn a_mnemonic_target_round_trips_scalar_and_branch_cases() {
        let root = tempfile::tempdir().unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/validation/assembly_proof");
        let options = Options {
            common: CommonOptions {
                out: root.path().join("dataset"),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 30_000,
                max_storage_mib: 2048,
                min_free_mib: 128,
                check_lifecycle: false,
            },
            case: vec![fixtures.join("scalar.json"), fixtures.join("branch.json")],
            optimization: "speed".to_owned(),
            eval_modulus: 5,
            attempt_budget: 1,
            feedback_budget: 0,
            mnemonic_target: true,
            disassembler: "llvm-objdump".to_owned(),
            assembler: "clang".to_owned(),
        };
        assert!(run(options).unwrap());
        let records: Vec<PathBuf> = ["train", "eval"]
            .iter()
            .filter_map(|split| {
                fs::read_dir(root.path().join("dataset").join(split))
                    .ok()
                    .map(|entries| {
                        entries
                            .map(|entry| entry.unwrap().path().join("record.json"))
                            .collect::<Vec<_>>()
                    })
            })
            .flatten()
            .collect();
        assert_eq!(records.len(), 2);
        let mut admitted = 0;
        let mut branches = 0;
        for path in records {
            let record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            let target = &record["mnemonic_target"];
            assert_eq!(target["status"], "admitted", "{target}");
            assert_eq!(target["rebuilt_sha256"], record["teacher"]["bytes_sha256"]);
            let source =
                fs::read_to_string(path.parent().unwrap().join("teacher.mnemonic.s")).unwrap();
            branches += source
                .lines()
                .filter(|line| {
                    let line = line.trim();
                    line.starts_with("b ") || line.starts_with("b.") || line.starts_with("cbz ")
                })
                .count();
            admitted += 1;
        }
        assert_eq!(admitted, 2);
        assert!(branches > 0, "The branch case keeps its target");
    }

    /// Changed bytes, unsupported targets, and absent tools stay explicit.
    #[ignore = "Needs clang, llvm-objdump, and an aarch64 Apple target"]
    #[test]
    fn a_changed_artifact_does_not_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let case = read_case(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/validation/assembly_proof/branch.json"),
        )
        .unwrap();
        let (_, artifact) = NativeProgram::compile_with_artifact(&case, "speed").unwrap();
        let entry = if artifact.target.contains("apple") {
            "_candidate"
        } else {
            "candidate"
        };
        let mut assembly = format!(".text\n.p2align 2\n.globl {entry}\n{entry}:\n");
        for bytes in artifact.bytes.chunks(16) {
            assembly.push_str(".byte ");
            assembly.push_str(
                &bytes
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            );
            assembly.push('\n');
        }
        fs::write(directory.path().join("teacher.s"), &assembly).unwrap();
        let mut options = Options {
            common: CommonOptions {
                out: directory.path().join("unused"),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 30_000,
                max_storage_mib: 2048,
                min_free_mib: 0,
                check_lifecycle: false,
            },
            case: Vec::new(),
            optimization: "speed".to_owned(),
            eval_modulus: 5,
            attempt_budget: 1,
            feedback_budget: 0,
            mnemonic_target: true,
            disassembler: "llvm-objdump".to_owned(),
            assembler: "clang".to_owned(),
        };
        if !artifact.target.starts_with("aarch64-apple-darwin") {
            return;
        }
        let mut changed = artifact.bytes.clone();
        changed[0] ^= 1;
        let rejected = mnemonic_target(
            directory.path(),
            entry,
            &artifact.target,
            &changed,
            &options,
            std::time::Duration::from_millis(120_000),
        )
        .unwrap();
        assert_eq!(rejected["status"], "non-round-tripping", "{rejected}");
        let unsupported = mnemonic_target(
            directory.path(),
            entry,
            "x86_64-unknown-linux-gnu",
            &artifact.bytes,
            &options,
            std::time::Duration::from_millis(120_000),
        )
        .unwrap();
        assert_eq!(unsupported["status"], "unavailable", "{unsupported}");
        options.assembler = "/absent/clang".to_owned();
        let absent = mnemonic_target(
            directory.path(),
            entry,
            &artifact.target,
            &artifact.bytes,
            &options,
            std::time::Duration::from_millis(120_000),
        )
        .unwrap();
        assert_eq!(absent["status"], "unavailable", "{absent}");
    }

    #[test]
    fn semantic_identity_excludes_seed_and_examples() {
        let first = case();
        let mut second = first.clone();
        second.seed = 99;
        second.inputs = vec![[u64::MAX, 17]];
        assert_eq!(
            semantic_identity(&first).unwrap(),
            semantic_identity(&second).unwrap()
        );
        assert_eq!(
            first.to_rust_probe("candidate"),
            second.to_rust_probe("candidate")
        );
    }

    #[test]
    fn semantic_identity_retains_all_constant_bits() {
        let first = case();
        let mut second = first.clone();
        second.steps = vec![Step::scalar(Op::Add, u64::MAX - 1)];
        assert_ne!(
            semantic_identity(&first).unwrap(),
            semantic_identity(&second).unwrap()
        );
        assert!(
            specification(&first)
                .to_string()
                .contains("18446744073709551615")
        );
        assert_eq!(
            structural_group(&first).unwrap(),
            structural_group(&second).unwrap()
        );
    }

    #[test]
    fn operation_combinations_define_split_groups() {
        let first = case();
        let mut second = first.clone();
        second.steps.push(Step::scalar(Op::Mul, 1));
        assert_ne!(
            structural_group(&first).unwrap(),
            structural_group(&second).unwrap()
        );
        let mut reordered = second.clone();
        reordered.steps.reverse();
        assert_eq!(
            structural_group(&second).unwrap(),
            structural_group(&reordered).unwrap()
        );
    }
}

#[cfg(test)]
mod buffer_tests {
    use super::*;
    use crate::case::Buffers;
    use crate::evaluator::Step;

    #[test]
    fn buffer_values_are_checker_data_but_lengths_define_semantics() {
        let first = Case {
            schema: crate::case::SCHEMA,
            seed: 1,
            inputs: vec![[1, 2]],
            steps: vec![Step::Load { index: 0 }, Step::Store { index: 0 }],
            buffers: Some(Buffers {
                input: vec![9_876_543_210_012_345_678],
                output_len: 2,
            }),
            contract: None,
        };
        let mut second = first.clone();
        second.buffers.as_mut().unwrap().input[0] = 17;
        assert_eq!(
            semantic_identity(&first).unwrap(),
            semantic_identity(&second).unwrap()
        );
        assert_eq!(
            first.to_rust_probe("candidate"),
            second.to_rust_probe("candidate")
        );
        assert!(
            !specification(&first)
                .to_string()
                .contains("9876543210012345678")
        );
        second.buffers.as_mut().unwrap().input.push(0);
        assert_ne!(
            semantic_identity(&first).unwrap(),
            semantic_identity(&second).unwrap()
        );
        second = first.clone();
        second.buffers.as_mut().unwrap().output_len += 1;
        assert_ne!(
            semantic_identity(&first).unwrap(),
            semantic_identity(&second).unwrap()
        );
    }
}

#[cfg(test)]
mod switch_tests {
    use super::*;
    use crate::evaluator::Step;
    use crate::integer::Op;

    #[test]
    fn switch_groups_retain_arm_and_default_operation_combinations() {
        let first = Case {
            schema: crate::case::SCHEMA,
            seed: 1,
            inputs: vec![[0, 0]],
            steps: vec![Step::Switch {
                cases: vec![(0, Op::Add, 1), (u64::MAX, Op::Mul, u64::MAX)],
                default: (Op::Xor, 0),
            }],
            buffers: None,
            contract: None,
        };
        let mut second = first.clone();
        second.steps = vec![Step::Switch {
            cases: vec![(7, Op::Mul, 17), (3, Op::Add, 99)],
            default: (Op::Xor, u64::MAX),
        }];
        assert_eq!(
            structural_group(&first).unwrap(),
            structural_group(&second).unwrap()
        );
        assert_ne!(
            semantic_identity(&first).unwrap(),
            semantic_identity(&second).unwrap()
        );
        second.steps = vec![Step::Switch {
            cases: vec![(0, Op::And, 1)],
            default: (Op::Xor, 0),
        }];
        assert_ne!(
            structural_group(&first).unwrap(),
            structural_group(&second).unwrap()
        );
        second.steps = vec![Step::Switch {
            cases: vec![(0, Op::Add, 1), (u64::MAX, Op::Mul, u64::MAX)],
            default: (Op::Sub, 0),
        }];
        assert_ne!(
            structural_group(&first).unwrap(),
            structural_group(&second).unwrap()
        );
    }
}
