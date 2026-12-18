//! Build the same C cases with a host clang and a pinned LLVM toolchain.
//!
//! The lane compares normalized LLVM IR and run output.
//! It records tool identities and both artifacts.
//! This checks build reproducibility, not compiler correctness.

use super::{CommonOptions, Outcome, Session, find_tool, hash_file, process_passed};
use crate::process::ProcessOutput;
use crate::rust_backend::UnavailableTool;
use anyhow::{Result, ensure};
use clap::Args;
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const SCHEMA: u32 = 1;
const PROFILE: &str = "hermetic-llvm-v1";
const LLVM_ROOT_ENV: &str = "COMPILER_LAB_LLVM_ROOT";
const CFLAGS: [&str; 15] = [
    "-O2",
    "-std=c11",
    "-ffp-contract=off",
    "-fno-fast-math",
    "-fstack-protector-strong",
    "-Xclang",
    "-stack-protector-buffer-size",
    "-Xclang",
    "4",
    "-fno-omit-frame-pointer",
    "-Xclang",
    "-mframe-pointer=all",
    "-fzero-call-used-regs=used-gpr",
    "-Wall",
    "-Werror",
];
const TRUST: &str = concat!(
    "The lab built the same C cases with two clang drivers. ",
    "The drivers, LLVM tools, and native environment stay trusted. ",
    "Identical IR and output are reproducibility evidence, not compiler correctness."
);
const SOURCES: [(&str, &str); 3] = [
    (
        "arith",
        r#"#include <stdio.h>
int main(void) {
    long sum = 0;
    for (int i = 0; i < 10; i++) {
        sum += (long)i * 3;
    }
    printf("%ld\n", sum);
    return 0;
}
"#,
    ),
    (
        "structs",
        r#"#include <stdio.h>
struct Pair {
    int first;
    int second;
};
static struct Pair make_pair(int base) {
    struct Pair pair = {.first = base, .second = base * 2};
    return pair;
}
int main(void) {
    struct Pair pair = make_pair(7);
    printf("%d:%d\n", pair.first, pair.second);
    return 0;
}
"#,
    ),
    (
        "scalars",
        r#"#include <stdio.h>
int main(void) {
    double value = 1.5;
    for (int i = 0; i < 4; i++) {
        value = value * 2.0 + 0.25;
    }
    printf("%.2f\n", value);
    return 0;
}
"#,
    ),
];

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Root of the pinned LLVM installation with bin/opt and bin/llc.
    #[arg(long)]
    pub hermetic_root: Option<PathBuf>,
    /// Use this clang driver for the hermetic comparison.
    #[arg(long)]
    pub hermetic_clang: Option<PathBuf>,
    /// Use this clang driver for the host comparison.
    #[arg(long, default_value = "clang")]
    pub host_clang: PathBuf,
}

#[derive(Debug, Serialize)]
struct ToolIdentity {
    role: &'static str,
    path: PathBuf,
    blake3: String,
    version: String,
}

#[derive(Debug, Serialize)]
struct Artifact {
    path: PathBuf,
    blake3: String,
    bytes: u64,
}

#[derive(Debug, Serialize)]
struct CaseReport {
    name: &'static str,
    source: &'static str,
    source_blake3: String,
    host_compile: ProcessOutput,
    hermetic_compile: ProcessOutput,
    host_ir_blake3: Option<String>,
    hermetic_ir_blake3: Option<String>,
    ir_equal: bool,
    host_object: Option<Artifact>,
    hermetic_object: Option<Artifact>,
    object_equal: bool,
    host_linked: Option<Artifact>,
    hermetic_linked: Option<Artifact>,
    linked_equal: bool,
    host_artifact: Option<Artifact>,
    hermetic_artifact: Option<Artifact>,
    host_execution: Option<ProcessOutput>,
    hermetic_execution: Option<ProcessOutput>,
    output_equal: bool,
    outcome: Outcome,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    trust: &'static str,
    hermetic_root: PathBuf,
    host_clang: PathBuf,
    tools: Vec<ToolIdentity>,
    cases: Vec<CaseReport>,
    outcome: Outcome,
    detail: Option<String>,
    passed: bool,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let report = match execute(&mut session, &options) {
        Ok(report) => report,
        Err(error) => Report {
            schema: SCHEMA,
            profile: PROFILE,
            trust: TRUST,
            hermetic_root: options
                .hermetic_root
                .clone()
                .unwrap_or_else(|| PathBuf::from("unresolved")),
            host_clang: options.host_clang.clone(),
            tools: Vec::new(),
            cases: Vec::new(),
            outcome: Outcome::from_error(&error),
            detail: Some(super::sentence(format!(
                "The hermetic LLVM check failed: {error:#}"
            ))),
            passed: false,
        },
    };
    session.finish(&report, report.passed)
}

