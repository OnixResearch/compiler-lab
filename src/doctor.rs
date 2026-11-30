//! Passive discovery and opt-in fixture checks. These checks do not qualify a lane.

use crate::lab::Lane;
use anyhow::{Context, Result};
use clap::{Args, ValueEnum};
use compiler_lab::{
    process::{ProcessOutput, ProcessStatus, run_command_with_capture_budget},
    rust_backend::UnavailableTool,
    source_backend::{CCompiler, executable_artifact, parse_values},
    validation::find_tool,
};
use serde::Serialize;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const SCHEMA: u32 = 1;
const DEADLINE: Duration = Duration::from_secs(10);
const CAPTURE_LIMIT: usize = 64 * 1024;
const EXPECTED: u64 = 42;
const SETUP: &str = "See docs/getting-started.md#build-with-nix. Run `nix develop` manually, or put the required tools on PATH.";
const NATIVE_FIXTURE: &str = "#include <stdio.h>\nint main(void) { return printf(\"%u\\n\", 6u * 7u) < 0; }\n";

struct Probe {
    lane: Lane,
    tool: fn(&Options) -> &str,
    fixture: &'static str,
    source: &'static str,
    native: bool,
}

const PROBES: &[Probe] = &[
    Probe {
        lane: Lane::C,
        tool: |options| &options.c_compiler,
        fixture: "fixture.c",
        source: NATIVE_FIXTURE,
        native: true,
    },
    Probe {
        lane: Lane::Cpp,
        tool: |options| &options.cpp_compiler,
        fixture: "fixture.cpp",
        source: NATIVE_FIXTURE,
        native: true,
    },
    Probe {
        lane: Lane::Javascript,
        tool: |options| &options.node,
        fixture: "fixture.js",
        source: "console.log(6 * 7);\n",
        native: false,
    },
];

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Args)]
pub struct Options {
    /// Run one fixed fixture. Active probes: c, cpp, javascript.
    #[arg(long, value_enum)]
    probe: Option<Lane>,
    /// Select the report format.
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
    /// Use this C compiler name or path instead of cc.
    #[arg(long, default_value = "cc")]
    c_compiler: String,
    /// Use this C++ compiler name or path instead of c++.
    #[arg(long, default_value = "c++")]
    cpp_compiler: String,
    /// Use this JavaScript runtime name or path instead of node.
    #[arg(long, default_value = "node")]
    node: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Unprobed,
    Missing,
    Disabled,
    Error,
    Timeout,
    Pass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Discovery,
    Prepare,
    Version,
    Compile,
    Artifact,
    Execute,
    Verify,
    Cleanup,
}

#[derive(Serialize)]
struct Report<'a> {
    schema: u32,
    lab_version: &'static str,
    mode: &'static str,
    lanes: Vec<LaneReport<'a>>,
}

#[derive(Serialize)]
struct LaneReport<'a> {
    lane: Lane,
    fixture: Option<&'static str>,
    stage: Stage,
    outcome: Outcome,
    tool: Option<&'a str>,
    path: Option<String>,
    version: Option<String>,
    expected: Option<u64>,
    actual: Option<u64>,
    detail: String,
    remediation: Option<&'static str>,
    process: Option<Diagnostic>,
}

#[derive(Serialize)]
struct Diagnostic {
    status: ProcessStatus,
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
    truncated: bool,
}

impl<'a> LaneReport<'a> {
    fn new(lane: Lane) -> Self {
        Self {
            lane,
            fixture: None,
            stage: Stage::Discovery,
            outcome: Outcome::Unprobed,
            tool: None,
            path: None,
            version: None,
            expected: None,
            actual: None,
            detail: String::new(),
            remediation: None,
            process: None,
        }
    }

