//! Concrete Aeneas observations. Agreement does not prove translation correctness.

use super::{Case, Options};
use crate::process::{ProcessOutput, ProcessStatus};
use crate::validation::{Outcome, Session, hash_file, process_passed, tools};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const FUEL: u64 = 65_536;

pub const CHARON_ARGUMENTS: &[&str] = &[
    "--rustc-arg=--crate-type=lib",
    "--preset=eurydice",
    "--ops-to-function-calls",
    "--index-to-function-calls",
    "--hide-marker-traits",
    "--remove-unused-self-clauses",
    "--remove-adt-clauses",
    "--deallocate-all-locals",
    "--no-gen-tuple-structs",
];

pub struct Lane {
    binary: PathBuf,
    identity: Value,
    lean: std::result::Result<Lean, String>,
}

struct Lean {
    binary: PathBuf,
    path: String,
    project: PathBuf,
    identity: Value,
}

#[derive(Debug, Serialize)]
pub struct Stage {
    pub name: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct Observation {
    pub backend: String,
    pub values: Option<Vec<u64>>,
    pub matched: bool,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct CaseReport {
    pub case: u64,
    pub outcome: Outcome,
    pub identity: Value,
    pub sources: Vec<Value>,
    pub stages: Vec<Stage>,
    pub observations: Vec<Observation>,
    pub wrong_result_rejected: bool,
    pub independent_recheck: Value,
    pub declarations: Vec<String>,
    pub fuel: u64,
}

impl Lane {
    pub fn prepare(
        session: &mut Session,
        options: &Options,
    ) -> Option<std::result::Result<Self, String>> {
        let explicit = options.aeneas.as_deref()?;
        Some(
            (|| -> Result<Self> {
                let binary = tools::locate(Some(explicit), "aeneas")?.canonicalize()?;
                let version = tools::version(session, "aeneas", &binary)?;
                let identity =
                    json!({"path": binary, "version": version, "blake3": hash_file(&binary)?});
                let lean = prepare_lean(session, options).map_err(|error| format!("{error:#}"));
                Ok(Self {
                    binary,
                    identity,
                    lean,
                })
            })()
            .map_err(|error| format!("{error:#}")),
        )
    }
}

fn prepare_lean(session: &mut Session, options: &Options) -> Result<Lean> {
    let project = options
        .aeneas_project
        .as_deref()
        .context("Use --aeneas-project with a prepared Aeneas Lean library")?
        .canonicalize()?;
    let lake = tools::locate(options.aeneas_lake.as_deref(), "lake")?.canonicalize()?;
    let mut path_command = Command::new(&lake);
    path_command
        .current_dir(&project)
        .args(["env", "printenv", "LEAN_PATH"]);
    let output = session.run("aeneas-lean-path", &mut path_command)?;
    ensure!(
        process_passed(&output),
        "The Aeneas Lean project is not available"
    );
    let path = output.stdout.trim().to_owned();
    ensure!(!path.is_empty(), "The Aeneas Lean search path is empty");
    let mut prefix_command = Command::new(&lake);
    prefix_command
        .current_dir(&project)
        .args(["env", "lean", "--print-prefix"]);
    let output = session.run("aeneas-lean-prefix", &mut prefix_command)?;
    ensure!(
        process_passed(&output),
        "The Aeneas Lean toolchain is not available"
    );
    let binary = Path::new(output.stdout.trim())
        .join("bin/lean")
        .canonicalize()?;
    let version = tools::version(session, "aeneas-lean", &binary)?;
    let identity = json!({
        "path": binary, "version": version, "blake3": hash_file(&binary)?,
        "lake": lake, "lake_blake3": hash_file(&lake)?, "project": project,
        "lean_toolchain_blake3": hash_file(&project.join("lean-toolchain"))?,
        "lake_manifest_blake3": hash_file(&project.join("lake-manifest.json"))?,
    });
    // Lake can emit relative package paths. Resolve them before the work directory changes.
    let paths = std::env::split_paths(&path)
        .map(|entry| {
            if entry.is_absolute() {
                entry
            } else {
                project.join(entry)
            }
        })
        .collect::<Vec<_>>();
    let path = std::env::join_paths(paths)?.to_string_lossy().into_owned();
    Ok(Lean {
        binary,
        path,
        project,
        identity,
    })
}

pub fn run(
    session: &mut Session,
    lane: &std::result::Result<Lane, String>,
    case: &Case,
    expected: &[u64],
    work: &Path,
) -> CaseReport {
    let mut report = CaseReport {
        case: case.seed,
        outcome: Outcome::Unavailable,
        identity: Value::Null,
        sources: Vec::new(),
        stages: Vec::new(),
        observations: Vec::new(),
        wrong_result_rejected: false,
        independent_recheck: Value::Null,
        declarations: Vec::new(),
        fuel: FUEL,
    };
    let lane = match lane {
        Ok(lane) => lane,
        Err(error) => {
            report.stage("aeneas-extraction", "unavailable", error);
            report.absent_observations("unavailable");
            return report;
        }
    };
    report.identity = json!({"aeneas": lane.identity, "charon_arguments": CHARON_ARGUMENTS});
    if let Err(error) = run_inner(session, lane, case, expected, work, &mut report) {
        report.outcome = Outcome::Unverified;
        report.stage("aeneas-harness", "unverified", &format!("{error:#}"));
        for backend in ["aeneas-lean-eval", "aeneas-lean-kernel"] {
            if !report
                .observations
                .iter()
                .any(|item| item.backend == backend)
            {
                report.observations.push(Observation {
                    backend: backend.to_owned(),
                    values: None,
                    matched: false,
                    status: "unproved".to_owned(),
                });
            }
        }
    }
    report
}

impl CaseReport {
    fn stage(&mut self, name: &str, status: &str, detail: &str) {
        self.stages.push(Stage {
            name: name.to_owned(),
            status: status.to_owned(),
            detail: detail.to_owned(),
        });
    }

    fn absent_observations(&mut self, status: &str) {
        for backend in ["aeneas-lean-eval", "aeneas-lean-kernel"] {
            self.observations.push(Observation {
                backend: backend.to_owned(),
                values: None,
                matched: false,
                status: status.to_owned(),
            });
        }
    }

    fn source(&mut self, path: &Path) -> Result<()> {
        self.sources
            .push(json!({"path": path, "blake3": hash_file(path)?}));
        Ok(())
    }
}

fn run_inner(
    session: &mut Session,
    lane: &Lane,
    case: &Case,
    expected: &[u64],
    work: &Path,
    report: &mut CaseReport,
) -> Result<()> {
    let directory = work.join("aeneas");
    fs::create_dir_all(&directory)?;
    let llbc = work.join("charon/input.llbc");
    report.source(&llbc)?;
    let mut command = Command::new(&lane.binary);
    command
        .args([
            "-backend",
            "lean",
            "-namespace",
            "CompilerLab",
            "-use-fuel",
            "-loops-to-rec",
            "-use-lean-modules",
            "false",
            "-dest",
        ])
        .arg(&directory)
        .arg(&llbc);
    let output = session.run(&format!("pipeline-{:016x}-aeneas", case.seed), &mut command)?;
    if !process_passed(&output) {
        let text = format!("{}\n{}", output.stdout, output.stderr);
        let unsupported = [
            "unsupported",
            "not supported",
            "unknown external",
            "unimplemented",
        ]
        .iter()
        .any(|needle| text.to_lowercase().contains(needle));
        let outcome = match output.status {
            ProcessStatus::Timeout => Outcome::Timeout,
            ProcessStatus::StorageLimit => Outcome::StorageLimit,
            _ if unsupported => Outcome::Unsupported,
            _ => Outcome::Unverified,
        };
        report.outcome = outcome;
        let status = outcome_label(outcome);
        report.stage("aeneas-extraction", status, &text);
        report.absent_observations(status);
        return Ok(());
    }
    let generated = directory.join("Input.lean");
    ensure!(generated.is_file(), "Aeneas did not emit Input.lean");
    report.source(&generated)?;
    report.stage(
        "aeneas-extraction",
        "pass",
        "Aeneas consumed the same LLBC as Eurydice",
    );
    let source = fs::read_to_string(&generated)
        .with_context(|| format!("Read the generated model at {}", generated.display()))?;
    ensure!(
        !source.contains("sorry") && !source.contains("axiom "),
        "The generated model has an unproved declaration"
    );
    let signature = source
        .split("def compiler_lab_probe")
        .skip(1)
        .find(|suffix| suffix.starts_with(char::is_whitespace))
        .context("The generated Lean model has no probe definition")?
        .split(":=")
        .next()
        .unwrap_or_default();
    let fuel = signature.contains(": Nat)");
    let lean = match &lane.lean {
        Ok(lean) => lean,
        Err(error) => {
            report.outcome = Outcome::Unavailable;
            report.stage("aeneas-lean", "unavailable", error);
            report.absent_observations("unavailable");
            return Ok(());
        }
    };
    report.identity["lean"] = lean.identity.clone();
    let mut paths = vec![directory.clone()];
    paths.extend(std::env::split_paths(&lean.path));
    let path = std::env::join_paths(paths)?.to_string_lossy().into_owned();
    let output = execute_lean(
        session, lean, &path, &directory, "model", "Input", true, case.seed,
    )?;
    if !process_passed(&output) {
        report.outcome = process_outcome(&output, Outcome::Unsupported);
        let status = outcome_label(report.outcome);
        report.stage("aeneas-model", status, &diagnostic(&output));
        report.absent_observations(status);
        return Ok(());
    }
    let (eval, kernel, wrong, declarations) = drivers(case, expected, fuel);
    for (name, source) in [("Eval", eval), ("Kernel", kernel), ("Wrong", wrong)] {
        let file = directory.join(format!("{name}.lean"));
        fs::write(&file, source)?;
        report.source(&file)?;
    }
    report.declarations = declarations;
    let eval = execute_lean(
        session, lean, &path, &directory, "eval", "Eval", false, case.seed,
    )?;
    let values = parse_eval(&eval.stdout);
    let matched = process_passed(&eval) && values.as_deref() == Some(expected);
    let eval_outcome = if process_passed(&eval) {
        if matched {
            Outcome::Pass
        } else {
            Outcome::Fail
        }
    } else {
        process_outcome(&eval, Outcome::Unverified)
    };
    report.stage(
        "aeneas-lean-eval",
        outcome_label(eval_outcome),
        &diagnostic(&eval),
    );
    report.observations.push(Observation {
        backend: "aeneas-lean-eval".to_owned(),
        values,
        matched,
        status: outcome_label(eval_outcome).to_owned(),
    });
    let kernel = execute_lean(
        session, lean, &path, &directory, "kernel", "Kernel", true, case.seed,
    )?;
    let kernel_passed = process_passed(&kernel);
    let kernel_outcome = if kernel_passed {
        Outcome::Pass
    } else {
        process_outcome(&kernel, Outcome::Unverified)
    };
    report.stage(
        "aeneas-lean-kernel",
        if kernel_passed {
            "pass"
        } else {
            outcome_label(kernel_outcome)
        },
        &diagnostic(&kernel),
    );
    report.observations.push(Observation {
        backend: "aeneas-lean-kernel".to_owned(),
        values: kernel_passed.then(|| expected.to_vec()),
        matched: kernel_passed,
        status: if kernel_passed { "pass" } else { "unproved" }.to_owned(),
    });
    let wrong = execute_lean(
        session,
        lean,
        &path,
        &directory,
        "wrong-result",
        "Wrong",
        false,
        case.seed,
    )?;
    let wrong_text = diagnostic(&wrong);
    report.wrong_result_rejected = kernel_passed
        && matched
        && wrong.status == ProcessStatus::Failure
        && wrong_text.contains("unsolved goals");
    let control_outcome = if report.wrong_result_rejected {
        Outcome::Pass
    } else {
        process_outcome(&wrong, Outcome::Unverified)
    };
    report.stage(
        "aeneas-wrong-result-control",
        outcome_label(control_outcome),
        &wrong_text,
    );
    report.outcome = [eval_outcome, kernel_outcome, control_outcome]
        .into_iter()
        .find(|outcome| *outcome != Outcome::Pass)
        .unwrap_or(Outcome::Pass);
    if kernel_passed {
        report.independent_recheck = crate::validation::lean_recheck::check(
            session,
            &lean.project,
            &path,
            "Kernel",
            &report.declarations,
            &format!("aeneas-recheck/{:016x}", case.seed),
        )?;
        let accepted = report.independent_recheck["accepted"] == true;
        let detail = report.independent_recheck["outcome"]
            .as_str()
            .unwrap_or("unavailable")
            .to_owned();
        report.stage(
            "aeneas-independent-kernel",
            if accepted { "pass" } else { "unproved" },
            &detail,
        );
        if !accepted && report.outcome == Outcome::Pass {
            report.outcome = Outcome::Unverified;
        }
    }
    let manifest = json!({
        "schema": 1, "module": "Kernel", "project": directory, "lean_path": path,
        "declarations": report.declarations, "identity": report.identity, "sources": report.sources,
        "ordinary_kernel": true, "wrong_result_rejected": report.wrong_result_rejected,
        "claim": "Agreement on concrete inputs is not a proof that the translation is correct",
    });
    fs::write(
        directory.join("kernel-manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn execute_lean(
    session: &mut Session,
    lean: &Lean,
    path: &str,
    directory: &Path,
    label: &str,
    module: &str,
    object: bool,
    seed: u64,
) -> Result<ProcessOutput> {
    let mut command = Command::new(&lean.binary);
    command.current_dir(directory).env("LEAN_PATH", path);
    if object {
        command.arg("-o").arg(format!("{module}.olean"));
    }
    command.arg(format!("{module}.lean"));
    session.run(
        &format!("pipeline-{seed:016x}-aeneas-{label}"),
        &mut command,
    )
}

fn drivers(case: &Case, expected: &[u64], fuel: bool) -> (String, String, String, Vec<String>) {
    let header = "import Input\nopen Aeneas Aeneas.Std\nset_option maxHeartbeats 0\nset_option maxRecDepth 100000\nattribute [local cbv_eval] bind_ok\n\n";
    let mut eval = header.to_owned();
    let mut kernel = header.to_owned();
    let mut wrong = header.to_owned();
    let mut declarations = Vec::new();
    for (index, ([a, b], value)) in case.inputs.iter().zip(expected).enumerate() {
        let fuel = if fuel {
            format!("{FUEL} ")
        } else {
            String::new()
        };
        let call = format!("CompilerLab.compiler_lab_probe {fuel}{a}#u64 {b}#u64");
        eval.push_str(&format!("#eval match ({call}).match with\n  | .ok value => IO.println s!\"compiler-lab-value:{{value.val}}\"\n  | _ => IO.println \"compiler-lab-error\"\n"));
        let name = format!("compiler_lab_input_{index}");
        kernel.push_str(&format!(
            "theorem {name} : {call} = .ok {value}#u64 := by cbv\n"
        ));
        declarations.push(name);
        if index == 0 {
            wrong.push_str(&format!(
                "theorem compiler_lab_wrong_result : {call} = .ok {}#u64 := by cbv\n",
                value.wrapping_add(1)
            ));
        }
    }
    (eval, kernel, wrong, declarations)
}

fn parse_eval(stdout: &str) -> Option<Vec<u64>> {
    if stdout
        .lines()
        .any(|line| line.trim() == "compiler-lab-error")
    {
        return None;
    }
    stdout
        .lines()
        .filter_map(|line| line.trim().strip_prefix("compiler-lab-value:"))
        .map(str::parse)
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()
}

fn diagnostic(output: &ProcessOutput) -> String {
    format!("{}\n{}", output.stdout, output.stderr)
        .trim()
        .to_owned()
}

fn process_outcome(output: &ProcessOutput, failure: Outcome) -> Outcome {
    match output.status {
        ProcessStatus::Timeout => Outcome::Timeout,
        ProcessStatus::StorageLimit => Outcome::StorageLimit,
        _ => failure,
    }
}

fn outcome_label(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Pass => "pass",
        Outcome::Fail => "mismatch",
        Outcome::Unavailable => "unavailable",
        Outcome::Unsupported => "unsupported",
        Outcome::Timeout => "timeout",
        Outcome::StorageLimit => "storage_limit",
        _ => "unproved",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_input_has_two_observations_and_a_named_kernel_declaration() {
        let case = crate::case::generate(1, 3);
        let expected = case.expected();
        let (eval, kernel, wrong, names) = drivers(&case, &expected, true);
        assert_eq!(eval.matches("#eval match").count(), case.inputs.len());
        assert_eq!(kernel.matches("by cbv").count(), case.inputs.len());
        assert_eq!(names.len(), case.inputs.len());
        assert!(wrong.contains("compiler_lab_wrong_result"));
        assert!(eval.contains(").match with"));
        assert!(kernel.contains("attribute [local cbv_eval] bind_ok"));
        assert!(!kernel.contains("native_decide"));
        assert!(kernel.contains("compiler_lab_probe 65536"));
    }

    #[test]
    fn interpreter_output_preserves_errors_and_unsigned_limits() {
        assert_eq!(
            parse_eval("compiler-lab-value:0\ncompiler-lab-value:18446744073709551615\n"),
            Some(vec![0, u64::MAX])
        );
        assert_eq!(parse_eval("compiler-lab-error\n"), None);
        assert_eq!(parse_eval("compiler-lab-value:false\n"), None);
    }
}