fn execute(session: &mut Session, options: &Options) -> Result<Report> {
    let root = options
        .hermetic_root
        .clone()
        .or_else(|| std::env::var_os(LLVM_ROOT_ENV).map(PathBuf::from));
    let Some(root) = root else {
        return Err(UnavailableTool {
            tool: "hermetic LLVM".to_owned(),
            detail: format!(
                "Set --hermetic-root or {LLVM_ROOT_ENV} to a pinned LLVM installation."
            ),
        }
        .into());
    };
    let hermetic_clang = match &options.hermetic_clang {
        Some(path) => find_tool(&path.to_string_lossy())?,
        None => root_tool(&root, "clang")?,
    };
    let opt = root_tool(&root, "opt")?;
    let llc = root_tool(&root, "llc")?;
    let host_clang = find_tool(&options.host_clang.to_string_lossy())?;
    let mut tools = vec![
        tool_identity(session, "host-clang", &host_clang)?,
        tool_identity(session, "hermetic-clang", &hermetic_clang)?,
        tool_identity(session, "hermetic-opt", &opt)?,
        tool_identity(session, "hermetic-llc", &llc)?,
    ];
    if let Ok(link) = root_tool(&root, "llvm-link") {
        tools.push(tool_identity(session, "hermetic-llvm-link", &link)?);
    }
    let sources = session.root.join("sources");
    fs::create_dir_all(&sources)?;
    let mut cases = Vec::new();
    for (index, (name, source)) in SOURCES.iter().enumerate() {
        let source_path = sources.join(format!("{name}.c"));
        fs::write(&source_path, source)?;
        let directory = session.root.join(format!("case-{index:02}"));
        fs::create_dir_all(&directory)?;
        let host_ir_path = directory.join("host.ll");
        let hermetic_ir_path = directory.join("hermetic.ll");
        let host_binary = directory.join("host");
        let hermetic_binary = directory.join("hermetic");
        let host_compile = compile(
            session,
            &format!("hermetic-llvm-{name}-host-ir"),
            &host_clang,
            &source_path,
            &host_ir_path,
            true,
        )?;
        let hermetic_compile = compile(
            session,
            &format!("hermetic-llvm-{name}-hermetic-ir"),
            &hermetic_clang,
            &source_path,
            &hermetic_ir_path,
            true,
        )?;
        let host_build = compile(
            session,
            &format!("hermetic-llvm-{name}-host-build"),
            &host_clang,
            &source_path,
            &host_binary,
            false,
        )?;
        let hermetic_build = compile(
            session,
            &format!("hermetic-llvm-{name}-hermetic-build"),
            &hermetic_clang,
            &source_path,
            &hermetic_binary,
            false,
        )?;
        let host_ir = read_ir(&host_ir_path, &session.root);
        let hermetic_ir = read_ir(&hermetic_ir_path, &session.root);
        let ir_equal = host_ir.is_some() && host_ir == hermetic_ir;
        let host_object = if ir_equal {
            optimize_and_assemble(session, name, "host", &opt, &llc, &host_ir_path, &directory)?
        } else {
            None
        };
        let hermetic_object = if ir_equal {
            optimize_and_assemble(
                session,
                name,
                "hermetic",
                &opt,
                &llc,
                &hermetic_ir_path,
                &directory,
            )?
        } else {
            None
        };
        let object_equal = match (&host_object, &hermetic_object) {
            (Some(host), Some(hermetic)) => host.blake3 == hermetic.blake3,
            _ => false,
        };
        let host_linked = match &host_object {
            Some(object) => link(
                session,
                name,
                "host",
                &hermetic_clang,
                &object.path,
                &directory.join("host-link").join("linked"),
            )?,
            None => None,
        };
        let hermetic_linked = match &hermetic_object {
            Some(object) => link(
                session,
                name,
                "hermetic",
                &hermetic_clang,
                &object.path,
                &directory.join("hermetic-link").join("linked"),
            )?,
            None => None,
        };
        let linked_equal = match (&host_linked, &hermetic_linked) {
            (Some(host), Some(hermetic)) => host.blake3 == hermetic.blake3,
            _ => false,
        };
        let host_artifact = record_artifact(&host_binary).ok();
        let hermetic_artifact = record_artifact(&hermetic_binary).ok();
        let host_execution = host_linked
            .as_ref()
            .map(|artifact| {
                let mut command = Command::new(&artifact.path);
                session.run(&format!("hermetic-llvm-{name}-host-run"), &mut command)
            })
            .transpose()?;
        let hermetic_execution = hermetic_linked
            .as_ref()
            .map(|artifact| {
                let mut command = Command::new(&artifact.path);
                session.run(&format!("hermetic-llvm-{name}-hermetic-run"), &mut command)
            })
            .transpose()?;
        let output_equal = match (&host_execution, &hermetic_execution) {
            (Some(host), Some(hermetic)) => same_output(host, hermetic),
            _ => false,
        };
        let compiled = process_passed(&host_compile)
            && process_passed(&hermetic_compile)
            && process_passed(&host_build)
            && process_passed(&hermetic_build);
        let outcome = if compiled && ir_equal && object_equal && linked_equal && output_equal {
            Outcome::Pass
        } else if !process_passed(&host_compile) {
            Outcome::from_process(&host_compile)
        } else if !process_passed(&hermetic_compile) {
            Outcome::from_process(&hermetic_compile)
        } else if !process_passed(&host_build) {
            Outcome::from_process(&host_build)
        } else if !process_passed(&hermetic_build) {
            Outcome::from_process(&hermetic_build)
        } else {
            Outcome::Unverified
        };
        cases.push(CaseReport {
            name,
            source,
            source_blake3: blake3::hash(source.as_bytes()).to_hex().to_string(),
            host_compile,
            hermetic_compile,
            host_ir_blake3: host_ir
                .as_ref()
                .map(|ir| blake3::hash(ir.as_bytes()).to_hex().to_string()),
            hermetic_ir_blake3: hermetic_ir
                .as_ref()
                .map(|ir| blake3::hash(ir.as_bytes()).to_hex().to_string()),
            ir_equal,
            host_object,
            hermetic_object,
            object_equal,
            host_linked,
            hermetic_linked,
            linked_equal,
            host_artifact,
            hermetic_artifact,
            host_execution,
            hermetic_execution,
            output_equal,
            outcome,
        });
    }
    let passed = cases.iter().all(|case| case.outcome == Outcome::Pass);
    let outcome = if passed {
        Outcome::Pass
    } else {
        cases
            .iter()
            .find(|case| case.outcome != Outcome::Pass)
            .map_or(Outcome::Unverified, |case| case.outcome)
    };
    let detail = if passed {
        Some(
            "Both clang drivers produced identical normalized IR, object bytes, linked bytes, and run output for three C cases. This checks build reproducibility, not compiler correctness."
                .to_owned(),
        )
    } else {
        cases
            .iter()
            .find(|case| case.outcome != Outcome::Pass)
            .map(|case| {
                format!(
                    "The clang drivers differed for {}. The report keeps both artifacts.",
                    case.name
                )
            })
    };
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        trust: TRUST,
        hermetic_root: root,
        host_clang,
        tools,
        cases,
        outcome,
        detail,
        passed,
    })
}

