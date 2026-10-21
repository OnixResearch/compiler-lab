use crate::lab::{reserve_directory, write_json};
use crate::panic_probe::{self, PanicCheck, Scenario};
use anyhow::{Context, Result, ensure};
use compiler_lab::{
    case::{self, Case},
    engine,
    process::ProcessStatus,
    rust_backend::{RustBackend, RustRunner},
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::time::Duration;

pub(crate) const SCHEMA: u32 = 3;
const MAX_CASES: u32 = 32;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeReport {
    pub schema: u32,
    pub cases: Vec<ProbeCase>,
    pub panics: Vec<PanicCheck>,
    pub unsupported_panics: Vec<Scenario>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProbeCase {
    pub seed: u64,
    pub expected: Vec<u64>,
    pub interpreter: Vec<u64>,
    pub none: Vec<u64>,
    pub speed: Vec<u64>,
    pub speed_and_size: Vec<u64>,
    pub rustc: Vec<u64>,
    pub wasm_cranelift: Vec<u64>,
    pub wasm_winch: Vec<u64>,
}

impl ProbeReport {
    pub fn numeric_passed(&self) -> bool {
        self.schema == SCHEMA
            && !self.cases.is_empty()
            && self.cases.len() <= MAX_CASES as usize
            && self.cases.iter().all(|case| {
                !case.expected.is_empty()
                    && case.expected.len() <= case::MAX_INPUTS
                    && case.interpreter == case.expected
                    && case.none == case.expected
                    && case.speed == case.expected
                    && case.speed_and_size == case.expected
                    && case.rustc == case.expected
                    && case.wasm_cranelift == case.expected
                    && case.wasm_winch == case.expected
            })
    }

    pub fn passed(&self) -> bool {
        self.numeric_passed()
            && self.unsupported_panics.is_empty()
            && self.panics.len() == Scenario::ALL.len()
            && self
                .panics
                .iter()
                .zip(Scenario::ALL)
                .all(|(check, scenario)| check.scenario == scenario && check.passed())
    }

    pub fn numeric_semantic_eq(&self, other: &Self) -> bool {
        self.schema == other.schema && self.cases == other.cases
    }

    pub fn semantic_eq(&self, other: &Self) -> bool {
        self.numeric_semantic_eq(other)
            && self.unsupported_panics == other.unsupported_panics
            && self.panics.len() == other.panics.len()
            && self
                .panics
                .iter()
                .zip(&other.panics)
                .all(|(left, right)| left.semantic_eq(right))
    }
}

fn run_engine(case: &Case, mode: &str) -> Result<Vec<u64>> {
    let values = engine::run(case, mode).with_context(|| format!("mode {mode}"))?;
    ensure!(
        values.len() == case.inputs.len(),
        "mode {mode}: expected {} results, received {}",
        case.inputs.len(),
        values.len()
    );
    Ok(values)
}

fn parse_output(output: &str, input_count: usize) -> Result<Vec<u64>> {
    let values = output
        .lines()
        .enumerate()
        .map(|(index, line)| {
            ensure!(
                !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit()),
                "result {index} is not an unsigned decimal integer"
            );
            line.parse::<u64>()
                .with_context(|| format!("result {index} exceeds the unsigned 64-bit range"))
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        values.len() == input_count,
        "expected {input_count} results, received {}",
        values.len()
    );
    Ok(values)
}

pub fn run(
    cases: u32,
    seed: u64,
    size: usize,
    work: &Path,
    toolchain: &str,
    timeout: Duration,
    numeric_only: bool,
) -> Result<ProbeReport> {
    ensure!(
        (1..=MAX_CASES).contains(&cases),
        "probe case count must be 1..={MAX_CASES}"
    );
    ensure!(
        (3..=case::MAX_STEPS).contains(&size),
        "probe size must be 3..={}",
        case::MAX_STEPS
    );
    ensure!(!toolchain.is_empty(), "toolchain must not be empty");
    ensure!(!timeout.is_zero(), "process timeout must be positive");
    reserve_directory(work)?;
    let mut runner = None;
    let mut report = ProbeReport {
        schema: SCHEMA,
        cases: Vec::with_capacity(cases as usize),
        panics: Vec::with_capacity(Scenario::ALL.len()),
        unsupported_panics: if numeric_only {
            Scenario::ALL.to_vec()
        } else {
            Vec::new()
        },
    };
    if !numeric_only {
        let binary =
            std::env::current_exe().context("Find the candidate binary for panic checks")?;
        for scenario in Scenario::ALL {
            let directory = work.join(format!("panic-{}", scenario.name()));
            fs::create_dir(&directory)
                .with_context(|| format!("Create {}", directory.display()))?;
            let check = panic_probe::run(&binary, scenario, timeout)?;
            fs::write(directory.join("stdout.txt"), &check.execution.stdout)?;
            fs::write(directory.join("stderr.txt"), &check.execution.stderr)?;
            write_json(&directory.join("report.json"), &check)?;
            report.panics.push(check);
        }
    }
    write_json(&work.join("report.json"), &report).context("Preserve panic results")?;
    for index in 0..cases {
        let case_seed = seed.wrapping_add(u64::from(index));
        let directory = work.join(format!("case-{index:04}-{case_seed:016x}"));
        fs::create_dir(&directory)
            .with_context(|| format!("seed {case_seed}: create {}", directory.display()))?;
        let result = (|| -> Result<ProbeCase> {
            let original = case::generate(case_seed, size);
            original
                .validate()
                .context("mode model: validate original case")?;
            let expected = original.expected();
            write_json(&directory.join("case.json"), &original).context("mode JSON: write case")?;
            let serialized =
                fs::read(directory.join("case.json")).context("mode JSON: read case")?;
            let replay: Case =
                serde_json::from_slice(&serialized).context("mode JSON: decode case")?;
            replay.validate().context("mode JSON: validate case")?;
            ensure!(
                replay.inputs.len() == expected.len(),
                "mode JSON: replay input count differs from the original model"
            );
            fs::write(directory.join("case.rs"), replay.to_rust())
                .context("mode rustc: preserve Rust source")?;
            let clif = replay
                .to_clif()
                .context("mode Cranelift: create CLIF source")?;
            fs::write(directory.join("case.clif"), clif)
                .context("mode Cranelift: preserve CLIF source")?;
            let wasm = compiler_lab::wasm::encode(&replay).context("mode Wasm: encode binary")?;
            fs::write(directory.join("case.wasm"), &wasm).context("mode Wasm: preserve binary")?;

            let interpreter = run_engine(&replay, "interpreter")?;
            let none = run_engine(&replay, "none")?;
            let speed = run_engine(&replay, "speed")?;
            let speed_and_size = run_engine(&replay, "speed_and_size")?;
            let wasm_cranelift = compiler_lab::wasm::run_encoded(&replay, &wasm, "cranelift")
                .context("mode Wasm Cranelift: execute case")?;
            let wasm_winch = compiler_lab::wasm::run_encoded(&replay, &wasm, "winch")
                .context("mode Wasm Winch: execute case")?;
            if runner.is_none() {
                runner = Some(
                    RustRunner::new(work, toolchain, timeout)
                        .context("mode rustc: initialize runner")?,
                );
            }
            let rust_run = runner
                .as_mut()
                .context("mode rustc: no runner")?
                .run(&replay, RustBackend::Rustc, 0)
                .context("mode rustc: compile and execute case");
            let cleanup = runner
                .as_mut()
                .context("mode rustc: no runner")?
                .cleanup_targets();
            match &cleanup {
                Ok(removed) => write_json(&directory.join("cleanup.json"), removed)?,
                Err(error) => {
                    fs::write(directory.join("cleanup-error.txt"), format!("{error:#}\n"))?
                }
            }
            let rust_run = rust_run?;
            write_json(&directory.join("rust-run.json"), &rust_run)
                .context("mode rustc: preserve execution evidence")?;
            cleanup.context("Remove the completed probe target")?;
            ensure!(
                rust_run.build.status == ProcessStatus::Success,
                "mode rustc: build status {:?}",
                rust_run.build.status
            );
            ensure!(
                rust_run.backend_verified,
                "mode rustc: compiler selection is not verified"
            );
            let execution = rust_run
                .execution
                .as_ref()
                .context("mode rustc: no execution result")?;
            ensure!(
                execution.status == ProcessStatus::Success,
                "mode rustc: execution status {:?}",
                execution.status
            );
            let rustc = parse_output(&execution.stdout, replay.inputs.len())
                .context("mode rustc: invalid output")?;
            let result = ProbeCase {
                seed: case_seed,
                expected,
                interpreter,
                none,
                speed,
                speed_and_size,
                rustc,
                wasm_cranelift,
                wasm_winch,
            };
            write_json(&directory.join("report.json"), &result).context("preserve case report")?;
            Ok(result)
        })()
        .with_context(|| format!("probe seed {case_seed}"));
        match result {
            Ok(case) => {
                report.cases.push(case);
                write_json(&work.join("report.json"), &report).context("Preserve probe results")?;
            }
            Err(error) => {
                fs::write(directory.join("error.txt"), format!("{error:#}\n")).with_context(
                    || format!("seed {case_seed}: preserve probe error: {error:#}"),
                )?;
                return Err(error);
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matching_report() -> ProbeReport {
        ProbeReport {
            schema: SCHEMA,
            cases: vec![ProbeCase {
                seed: 0,
                expected: vec![0, u64::MAX],
                interpreter: vec![0, u64::MAX],
                none: vec![0, u64::MAX],
                speed: vec![0, u64::MAX],
                speed_and_size: vec![0, u64::MAX],
                rustc: vec![0, u64::MAX],
                wasm_cranelift: vec![0, u64::MAX],
                wasm_winch: vec![0, u64::MAX],
            }],
            panics: panic_probe::passing_checks(),
            unsupported_panics: Vec::new(),
        }
    }

    #[test]
    fn numeric_only_reports_accept_numbers_but_not_complete_checks() {
        let reference = matching_report();
        let mut report = matching_report();
        report.panics.clear();
        report.unsupported_panics = Scenario::ALL.to_vec();
        assert!(report.numeric_passed());
        assert!(!report.passed());
        assert!(report.numeric_semantic_eq(&reference));
        assert!(!report.semantic_eq(&reference));
        let encoded = serde_json::to_value(&report).unwrap();
        assert_eq!(
            encoded["unsupported_panics"],
            serde_json::to_value(Scenario::ALL).unwrap()
        );
        let decoded: ProbeReport = serde_json::from_value(encoded).unwrap();
        assert!(decoded.numeric_passed());
        assert!(!decoded.passed());
    }

    #[test]
    fn unsupported_panics_cannot_hide_a_numeric_mismatch() {
        for mode in 0..7 {
            let mut report = matching_report();
            report.panics.clear();
            report.unsupported_panics = Scenario::ALL.to_vec();
            let case = &mut report.cases[0];
            let values = match mode {
                0 => &mut case.interpreter,
                1 => &mut case.none,
                2 => &mut case.speed,
                3 => &mut case.speed_and_size,
                4 => &mut case.rustc,
                5 => &mut case.wasm_cranelift,
                _ => &mut case.wasm_winch,
            };
            values[0] = 1;
            assert!(!report.numeric_passed());
            assert!(!report.passed());
        }
    }

    #[test]
    fn numeric_success_cannot_hide_panic_failures() {
        for index in 0..Scenario::ALL.len() {
            let mut report = matching_report();
            report.panics[index].execution.stdout = report.panics[index]
                .execution
                .stdout
                .replace("drop:middle\n", "");
            assert!(!report.passed());
        }
        let mut report = matching_report();
        report.panics.pop();
        assert!(!report.passed());
        let mut report = matching_report();
        report.panics.swap(0, 1);
        assert!(!report.passed());
    }

    #[test]
    fn semantic_equality_excludes_variable_process_evidence() {
        let reference = matching_report();
        let mut candidate = matching_report();
        for check in &mut candidate.panics {
            check.execution.elapsed_ms = 991;
            check.execution.stderr = format!(
                "thread 'other' panicked at /different/source.rs:999:2:\n{}\naddress: 0x1234\n",
                check.expected.panic_payload,
            );
        }
        assert!(candidate.passed());
        assert!(candidate.semantic_eq(&reference));
        let encoded = serde_json::to_vec(&candidate).unwrap();
        let decoded: ProbeReport = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.panics[0].execution.elapsed_ms, 991);
        assert!(decoded.panics[0].execution.stderr.contains("0x1234"));
    }

    #[test]
    fn old_probe_schema_and_absent_panic_evidence_fail() {
        let mut report = matching_report();
        report.schema = 1;
        assert!(!report.passed());
        let mut encoded = serde_json::to_value(matching_report()).unwrap();
        encoded.as_object_mut().unwrap().remove("panics");
        assert!(serde_json::from_value::<ProbeReport>(encoded).is_err());
        let mut encoded = serde_json::to_value(matching_report()).unwrap();
        encoded
            .as_object_mut()
            .unwrap()
            .remove("unsupported_panics");
        assert!(serde_json::from_value::<ProbeReport>(encoded).is_err());
    }

    #[test]
    fn every_mode_must_match_the_model() {
        assert!(matching_report().passed());
        for mode in 0..7 {
            let mut report = matching_report();
            let case = &mut report.cases[0];
            let values = match mode {
                0 => &mut case.interpreter,
                1 => &mut case.none,
                2 => &mut case.speed,
                3 => &mut case.speed_and_size,
                4 => &mut case.rustc,
                5 => &mut case.wasm_cranelift,
                _ => &mut case.wasm_winch,
            };
            values[1] = 0;
            assert!(!report.passed());
        }
    }

    #[test]
    fn empty_or_unknown_reports_cannot_pass() {
        let mut report = matching_report();
        report.schema = SCHEMA + 1;
        assert!(!report.passed());
        report.schema = SCHEMA;
        let case = &mut report.cases[0];
        case.expected.clear();
        case.interpreter.clear();
        case.none.clear();
        case.speed.clear();
        case.speed_and_size.clear();
        case.rustc.clear();
        case.wasm_cranelift.clear();
        case.wasm_winch.clear();
        assert!(!report.passed());
        report.cases.clear();
        assert!(!report.passed());
    }

    #[test]
    fn output_requires_every_input_and_no_extra_results() {
        assert_eq!(
            parse_output("0\n18446744073709551615\n", 2).unwrap(),
            vec![0, u64::MAX]
        );
        assert!(parse_output("", 2).is_err());
        assert!(parse_output("0\n", 2).is_err());
        assert!(parse_output("0\n1\n2\n", 2).is_err());
    }

    #[test]
    fn output_rejects_invalid_unsigned_decimal_values() {
        for output in [
            "\n",
            "-1\n",
            "+1\n",
            "0x1\n",
            " 1\n",
            "1 \n",
            "18446744073709551616\n",
        ] {
            assert!(parse_output(output, 1).is_err());
        }
    }
}