    fn fail(&mut self, stage: Stage, outcome: Outcome, detail: impl Into<String>) {
        self.stage = stage;
        self.outcome = outcome;
        self.detail = detail.into();
        self.remediation = Some(match stage {
            Stage::Discovery => SETUP,
            Stage::Prepare | Stage::Cleanup => "Check TMPDIR permissions and available disk space.",
            Stage::Version => "Check that the selected tool can run `--version` without setup.",
            Stage::Compile | Stage::Artifact => "Check the compiler, native linker, and system headers. Run `nix develop` manually if needed.",
            Stage::Execute | Stage::Verify => "Check that the selected tool and host can execute the fixed fixture.",
        });
    }

    fn record(&mut self, output: ProcessOutput, truncated: bool) {
        self.process = Some(Diagnostic {
            status: output.status,
            exit_code: output.exit_code,
            stdout: output.stdout,
            stderr: output.stderr,
            truncated,
        });
    }
}

struct Limits {
    deadline: Instant,
    remaining: usize,
}

impl Limits {
    fn run(
        &mut self,
        command: &mut Command,
        work: &Path,
        stage: Stage,
        report: &mut LaneReport<'_>,
    ) -> Option<ProcessOutput> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            report.fail(stage, Outcome::Timeout, "The lane deadline expired.");
            return None;
        }
        command.current_dir(work).env("TMPDIR", work);
        match run_command_with_capture_budget(command, remaining, &mut self.remaining) {
            Ok((output, truncated)) => {
                if output.status == ProcessStatus::Timeout || Instant::now() >= self.deadline {
                    report.fail(stage, Outcome::Timeout, "The lane deadline expired.");
                } else if output.status != ProcessStatus::Success {
                    report.fail(stage, Outcome::Error, "The command did not exit successfully.");
                } else if truncated {
                    report.fail(stage, Outcome::Error, "The lane exceeded its 64 KiB capture budget.");
                } else {
                    return Some(output);
                }
                report.record(output, truncated);
            }
            Err(error) => report.fail(stage, Outcome::Error, format!("{error:#}")),
        }
        None
    }
}

struct WorkDir(PathBuf);

impl WorkDir {
    #[cfg(unix)]
    fn new() -> Result<Self> {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let path = std::path::absolute(std::env::temp_dir())?.join("compiler-lab-doctor.XXXXXX");
        let mut template = std::ffi::CString::new(path.as_os_str().as_bytes())?.into_bytes_with_nul();
        // mkdtemp changes the template in place and atomically creates a mode-0700 directory.
        if unsafe { libc::mkdtemp(template.as_mut_ptr().cast()) }.is_null() {
            return Err(io::Error::last_os_error()).context("Cannot create the private fixture directory");
        }
        template.pop();
        Ok(Self(std::ffi::OsString::from_vec(template).into()))
    }

    #[cfg(not(unix))]
    fn new() -> Result<Self> {
        anyhow::bail!("Active probes require Unix process groups")
    }