fn root_tool(root: &Path, name: &str) -> Result<PathBuf> {
    let path = root.join("bin").join(name);
    ensure!(
        path.is_file(),
        "The hermetic LLVM root has no bin/{name} at {}",
        path.display()
    );
    Ok(path)
}

fn tool_identity(session: &mut Session, role: &'static str, path: &Path) -> Result<ToolIdentity> {
    let mut command = Command::new(path);
    command.arg("--version");
    let output = session.run(&format!("hermetic-llvm-{role}-version"), &mut command)?;
    let version = output
        .stdout
        .lines()
        .find(|line| line.contains("version"))
        .unwrap_or_default()
        .trim()
        .to_owned();
    Ok(ToolIdentity {
        role,
        path: path.to_path_buf(),
        blake3: hash_file(path)?,
        version,
    })
}

fn compile(
    session: &mut Session,
    label: &str,
    clang: &Path,
    source: &Path,
    output: &Path,
    emit_ir: bool,
) -> Result<ProcessOutput> {
    let mut command = Command::new(clang);
    command.args(CFLAGS);
    if emit_ir {
        command.args(["-S", "-emit-llvm"]);
    }
    command.arg("-o").arg(output).arg(source);
    session.run(label, &mut command)
}

fn optimize_and_assemble(
    session: &mut Session,
    case: &str,
    label: &str,
    opt: &Path,
    llc: &Path,
    input: &Path,
    directory: &Path,
) -> Result<Option<Artifact>> {
    let optimized = directory.join(format!("{label}.opt.ll"));
    let object = directory.join(format!("{label}.o"));
    let mut command = Command::new(opt);
    command
        .args(["-O2", "-S"])
        .arg(input)
        .arg("-o")
        .arg(&optimized);
    let output = session.run(&format!("hermetic-llvm-{case}-{label}-opt"), &mut command)?;
    if !process_passed(&output) {
        return Ok(None);
    }
    let mut command = Command::new(llc);
    command
        .args(["-filetype=obj"])
        .arg(&optimized)
        .arg("-o")
        .arg(&object);
    let output = session.run(&format!("hermetic-llvm-{case}-{label}-llc"), &mut command)?;
    if !process_passed(&output) {
        return Ok(None);
    }
    record_artifact(&object).map(Some)
}

