//! Teacher corpus records and canonical scalar and bounded-buffer identities.
pub mod partition;
use crate::case::Case;
use crate::engine::NativeProgram;
use crate::validation::CommonOptions;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const SCHEMA: u32 = 1;
pub const FINAL_RULE: &str = "x XOR rotate_left_u64(y,17), modulo 2^64";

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
    let mut specification = json!({"schema": SCHEMA, "word_bits": 64, "steps": case.steps,
        "arithmetic": "wrapping", "shift_mask": 63, "final_rule": FINAL_RULE});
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
    ensure!(
        !path.exists() || path.is_file(),
        "The case file is not a file at {}",
        path.display()
    );
    let bytes =
        fs::read(path).with_context(|| format!("Cannot read the case file {}", path.display()))?;
    ensure!(
        bytes.len() <= 1024 * 1024,
        "The case file exceeds the input limit"
    );
    let case: Case = serde_json::from_slice(&bytes)
        .with_context(|| format!("Decode the case file {}", path.display()))?;
    case.validate()
        .with_context(|| format!("Validate the case file {}", path.display()))?;
    Ok(case)
}

pub fn run(options: Options) -> Result<bool> {
    let session = options.common.session()?;
    let teacher_executable = file_digest(&std::env::current_exe()?)?;
    let mut records: BTreeMap<String, (Case, Vec<Value>)> = BTreeMap::new();
    for path in &options.case {
        let case = read_case(path)?;
        let id = semantic_identity(&case)?;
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
            let source = case.to_rust_probe("candidate");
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
            fs::create_dir_all(session.root.join(&directory))?;
            fs::write(session.root.join(&directory).join("source.rs"), &source)?;
            fs::write(session.root.join(&directory).join("teacher.s"), &assembly)?;
            fs::write(
                session.root.join(&directory).join("final.bin"),
                &artifact.bytes,
            )?;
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
            let spec = specification(&case);
            let compiler_input = case.to_clif()?;
            let record = json!({"schema": SCHEMA, "semantic_identity": id,
                "structural_group": group, "structural_identity": group_hash, "split": split,
                "source_language": "Canonical scalar and bounded-buffer Case rendered as Rust",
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
                "assembly_format": "Exact finalized code and constants in assembler byte directives",
                "checker": "checker.json",
                "checker_sha256": file_digest(&session.root.join(&directory).join("checker.json"))?,
                "comparison": "comparison.json", "feedback": "feedback.json",
                "feedback_identity": input_export.partition.feedback_identity,
                "scored_identity": input_export.partition.scored_identity,
                "comparison_identity": input_export.partition.identity()?,
                "native_artifact_sha256": file_digest(&session.root.join(&directory).join("artifact.json"))?,
                "correctness_oracle": "independent case evaluator"});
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
                entries.push(json!({"semantic_identity": id, "outcome": "teacher_failure", "detail": format!("{error:#}")}));
            }
        }
    }
    session.finish(&json!({"schema": SCHEMA, "kind": "teacher_corpus", "outcome": if failed {"failure"} else {"pass"},
        "deduplication": "canonical instructions and final rule, without seed or checker inputs",
        "structural_deduplication": "All constant, order, and repeat-count variants of one operation combination share one group and one split",
        "held_out_operation_combinations": groups.values().filter(|group| group["split"] == "eval").collect::<Vec<_>>(),
        "groups": groups,
        "split_rule": {"group": "instruction kinds and operation combinations, without constants or order",
            "eval_modulus": options.eval_modulus, "eval_residue": 0},
        "compiler_lab_executable_sha256": teacher_executable,
        "records": entries}), !failed)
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
            steps: vec![Step::Scalar {
                op: Op::Add,
                immediate: u64::MAX,
            }],
        }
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
        second.steps = vec![Step::Scalar {
            op: Op::Add,
            immediate: u64::MAX - 1,
        }];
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
        second.steps.push(Step::Scalar {
            op: Op::Mul,
            immediate: 1,
        });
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