    fn close(mut self) -> io::Result<()> {
        match fs::remove_dir_all(&self.0) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        self.0.clear();
        Ok(())
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn check(probe: &Probe, tool: &Path, work: &Path, limits: &mut Limits, report: &mut LaneReport<'_>) {
    let source = work.join(probe.fixture);
    if let Err(error) = fs::write(&source, probe.source) {
        report.fail(Stage::Prepare, Outcome::Error, format!("Cannot write the fixed fixture: {error}"));
        return;
    }

    let mut version = Command::new(tool);
    version.arg("--version");
    let Some(mut output) = limits.run(&mut version, work, Stage::Version, report) else { return };
    for (text, valid) in [(&mut output.stdout, output.stdout_utf8), (&mut output.stderr, output.stderr_utf8)] {
        if !text.trim().is_empty() {
            if valid == Some(true) {
                report.version = Some(std::mem::take(text));
            }
            break;
        }
    }
    if report.version.is_none() {
        report.fail(Stage::Version, Outcome::Error, "The tool did not return a usable UTF-8 version.");
        report.record(output, false);
        return;
    }

    let mut execute = if probe.native {
        let binary = work.join("fixture");
        let Some(program) = tool.to_str() else {
            report.fail(Stage::Compile, Outcome::Error, "The compiler path is not valid UTF-8.");
            return;
        };
        let compiler = CCompiler::selected(program);
        let mut compile = compiler.compile_command(probe.lane == Lane::Cpp, 0, &source, &binary);
        let Some(output) = limits.run(&mut compile, work, Stage::Compile, report) else { return };
        if !executable_artifact(&binary) {
            report.fail(Stage::Artifact, Outcome::Error, "The compiler did not produce a native executable.");
            report.record(output, false);
            return;
        }
        Command::new(binary)
    } else {
        let mut command = Command::new(tool);
        command.arg(source);
        command
    };
    let Some(output) = limits.run(&mut execute, work, Stage::Execute, report) else { return };
    if output.stdout_utf8 == Some(true)
        && let Ok(values) = parse_values(&output.stdout, 1)
    {
        report.actual = Some(values[0]);
    }
    if report.actual == Some(EXPECTED) {
        report.stage = Stage::Verify;
        report.outcome = Outcome::Pass;
        report.detail = "The fixture returned the expected integer.".to_owned();
    } else {
        report.fail(Stage::Verify, Outcome::Error, "The fixture did not return the expected integer.");
        report.record(output, false);
    }
}

fn inspect<'a>(probe: &Probe, tool: &'a str, active: bool, timeout: Duration) -> LaneReport<'a> {
    let mut report = LaneReport::new(probe.lane);
    report.fixture = Some(probe.fixture);
    report.tool = Some(tool);
    let mut limits = Limits { deadline: Instant::now() + timeout, remaining: CAPTURE_LIMIT };
    let path = match find_tool(tool).and_then(|path| Ok(std::path::absolute(path)?)) {
        Ok(path) => path,
        Err(error) => {
            let outcome = if error.is::<UnavailableTool>() { Outcome::Missing } else { Outcome::Error };
            report.fail(Stage::Discovery, outcome, format!("{error:#}"));
            return report;
        }
    };
    report.path = Some(path.display().to_string());
    if !active {
        report.detail = "The tool exists. Doctor did not execute it.".to_owned();
        return report;
    }
    report.expected = Some(EXPECTED);
    if !cfg!(unix) {
        report.fail(Stage::Discovery, Outcome::Disabled, "Active probes require Unix process groups.");
        report.remediation = Some("Use a supported Linux or macOS host.");
        return report;
    }
    let work = match WorkDir::new() {
        Ok(work) => work,
        Err(error) => {
            report.fail(Stage::Prepare, Outcome::Error, format!("{error:#}"));
            return report;
        }
    };
    check(probe, &path, &work.0, &mut limits, &mut report);
    if let Err(error) = work.close() {
        if report.outcome == Outcome::Pass {
            report.fail(Stage::Cleanup, Outcome::Error, format!("Cannot remove the fixture directory: {error}"));
        } else {
            use std::fmt::Write as _;
            let _ = write!(report.detail, " Cannot remove the fixture directory: {error}.");
        }
    }
    report
}

fn report(options: &Options) -> Report<'_> {
    let lanes = if let Some(lane) = options.probe {
        let selected = PROBES.iter().find(|probe| probe.lane == lane);
        vec![match selected {
            Some(probe) => inspect(probe, (probe.tool)(options), true, DEADLINE),
            None => {
                let mut report = LaneReport::new(lane);
                report.fail(Stage::Discovery, Outcome::Disabled, "Doctor has no fixed probe for this lane.");
                report.remediation = Some("Select c, cpp, or javascript. Use `compiler-lab capabilities` for the full inventory.");
                report
            }
        }]
    } else {
        PROBES
            .iter()
            .map(|probe| inspect(probe, (probe.tool)(options), false, DEADLINE))
            .collect()
    };
    Report {
        schema: SCHEMA,
        lab_version: env!("CARGO_PKG_VERSION"),
        mode: if options.probe.is_some() { "probe" } else { "discovery" },
        lanes,
    }
}

fn label(value: &impl ValueEnum) -> clap::builder::PossibleValue {
    value.to_possible_value().expect("visible report value")
}