fn link(
    session: &mut Session,
    case: &str,
    label: &str,
    clang: &Path,
    object: &Path,
    destination: &Path,
) -> Result<Option<Artifact>> {
    let mut command = Command::new(clang);
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    command
        .arg("-Wl,-no_uuid")
        .arg(object)
        .arg("-o")
        .arg(destination);
    let output = session.run(&format!("hermetic-llvm-{case}-{label}-link"), &mut command)?;
    if !process_passed(&output) {
        return Ok(None);
    }
    record_artifact(destination).map(Some)
}

fn read_ir(path: &Path, root: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|contents| normalize_ir(&contents, root))
}

fn normalize_ir(ir: &str, root: &Path) -> String {
    ir.replace(&root.to_string_lossy().to_string(), "$RUN")
}

fn record_artifact(path: &Path) -> Result<Artifact> {
    let metadata = fs::metadata(path)?;
    Ok(Artifact {
        path: path.to_path_buf(),
        blake3: hash_file(path)?,
        bytes: metadata.len(),
    })
}

fn same_output(host: &ProcessOutput, hermetic: &ProcessOutput) -> bool {
    process_passed(host)
        && process_passed(hermetic)
        && host.stdout == hermetic.stdout
        && host.stderr == hermetic.stderr
        && host.exit_code == hermetic.exit_code
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::{ProcessStatus, ProcessTermination, UnknownTermination};

    fn output(stdout: &str, stderr: &str) -> ProcessOutput {
        ProcessOutput {
            termination: ProcessTermination::unknown(UnknownTermination::Unavailable),
            status: ProcessStatus::Success,
            exit_code: Some(0),
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            peak_group_rss_bytes: None,
            elapsed_ms: 1,
        }
    }

    #[test]
    fn normalized_ir_replaces_the_run_root() {
        let root = Path::new("/tmp/run");
        assert_eq!(
            normalize_ir("source_filename = \"/tmp/run/case.c\"\n", root),
            "source_filename = \"$RUN/case.c\"\n"
        );
    }

    #[test]
    fn different_outputs_do_not_match() {
        assert!(same_output(&output("1\n", ""), &output("1\n", "")));
        assert!(!same_output(&output("1\n", ""), &output("2\n", "")));
        let mut failure = output("1\n", "");
        failure.status = ProcessStatus::Failure;
        assert!(!same_output(&output("1\n", ""), &failure));
    }
}