fn field(out: &mut impl Write, name: &str, value: &impl Serialize) -> Result<()> {
    write!(out, "  {name}: ")?;
    serde_json::to_writer(&mut *out, value)?;
    writeln!(out)?;
    Ok(())
}

fn render(report: &Report<'_>, format: Format, mut out: impl Write) -> Result<()> {
    match format {
        Format::Json => {
            serde_json::to_writer_pretty(&mut out, report)?;
            writeln!(out)?;
        }
        Format::Text => {
            writeln!(out, "Doctor schema {} | compiler-lab {} | {}", report.schema, report.lab_version, report.mode)?;
            for lane in &report.lanes {
                writeln!(
                    out,
                    "{}: {} ({})",
                    label(&lane.lane).get_name(),
                    label(&lane.outcome).get_name(),
                    label(&lane.stage).get_name(),
                )?;
                field(&mut out, "fixture", &lane.fixture)?;
                field(&mut out, "tool", &lane.tool)?;
                field(&mut out, "path", &lane.path)?;
                field(&mut out, "version", &lane.version)?;
                field(&mut out, "expected", &lane.expected)?;
                field(&mut out, "actual", &lane.actual)?;
                field(&mut out, "detail", &lane.detail)?;
                field(&mut out, "remediation", &lane.remediation)?;
                field(&mut out, "process", &lane.process)?;
            }
        }
    }
    out.flush()?;
    Ok(())
}

pub fn run(options: Options) -> Result<bool> {
    let report = report(&options);
    render(&report, options.format, io::BufWriter::new(io::stdout().lock()))?;
    Ok(options.probe.is_none() || report.lanes.iter().all(|lane| lane.outcome == Outcome::Pass))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(directory: &Path, body: &str) -> String {
        let path = directory.join("tool");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path.into_os_string().into_string().unwrap()
    }

    fn options(tool: String, probe: Option<Lane>) -> Options {
        Options {
            probe,
            format: Format::Json,
            c_compiler: tool.clone(),
            cpp_compiler: tool.clone(),
            node: tool,
        }
    }

    #[test]
    fn discovery_never_starts_a_present_tool() {
        let directory = tempfile::tempdir().unwrap();
        let sentinel = directory.path().join("ran");
        let tool = script(directory.path(), &format!(": > '{}'", sentinel.display()));
        let options = options(tool, None);
        let report = report(&options);
        assert_eq!(report.mode, "discovery");
        assert_eq!(report.lanes.len(), PROBES.len());
        for lane in report.lanes {
            assert_eq!((lane.stage, lane.outcome), (Stage::Discovery, Outcome::Unprobed));
            assert!(lane.path.is_some());
            assert!(lane.version.is_none());
        }
        assert!(!sentinel.exists());
    }

    #[test]
    fn missing_and_disabled_do_not_claim_execution() {
        let directory = tempfile::tempdir().unwrap();
        let tool = directory.path().join("missing").display().to_string();
        for (lane, expected) in [(Lane::C, Outcome::Missing), (Lane::Rust, Outcome::Disabled)] {
            let options = options(tool.clone(), Some(lane));
            let lane = &report(&options).lanes[0];
            assert_eq!((lane.stage, lane.outcome), (Stage::Discovery, expected));
            assert!(lane.version.is_none());
            assert!(lane.path.is_none());
            assert!(lane.remediation.is_some());
        }
    }

    #[test]
    fn reports_version_and_linker_errors_at_distinct_stages() {
        let directory = tempfile::tempdir().unwrap();
        let c = PROBES.iter().find(|probe| probe.lane == Lane::C).unwrap();
        let tool = script(directory.path(), "echo version-refused >&2; exit 4");
        let failed = inspect(c, &tool, true, DEADLINE);
        assert_eq!((failed.stage, failed.outcome), (Stage::Version, Outcome::Error));
        assert!(failed.version.is_none());
        assert_eq!(failed.process.unwrap().exit_code, Some(4));

        let tool = script(directory.path(), "if [ \"$1\" = --version ]; then echo 'cc control 1'; exit 0; fi\necho 'linker failed' >&2\nexit 7");
        let failed = inspect(c, &tool, true, DEADLINE);
        assert_eq!((failed.stage, failed.outcome), (Stage::Compile, Outcome::Error));
        assert_eq!(failed.version.as_deref(), Some("cc control 1\n"));
        let process = failed.process.unwrap();
        assert_eq!(process.exit_code, Some(7));
        assert_eq!(process.stderr, "linker failed\n");
    }

    #[test]
    fn rejects_wrong_output_and_reports_the_same_pass_in_both_formats() {
        let directory = tempfile::tempdir().unwrap();
        let js = PROBES.iter().find(|probe| probe.lane == Lane::Javascript).unwrap();
        let tool = script(directory.path(), "if [ \"$1\" = --version ]; then printf 'runtime 1.2.3\\nbuild 456\\n'; else echo 41; fi");
        let wrong = inspect(js, &tool, true, DEADLINE);
        assert_eq!((wrong.stage, wrong.outcome, wrong.actual), (Stage::Verify, Outcome::Error, Some(41)));

        let tool = script(directory.path(), "if [ \"$1\" = --version ]; then printf 'runtime 1.2.3\\nbuild 456\\n'; else echo 42; fi");
        let options = options(tool, Some(Lane::Javascript));
        let report = report(&options);
        let mut text = Vec::new();
        let mut json = Vec::new();
        render(&report, Format::Text, &mut text).unwrap();
        render(&report, Format::Json, &mut json).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&json).unwrap();
        let lane = &json["lanes"][0];
        assert_eq!(json["schema"], SCHEMA);
        assert_eq!(lane["outcome"], "pass");
        assert_eq!(lane["expected"], 42);
        assert_eq!(lane["actual"], 42);
        assert_eq!(lane["version"], "runtime 1.2.3\nbuild 456\n");

        let text = std::str::from_utf8(&text).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next().unwrap(), format!("Doctor schema {} | compiler-lab {} | probe", json["schema"], json["lab_version"].as_str().unwrap()));
        assert_eq!(lines.next(), Some("javascript: pass (verify)"));
        let fields: serde_json::Map<String, serde_json::Value> = lines.map(|line| {
            let (key, value) = line.trim_start().split_once(": ").unwrap();
            (key.to_owned(), serde_json::from_str(value).unwrap())
        }).collect();
        assert_eq!(fields.len(), lane.as_object().unwrap().len() - 3);
        for (key, value) in fields {
            assert_eq!(value, lane[&key]);
        }
    }

    #[test]
    fn times_out_and_removes_private_work_directory() {
        let directory = tempfile::tempdir().unwrap();
        let sentinel = directory.path().join("work");
        let tool = script(directory.path(), &format!("pwd > '{}'\n/bin/sleep 30 &\nwait", sentinel.display()));
        let timed_out = inspect(&PROBES[0], &tool, true, Duration::from_secs(1));
        assert_eq!((timed_out.stage, timed_out.outcome), (Stage::Version, Outcome::Timeout));
        assert!(timed_out.version.is_none());
        assert_eq!(timed_out.process.unwrap().status, ProcessStatus::Timeout);
        let work = fs::read_to_string(sentinel).unwrap();
        assert!(!Path::new(work.trim_end()).exists());
    }

    #[test]
    fn shares_the_capture_budget_across_stages_and_streams() {
        let directory = tempfile::tempdir().unwrap();
        let js = PROBES.iter().find(|probe| probe.lane == Lane::Javascript).unwrap();
        let tool = script(directory.path(), "if [ \"$1\" = --version ]; then echo 'node'; else printf '42\\n'; printf '%65530sX\\n' '' >&2; fi");
        let report = inspect(js, &tool, true, DEADLINE);
        assert_eq!((report.stage, report.outcome), (Stage::Execute, Outcome::Error));
        assert_eq!(report.version.as_deref(), Some("node\n"));
        let process = report.process.unwrap();
        assert!(process.truncated);
        assert_eq!(process.stdout.len() + process.stderr.len(), CAPTURE_LIMIT - "node\n".len());
    }
}
