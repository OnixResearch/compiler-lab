mod optimized;

use super::{
    CommonOptions, Compiler, CompilerOptions, Outcome, Session, find_tool, hash_file,
    process_passed,
};
use crate::dataset::file_digest;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use target_lexicon::{Architecture, OperatingSystem, Triple, Vendor};

const SCHEMA: u32 = 3;
const DRIVER: &str = include_str!("debugger_drivers/lldb_driver.py");
const SOURCE: &str = r#"#[repr(C)]
struct Pair {
    left: i64,
    right: i64,
}

#[inline(never)]
fn debug_inner(seed: i64) -> i64 {
    let mut scalar = seed - 48;
    let mut pair = Pair { left: seed + 8, right: 4660 };
    std::hint::black_box((&scalar, &pair)); // BREAK_FIRST
    scalar += 5;
    pair.left += 3;
    std::hint::black_box((&scalar, &pair)); // BREAK_SECOND
    scalar + pair.left + pair.right
}

#[inline(never)]
fn debug_outer() -> i64 {
    let outer_seed = 11_i64;
    let result = debug_inner(outer_seed);
    std::hint::black_box((&outer_seed, result));
    result
}

fn main() {
    let result = debug_outer();
    std::hint::black_box(result);
    assert_eq!(result, 4650);
}
"#;

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(flatten)]
    pub compiler: CompilerOptions,
    /// Select an LLDB executable with Python SB API support.
    #[arg(long)]
    pub debugger: Option<PathBuf>,
    /// Select the executable target. The default is the compiler host.
    #[arg(long)]
    pub target: Option<String>,
    /// Check marker attribution and bound local values at optimization level 2.
    #[arg(long, conflicts_with = "replay")]
    pub optimized: bool,
    /// Replay retained debugger evidence without a debugger process.
    #[arg(long, conflicts_with_all = ["debugger", "target"])]
    pub replay: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Identity {
    executable: PathBuf,
    blake3: String,
    version: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceLocation {
    file: PathBuf,
    line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resolution: Option<optimized::Resolution>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Breakpoint {
    index: usize,
    id: u32,
    locations: Vec<SourceLocation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    requested: Option<optimized::Site>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    index: usize,
    function: String,
    file: PathBuf,
    line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context: Option<optimized::FrameContext>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Local {
    value: Option<i64>,
    type_name: String,
    byte_size: u64,
    signed_integer: bool,
    error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    frame: Option<usize>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    index: usize,
    state: String,
    stop_reason: String,
    breakpoint_id: u32,
    hit_breakpoint_ids: Vec<u32>,
    hits: u32,
    frames: Vec<Frame>,
    locals: BTreeMap<String, Local>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop: Option<optimized::Stop>,
}

// Schema 3 replay compares the original O0 Debug strings in Check.observed.
// Do not add an absent O2 field to those strings.
macro_rules! record_debug {
    ($ty:ident, [$($field:ident),+], $extra:ident) => {
        impl std::fmt::Debug for $ty {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let mut record = f.debug_struct(stringify!($ty));
                $(record.field(stringify!($field), &self.$field);)+
                if let Some(value) = &self.$extra { record.field(stringify!($extra), value); }
                record.finish()
            }
        }
    };
}
record_debug!(SourceLocation, [file, line], resolution);
record_debug!(Breakpoint, [index, id, locations], requested);
record_debug!(Frame, [index, function, file, line], context);
record_debug!(
    Local,
    [value, type_name, byte_size, signed_integer, error],
    frame
);
record_debug!(
    Observation,
    [
        index,
        state,
        stop_reason,
        breakpoint_id,
        hit_breakpoint_ids,
        hits,
        frames,
        locals
    ],
    stop
);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecutableIdentity {
    path: PathBuf,
    sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DecodedResult {
    schema: u32,
    target: String,
    executable: Option<ExecutableIdentity>,
    breakpoints: Vec<Breakpoint>,
    observations: Vec<Observation>,
    fatal_kind: Option<String>,
    error: Option<String>,
    cleanup_error: Option<String>,
    inferior_stdout: String,
    inferior_stderr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    module: Option<optimized::Module>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Check {
    name: String,
    passed: bool,
    expected: String,
    observed: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    status: Option<optimized::Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    frame: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Fixture {
    source: PathBuf,
    source_blake3: String,
    executable: PathBuf,
    executable_sha256: Option<String>,
    breakpoint_lines: [u32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    debug_info: Option<FileIdentity>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FileIdentity {
    path: PathBuf,
    blake3: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Replay {
    source: String,
    identities_match: bool,
    checks_match: bool,
    original_outcome: Outcome,
}

#[derive(Debug, Serialize, Deserialize)]
struct Report {
    schema: u32,
    request: serde_json::Value,
    outcome: Outcome,
    passed: bool,
    debugger: Option<Identity>,
    driver: Option<FileIdentity>,
    commands: Option<FileIdentity>,
    target: Option<String>,
    fixture: Fixture,
    decoded: Option<DecodedResult>,
    checks: Vec<Check>,
    detail: Option<String>,
    #[serde(default)]
    replay: Option<Replay>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    if let Some(source) = &options.replay {
        let report = replay(&mut session, source)?;
        return session.finish(&report, report.passed);
    }
    let root = session
        .root
        .canonicalize()
        .context("Cannot resolve the evidence directory")?;
    let lines = [source_line("BREAK_FIRST"), source_line("BREAK_SECOND")];
    let source = root.join("debugger_fixture.rs");
    let executable = root.join("debugger_fixture");
    fs::write(&source, SOURCE).context("Cannot preserve the debugger fixture")?;
    session.check_storage()?;
    let mut report = Report {
        schema: SCHEMA,
        request: serde_json::json!({
            "toolchain": options.common.toolchain,
            "backend": options.compiler.backend,
            "gcc_backend": options.compiler.gcc_backend,
            "gcc_sysroot": options.compiler.gcc_sysroot,
            "gcc_library": options.compiler.gcc_library,
            "debugger": options.debugger,
            "target": options.target,
            "timeout_ms": options.common.timeout_ms,
            "max_storage_mib": options.common.max_storage_mib,
            "min_free_mib": options.common.min_free_mib,
            "driver": "lldb-python-sb-api",
        }),
        outcome: Outcome::Unverified,
        passed: false,
        debugger: None,
        driver: None,
        commands: None,
        target: None,
        fixture: Fixture {
            source,
            source_blake3: blake3::hash(SOURCE.as_bytes()).to_hex().to_string(),
            executable,
            executable_sha256: None,
            breakpoint_lines: lines,
            debug_info: None,
        },
        decoded: None,
        checks: Vec::new(),
        detail: None,
        replay: None,
    };
    if options.optimized {
        report.request["opt_level"] = serde_json::json!(2);
    }
    match execute(&options, &mut session, &mut report) {
        Ok(outcome) => report.outcome = outcome,
        Err(error) => {
            report.outcome = Outcome::from_error(&error);
            report.detail = Some(super::sentence(format!("{error:#}")));
        }
    }
    report.passed = report.outcome == Outcome::Pass;
    session.finish(&report, report.passed)
}

/// Revalidate a retained debugger bundle without a debugger process.
fn replay(_session: &mut Session, source: &Path) -> Result<Report> {
    let retained: Report = serde_json::from_slice(
        &fs::read(source.join("report.json"))
            .with_context(|| format!("Read the retained report at {}", source.display()))?,
    )
    .context("The retained debugger report does not decode")?;
    ensure!(
        retained.schema == SCHEMA,
        "The retained report schema is not {SCHEMA}"
    );
    let fixture = &retained.fixture;
    let mut identities_match = fs::read(&fixture.source)
        .ok()
        .is_some_and(|bytes| blake3::hash(&bytes).to_hex().to_string() == fixture.source_blake3);
    identities_match &= fixture.executable_sha256.as_ref().is_some_and(|expected| {
        file_digest(&fixture.executable).ok().as_deref() == Some(expected.as_str())
    });
    let optimized = retained.request["opt_level"].as_u64() == Some(2);
    identities_match &= match &fixture.debug_info {
        Some(info) => optimized && verify_retained_file(info, "debug information").is_ok(),
        None => !optimized,
    };
    if let Some(debugger) = &retained.debugger {
        identities_match &=
            hash_file(&debugger.executable).ok().as_deref() == Some(debugger.blake3.as_str());
    } else {
        identities_match = false;
    }
    for identity in [retained.driver.as_ref(), retained.commands.as_ref()]
        .into_iter()
        .flatten()
    {
        identities_match &=
            hash_file(&identity.path).ok().as_deref() == Some(identity.blake3.as_str());
    }
    let result_path = fixture
        .source
        .parent()
        .context("The retained fixture has no parent")?
        .join("lldb_result.json");
    let raw_decoded: Option<DecodedResult> = fs::read(&result_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    identities_match &=
        serde_json::to_value(&raw_decoded).ok() == serde_json::to_value(&retained.decoded).ok();
    let checks = if retained.checks.is_empty() {
        Vec::new()
    } else {
        let decoded = retained
            .decoded
            .as_ref()
            .context("The retained report has checks without a decoded record")?;
        validate(
            decoded,
            &fixture.source,
            &fixture.breakpoint_lines,
            retained.target.as_deref().unwrap_or(""),
            &fixture.executable,
            fixture.executable_sha256.as_deref().unwrap_or(""),
            fixture.debug_info.as_ref(),
        )
    };
    let checks_match = checks == retained.checks
        && (!optimized
            || (retained.passed == (retained.outcome == Outcome::Pass)
                && (!retained.passed || (!checks.is_empty() && checks.iter().all(|c| c.passed)))));
    let outcome = if identities_match && checks_match {
        retained.outcome
    } else {
        Outcome::HarnessError
    };
    let passed = retained.passed && identities_match && checks_match;
    Ok(Report {
        schema: SCHEMA,
        request: retained.request.clone(),
        outcome,
        passed,
        debugger: retained.debugger.clone(),
        driver: retained.driver.clone(),
        commands: retained.commands.clone(),
        target: retained.target.clone(),
        fixture: retained.fixture.clone(),
        decoded: retained.decoded.clone(),
        checks,
        detail: Some(if passed {
            "The retained debugger bundle matches its recorded identities and checks.".to_owned()
        } else if !identities_match {
            "The retained debugger bundle does not match its recorded identities.".to_owned()
        } else if !checks_match {
            "The retained debugger bundle does not match its recorded checks.".to_owned()
        } else {
            "The retained debugger result was not a pass.".to_owned()
        }),
        replay: Some(Replay {
            source: source.display().to_string(),
            identities_match,
            checks_match,
            original_outcome: retained.outcome,
        }),
    })
}

/// Name a failed command, its status, exit state, and first stderr line.
fn process_detail(label: &str, output: &crate::process::ProcessOutput) -> String {
    let status = output.status.label();
    let exit = match output.exit_code {
        Some(code) => format!("exit code {code}"),
        None => "no exit code".to_owned(),
    };
    let line = output
        .stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty());
    super::sentence(match line {
        Some(line) => format!("{label}: {status}, {exit}: {line}"),
        None => format!("{label}: {status}, {exit}, and it captured no message"),
    })
}

fn source_line(marker: &str) -> u32 {
    SOURCE
        .lines()
        .position(|line| line.contains(marker))
        .expect("fixture marker") as u32
        + 1
}

fn debugger_path(requested: Option<&Path>) -> Result<PathBuf> {
    let path = requested.unwrap_or_else(|| Path::new("lldb"));
    find_tool(path.to_str().context("The debugger name is not UTF-8")?)
}

fn read_observations(path: &Path) -> Result<Option<DecodedResult>> {
    #[cfg(not(unix))]
    {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("Cannot inspect the LLDB observations"),
        };
        ensure!(
            metadata.is_file(),
            "The LLDB observations must be a regular file: {}",
            path.display()
        );
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("Cannot read the LLDB observations"),
    };
    decode_observations(path, file).map(Some)
}

fn decode_observations(path: &Path, file: fs::File) -> Result<DecodedResult> {
    ensure!(
        file.metadata()
            .context("Cannot inspect the LLDB observations")?
            .is_file(),
        "The LLDB observations must be a regular file: {}",
        path.display()
    );
    serde_json::from_reader(std::io::BufReader::new(file)).with_context(|| {
        format!(
            "The LLDB observation format is invalid at {}",
            path.display()
        )
    })
}

fn execute(options: &Options, session: &mut Session, report: &mut Report) -> Result<Outcome> {
    // Proxy executables select the tool from argv[0]. Keep its name.
    let debugger = std::path::absolute(debugger_path(options.debugger.as_deref())?)
        .context("Cannot resolve the debugger executable")?;
    let debugger_hash = hash_file(&debugger)?;
    let version = session.run("debugger-version", Command::new(&debugger).arg("--version"))?;
    report.debugger = Some(Identity {
        executable: debugger.clone(),
        blake3: debugger_hash,
        version: format!("{}{}", version.stdout, version.stderr),
    });
    if !process_passed(&version) {
        report.detail = Some(process_detail(
            "The debugger version probe failed",
            &version,
        ));
        return Ok(match version.status {
            crate::process::ProcessStatus::Timeout => Outcome::Timeout,
            crate::process::ProcessStatus::StorageLimit => Outcome::StorageLimit,
            _ => Outcome::Unavailable,
        });
    }
    let debugger_identity = report
        .debugger
        .as_ref()
        .context("The debugger tool identity is absent")?;
    let compiler = Compiler::resolve(session, &options.common.toolchain, &options.compiler)?;
    let target = options
        .target
        .clone()
        .unwrap_or_else(|| compiler.toolchain.host.clone());
    report.target = Some(target.clone());
    let mut compile = compiler.command(if options.optimized { 2 } else { 0 })?;
    compile
        .arg(&report.fixture.source)
        .args([
            "--crate-name",
            "debugger_fixture",
            "--edition",
            "2021",
            "--target",
        ])
        .arg(&target)
        .args([
            "-Cdebuginfo=2",
            "-Cstrip=none",
            "-Cforce-frame-pointers=yes",
        ])
        .arg("-o")
        .arg(&report.fixture.executable);
    if target.contains("apple-darwin") {
        compile.arg("-Csplit-debuginfo=packed");
    } else {
        compile.arg("-Csplit-debuginfo=off");
    }
    let output = session.run("debugger-compile", &mut compile)?;
    if !process_passed(&output) {
        report.detail = Some(process_detail(
            "The debugger fixture compile failed",
            &output,
        ));
        return Ok(Outcome::from_process(&output));
    }
    report.fixture.executable_sha256 = Some(file_digest(&report.fixture.executable)?);
    verify_retained_source(&report.fixture)?;
    if options.optimized {
        let path = if target.contains("apple-darwin") {
            report
                .fixture
                .executable
                .with_extension("dSYM")
                .join("Contents/Resources/DWARF/debugger_fixture")
        } else {
            report.fixture.executable.clone()
        };
        let info = FileIdentity {
            blake3: hash_file(&path)?,
            path,
        };
        report.fixture.debug_info = Some(info);
    }
    let root = report
        .fixture
        .source
        .parent()
        .context("The fixture has no directory")?;
    let driver = FileIdentity {
        path: root.join("lldb_driver.py"),
        blake3: blake3::hash(DRIVER.as_bytes()).to_hex().to_string(),
    };
    let commands = root.join("lldb_commands.txt");
    let result = root.join("lldb_result.json");
    fs::write(&driver.path, DRIVER).context("Cannot preserve the LLDB driver")?;
    report.driver = Some(driver);
    let driver_identity = report
        .driver
        .as_ref()
        .context("The LLDB driver identity is absent")?;
    let mut configuration = serde_json::json!({
        "source": report.fixture.source,
        "executable": report.fixture.executable,
        "lines": report.fixture.breakpoint_lines,
        "working_directory": root,
        "result": result,
    });
    if options.optimized {
        configuration["optimized"] = serde_json::json!(true);
        configuration["source_lines"] = serde_json::json!(SOURCE.lines().count());
    }
    session.write("debugger-configuration.json", &configuration)?;
    let encoded = hex_bytes(&serde_json::to_vec(&configuration)?);
    let driver_path = driver_identity
        .path
        .to_str()
        .context("The driver path is not UTF-8")?;
    ensure!(
        !driver_path.contains(['\n', '\r']),
        "The driver path contains a line break"
    );
    let quoted = driver_path.replace('\\', "\\\\").replace('"', "\\\"");
    let commands_text = format!(
        "command script import \"{quoted}\"\nscript lldb_driver.compiler_lab_run(bytes.fromhex(\"{encoded}\").decode(\"utf-8\"))\nquit\n"
    );
    let commands = FileIdentity {
        path: commands,
        blake3: blake3::hash(commands_text.as_bytes()).to_hex().to_string(),
    };
    fs::write(&commands.path, commands_text).context("Cannot preserve the LLDB commands")?;
    report.commands = Some(commands);
    let commands_identity = report
        .commands
        .as_ref()
        .context("The LLDB commands identity is absent")?;
    session.check_storage()?;
    verify_retained_debugger(debugger_identity)?;
    let output = session.run(
        "debugger-inspect",
        Command::new(&debugger)
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env_remove("DEVELOPER_DIR")
            .env_remove("SDKROOT")
            .args(["--batch", "--no-lldbinit", "--source"])
            .arg(&commands_identity.path),
    )?;
    let decoded = read_observations(&result);
    if !process_passed(&output) {
        let mut detail = process_detail("The LLDB inspection failed", &output);
        match decoded {
            Ok(decoded) => report.decoded = decoded,
            Err(error) => {
                detail.push(' ');
                detail.push_str(&super::sentence(format!("{error:#}")));
            }
        }
        report.detail = Some(detail);
        return Ok(Outcome::from_process(&output));
    }
    let Some(decoded) = decoded? else {
        report.detail = Some("LLDB did not produce SB API observations. Read the debugger output for Python or launch errors.".to_owned());
        return Ok(Outcome::Unsupported);
    };
    let outcome = match decoded.fatal_kind.as_deref() {
        Some("unavailable") => Outcome::Unavailable,
        Some("unsupported") => Outcome::Unsupported,
        Some(_) => Outcome::HarnessError,
        None if decoded.cleanup_error.is_some() => Outcome::HarnessError,
        None => {
            report.checks = validate(
                &decoded,
                &report.fixture.source,
                &report.fixture.breakpoint_lines,
                &target,
                &report.fixture.executable,
                report
                    .fixture
                    .executable_sha256
                    .as_deref()
                    .context("The fixture executable digest is absent")?,
                report.fixture.debug_info.as_ref(),
            );
            if report.checks.iter().all(|check| check.passed) {
                Outcome::Pass
            } else if options.optimized && !report.checks.iter().any(optimized::wrong_value_or_type)
            {
                Outcome::Unverified
            } else {
                Outcome::Fail
            }
        }
    };
    report.detail = decoded_detail(
        &report.fixture.executable,
        decoded
            .error
            .clone()
            .or_else(|| decoded.cleanup_error.clone()),
    );
    if options.optimized
        && report.detail.is_none()
        && let Some(check) = report.checks.iter().find(|check| !check.passed)
    {
        report.detail = Some(format!("{}: {}.", check.name, check.observed));
    }
    report.decoded = Some(decoded);
    if outcome == Outcome::Pass {
        verify_retained_source(&report.fixture)?;
        verify_retained_executable(&report.fixture)?;
        if let Some(info) = &report.fixture.debug_info {
            verify_retained_file(info, "debug information")?;
        }
        verify_retained_debugger(debugger_identity)?;
        verify_retained_file(driver_identity, "LLDB driver")?;
        verify_retained_file(commands_identity, "LLDB commands")?;
    }
    Ok(outcome)
}

fn verify_retained_file(identity: &FileIdentity, label: &str) -> Result<()> {
    let metadata = fs::symlink_metadata(&identity.path).map_err(|error| {
        anyhow::anyhow!(
            "Inspect the retained {label} at {}: {error}",
            identity.path.display()
        )
    })?;
    ensure!(
        metadata.is_file(),
        "The retained {label} must be a regular file: {}",
        identity.path.display()
    );
    let observed = hash_file(&identity.path).map_err(|error| {
        anyhow::anyhow!(
            "Read the retained {label} at {}: {error:#}",
            identity.path.display()
        )
    })?;
    ensure!(
        observed == identity.blake3,
        "The {label} digest differs at {}: expected {}, observed {observed}",
        identity.path.display(),
        identity.blake3
    );
    Ok(())
}

fn verify_retained_debugger(identity: &Identity) -> Result<()> {
    // A tool alias can select a proxy through its original executable name.
    let metadata = fs::metadata(&identity.executable).map_err(|error| {
        anyhow::anyhow!(
            "Inspect the retained debugger tool at {}: {error}",
            identity.executable.display()
        )
    })?;
    ensure!(
        metadata.is_file(),
        "The debugger tool must resolve to a regular file: {}",
        identity.executable.display()
    );
    let observed = hash_file(&identity.executable).map_err(|error| {
        anyhow::anyhow!(
            "Read the retained debugger tool at {}: {error:#}",
            identity.executable.display()
        )
    })?;
    ensure!(
        observed == identity.blake3,
        "The debugger tool digest differs at {}: expected {}, observed {observed}",
        identity.executable.display(),
        identity.blake3
    );
    Ok(())
}

fn verify_retained_source(fixture: &Fixture) -> Result<()> {
    let metadata = fs::symlink_metadata(&fixture.source).map_err(|error| {
        anyhow::anyhow!(
            "Inspect the retained debugger source at {}: {error}",
            fixture.source.display()
        )
    })?;
    let expected_bytes = SOURCE.len() as u64;
    ensure!(
        metadata.is_file() && metadata.len() == expected_bytes,
        "The retained debugger source must be a regular file with {expected_bytes} bytes: {}",
        fixture.source.display()
    );
    let observed = hash_file(&fixture.source).map_err(|error| {
        anyhow::anyhow!(
            "Read the retained debugger source at {}: {error:#}",
            fixture.source.display()
        )
    })?;
    ensure!(
        observed == fixture.source_blake3,
        "The debugger source digest differs at {}: expected {}, observed {observed}",
        fixture.source.display(),
        fixture.source_blake3
    );
    Ok(())
}

fn verify_retained_executable(fixture: &Fixture) -> Result<()> {
    let expected = fixture
        .executable_sha256
        .as_deref()
        .context("The fixture executable digest is absent")?;
    let metadata = fs::symlink_metadata(&fixture.executable).map_err(|error| {
        anyhow::anyhow!(
            "Inspect the retained debugger executable at {}: {error}",
            fixture.executable.display()
        )
    })?;
    ensure!(
        metadata.is_file(),
        "The retained debugger executable must be a regular file: {}",
        fixture.executable.display()
    );
    let observed = file_digest(&fixture.executable).map_err(|error| {
        anyhow::anyhow!(
            "Read the retained debugger executable at {}: {error:#}",
            fixture.executable.display()
        )
    })?;
    ensure!(
        observed == expected,
        "The debugger executable digest differs at {}: expected {expected}, observed {observed}",
        fixture.executable.display()
    );
    Ok(())
}

/// A decoded failure names the executable that LLDB could not inspect.
fn decoded_detail(executable: &std::path::Path, cause: Option<String>) -> Option<String> {
    cause.map(|cause| {
        format!(
            "The LLDB inspection of {} failed: {cause}",
            executable.display()
        )
    })
}

fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        result.push(HEX[(byte >> 4) as usize] as char);
        result.push(HEX[(byte & 15) as usize] as char);
    }
    result
}

fn function_matches(observed: &str, expected: &str) -> bool {
    let name = observed.split('(').next().unwrap_or("").trim();
    name == expected
        || name
            .strip_prefix(expected)
            .and_then(|suffix| suffix.strip_prefix("::h"))
            .is_some_and(|hash| {
                hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
}

fn target_matches(expected: &str, observed: &str) -> bool {
    let (Ok(mut expected), Ok(mut observed)) =
        (expected.parse::<Triple>(), observed.parse::<Triple>())
    else {
        return false;
    };
    if expected.architecture == Architecture::Unknown
        || expected.operating_system == OperatingSystem::Unknown
    {
        return false;
    }
    // Rust uses unversioned Darwin. LLDB can use versioned macOS or Darwin.
    if expected.operating_system == OperatingSystem::Darwin(None)
        && matches!(
            observed.operating_system,
            OperatingSystem::MacOSX(_) | OperatingSystem::Darwin(_)
        )
    {
        observed.operating_system = OperatingSystem::Darwin(None);
    }
    if expected.operating_system == OperatingSystem::Linux
        && matches!(expected.vendor, Vendor::Unknown | Vendor::Pc)
        && matches!(observed.vendor, Vendor::Unknown | Vendor::Pc)
    {
        expected.vendor = Vendor::Unknown;
        observed.vendor = Vendor::Unknown;
    }
    expected == observed
}

fn expected_locals(index: usize) -> [(&'static str, i64); 5] {
    [
        ("scalar", -37 + index as i64 * 5),
        ("pair.left", 19 + index as i64 * 3),
        ("pair.right", 4660),
        ("seed", 11),
        ("outer_seed", 11),
    ]
}

fn validate(
    decoded: &DecodedResult,
    source: &Path,
    lines: &[u32; 2],
    expected_target: &str,
    expected_executable: &Path,
    expected_executable_sha256: &str,
    debug_info: Option<&FileIdentity>,
) -> Vec<Check> {
    let source_lines = SOURCE.lines().count() as u32;
    let mut checks = Vec::new();
    let mut check = |name: String, passed: bool, expected: String, observed: String| {
        checks.push(Check {
            name,
            passed,
            expected,
            observed,
            status: None,
            frame: None,
        });
    };
    check(
        "schema".into(),
        decoded.schema == SCHEMA,
        SCHEMA.to_string(),
        decoded.schema.to_string(),
    );
    let executable = decoded.executable.as_ref();
    check(
        "executable-path".into(),
        executable.is_some_and(|identity| identity.path == expected_executable),
        expected_executable.display().to_string(),
        executable
            .map(|identity| identity.path.display().to_string())
            .unwrap_or_else(|| "absent".into()),
    );
    check(
        "executable-sha256".into(),
        executable.is_some_and(|identity| identity.sha256 == expected_executable_sha256),
        expected_executable_sha256.to_owned(),
        executable
            .map(|identity| identity.sha256.clone())
            .unwrap_or_else(|| "absent".into()),
    );
    check(
        "target".into(),
        target_matches(expected_target, &decoded.target),
        expected_target.to_owned(),
        decoded.target.clone(),
    );
    check(
        "driver-errors".into(),
        decoded.fatal_kind.is_none() && decoded.error.is_none() && decoded.cleanup_error.is_none(),
        "No driver or cleanup errors".into(),
        format!(
            "{:?} {:?} {:?}",
            decoded.fatal_kind, decoded.error, decoded.cleanup_error
        ),
    );
    check(
        "breakpoint-count".into(),
        decoded.breakpoints.len() == 2,
        "2".into(),
        decoded.breakpoints.len().to_string(),
    );
    check(
        "breakpoint-identities".into(),
        matches!(
            decoded.breakpoints.as_slice(),
            [first, second] if first.id > 0 && second.id > 0 && first.id != second.id
        ),
        "Two distinct nonzero breakpoint IDs".into(),
        format!(
            "{:?}, {:?}",
            decoded.breakpoints.first().map(|point| point.id),
            decoded.breakpoints.get(1).map(|point| point.id)
        ),
    );
    check(
        "observation-count".into(),
        decoded.observations.len() == 2,
        "2".into(),
        decoded.observations.len().to_string(),
    );
    if let Some(info) = debug_info {
        optimized::check_stops(
            &mut checks,
            decoded,
            source,
            lines,
            expected_executable,
            info,
        );
        return checks;
    }
    for (index, &line) in lines.iter().enumerate() {
        let breakpoint = decoded.breakpoints.get(index);
        let resolved = breakpoint.is_some_and(|point| {
            point.index == index
                && point.id > 0
                && !point.locations.is_empty()
                && point
                    .locations
                    .iter()
                    .all(|location| location.file == source && location.line == line)
        });
        check(
            format!("breakpoint-{index}-location"),
            resolved,
            format!("{}:{line}", source.display()),
            format!("{breakpoint:?}"),
        );
        let observation = decoded.observations.get(index);
        let stopped = observation.is_some_and(|state| {
            state.index == index
                && state.state == "stopped"
                && state.stop_reason == "breakpoint"
                && state.hits == 1
                && breakpoint.is_some_and(|point| {
                    point.id == state.breakpoint_id && state.hit_breakpoint_ids.contains(&point.id)
                })
        });
        check(
            format!("breakpoint-{index}-hit"),
            stopped,
            "One hit at the requested breakpoint".into(),
            format!("{observation:?}"),
        );
        for (frame_index, function) in [
            "debugger_fixture::debug_inner",
            "debugger_fixture::debug_outer",
            "debugger_fixture::main",
        ]
        .iter()
        .enumerate()
        {
            let frame = observation.and_then(|state| state.frames.get(frame_index));
            let valid = frame.is_some_and(|frame| {
                frame.index == frame_index
                    && function_matches(&frame.function, function)
                    && frame.file == source
                    && frame.line > 0
                    && frame.line <= source_lines
                    && (frame_index != 0 || frame.line == line)
            });
            check(
                format!("breakpoint-{index}-frame-{frame_index}"),
                valid,
                format!("{function} at {}:1..={source_lines}", source.display()),
                format!("{frame:?}"),
            );
        }
        for (name, expected) in expected_locals(index) {
            let local = observation.and_then(|state| state.locals.get(name));
            let valid = local.is_some_and(|local| {
                local.value == Some(expected)
                    && local.error.is_none()
                    && !local.type_name.is_empty()
                    && local.byte_size == 8
                    && local.signed_integer
            });
            check(
                format!("breakpoint-{index}-local-{name}"),
                valid,
                format!("i64 {expected}"),
                format!("{local:?}"),
            );
        }
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXECUTABLE_SHA256: &str =
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    pub(super) fn observations() -> DecodedResult {
        let source = PathBuf::from("/fixture/debugger_fixture.rs");
        let lines = [11, 14];
        DecodedResult {
            schema: SCHEMA,
            module: None,
            target: "aarch64-apple-darwin".into(),
            executable: Some(ExecutableIdentity {
                path: PathBuf::from("/fixture/debugger_fixture"),
                sha256: EXECUTABLE_SHA256.to_owned(),
            }),
            breakpoints: lines
                .iter()
                .enumerate()
                .map(|(index, &line)| Breakpoint {
                    index,
                    id: index as u32 + 1,
                    requested: None,
                    locations: vec![SourceLocation {
                        file: source.clone(),
                        line,
                        resolution: None,
                    }],
                })
                .collect(),
            observations: lines
                .iter()
                .enumerate()
                .map(|(index, &line)| Observation {
                    index,
                    state: "stopped".into(),
                    stop_reason: "breakpoint".into(),
                    breakpoint_id: index as u32 + 1,
                    hit_breakpoint_ids: vec![index as u32 + 1],
                    hits: 1,
                    stop: None,
                    frames: ["debug_inner", "debug_outer", "main"]
                        .iter()
                        .enumerate()
                        .map(|(frame_index, name)| Frame {
                            index: frame_index,
                            function: format!("debugger_fixture::{name}"),
                            file: source.clone(),
                            line,
                            context: None,
                        })
                        .collect(),
                    locals: [
                        ("scalar", -37 + index as i64 * 5),
                        ("pair.left", 19 + index as i64 * 3),
                        ("pair.right", 4660),
                        ("seed", 11),
                        ("outer_seed", 11),
                    ]
                    .into_iter()
                    .map(|(name, value)| {
                        (
                            name.into(),
                            Local {
                                value: Some(value),
                                type_name: "i64".into(),
                                byte_size: 8,
                                signed_integer: true,
                                error: None,
                                frame: None,
                            },
                        )
                    })
                    .collect(),
                })
                .collect(),
            fatal_kind: None,
            error: None,
            cleanup_error: None,
            inferior_stdout: String::new(),
            inferior_stderr: String::new(),
        }
    }

    fn accepted(decoded: &DecodedResult) -> bool {
        validate(
            decoded,
            Path::new("/fixture/debugger_fixture.rs"),
            &[11, 14],
            "aarch64-apple-darwin",
            Path::new("/fixture/debugger_fixture"),
            EXECUTABLE_SHA256,
            None,
        )
        .iter()
        .all(|check| check.passed)
    }

    #[test]
    fn accepts_complete_live_state_records() {
        assert!(accepted(&observations()));
    }

    #[test]
    fn breakpoint_ids_bind_distinct_requested_stops() {
        for (ids, expected) in [
            ([1, 2], true),
            ([7, 42], true),
            ([u32::MAX, 7], true),
            ([7, 7], false),
            ([0, 42], false),
            ([7, 0], false),
        ] {
            let mut decoded = observations();
            for ((breakpoint, observation), id) in decoded
                .breakpoints
                .iter_mut()
                .zip(&mut decoded.observations)
                .zip(ids)
            {
                breakpoint.id = id;
                observation.breakpoint_id = id;
                observation.hit_breakpoint_ids[0] = id;
            }
            assert_eq!(accepted(&decoded), expected, "{ids:?}");
        }
    }

    #[test]
    fn a_substituted_executable_path_cannot_pass() {
        let mut decoded = observations();
        decoded.executable.as_mut().unwrap().path = PathBuf::from("/other/debugger_fixture");
        assert!(!accepted(&decoded));
    }

    #[test]
    fn changed_executable_bytes_cannot_pass() {
        let mut decoded = observations();
        decoded.executable.as_mut().unwrap().sha256 = crate::dataset::digest(b"changed executable");
        assert!(!accepted(&decoded));
    }

    #[test]
    fn an_old_decoder_schema_cannot_pass() {
        let mut decoded = observations();
        decoded.schema = SCHEMA - 1;
        assert!(!accepted(&decoded));
    }

    #[test]
    fn unbound_executable_records_cannot_pass() {
        let mut value = serde_json::to_value(observations()).unwrap();
        value.as_object_mut().unwrap().remove("executable");
        let decoded = serde_json::from_value(value).unwrap();
        assert!(!accepted(&decoded));
    }

    #[test]
    fn a_nonempty_target_does_not_establish_target_identity() {
        for target in [
            "x86_64-apple-darwin",
            "aarch64_be-apple-darwin",
            "aarch64-unknown-linux-gnu",
            "aarch64-apple-ios14.0.0",
            "aarch64-apple-darwin-gnu",
            "unknown-unknown-unknown",
            "not-a-target",
        ] {
            let mut decoded = observations();
            decoded.target = target.to_owned();
            assert!(!accepted(&decoded), "{target}");
        }
    }

    #[test]
    fn native_lldb_target_spelling_keeps_the_selected_target() {
        let mut decoded = observations();
        decoded.target = "arm64-apple-macosx14.0.0".to_owned();
        assert!(accepted(&decoded));
    }

    #[test]
    fn linux_vendor_aliases_keep_architecture_and_abi_constraints() {
        let selected = "x86_64-unknown-linux-gnu";
        assert!(target_matches(selected, "x86_64-pc-linux-gnu"));
        for observed in [
            "i686-pc-linux-gnu",
            "x86_64-pc-linux-musl",
            "x86_64-pc-linux-gnux32",
            "x86_64-pc-windows-gnu",
            "x86_64-pc-linux-gnu-coff",
            "x86_64-wrs-linux-gnu",
        ] {
            assert!(!target_matches(selected, observed), "{observed}");
        }
    }

    #[test]
    fn rejects_wrong_scalar_and_aggregate_values() {
        for name in ["scalar", "pair.left", "pair.right", "outer_seed"] {
            let mut decoded = observations();
            decoded.observations[1].locals.get_mut(name).unwrap().value = Some(0);
            assert!(!accepted(&decoded), "{name}");
        }
    }

    #[test]
    fn rejects_wrong_types_even_with_expected_numbers() {
        for index in 0..2 {
            for name in ["scalar", "pair.left", "pair.right", "seed", "outer_seed"] {
                for (type_name, byte_size, signed_integer) in
                    [("i32", 4, true), ("u64", 8, false), ("", 8, true)]
                {
                    let mut decoded = observations();
                    let local = decoded.observations[index].locals.get_mut(name).unwrap();
                    local.type_name = type_name.into();
                    local.byte_size = byte_size;
                    local.signed_integer = signed_integer;
                    assert!(!accepted(&decoded), "{index} {name} {type_name}");
                }
            }
        }
    }

    #[test]
    fn accepts_signed_i64_type_aliases() {
        let mut decoded = observations();
        for observation in &mut decoded.observations {
            for local in observation.locals.values_mut() {
                local.type_name = "long".into();
            }
        }
        assert!(accepted(&decoded));
    }

    #[test]
    fn missing_type_evidence_cannot_pass() {
        let value = serde_json::to_value(observations()).unwrap();
        for field in ["byte_size", "signed_integer"] {
            let mut missing = value.clone();
            missing["observations"][0]["locals"]["scalar"]
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(serde_json::from_value::<DecodedResult>(missing).is_err());
        }
    }

    #[test]
    fn frame_locations_must_stay_inside_the_frozen_source() {
        let last_line = SOURCE.lines().count() as u32;
        let mut boundary = observations();
        boundary.observations[0].frames[2].line = last_line;
        assert!(accepted(&boundary));
        for stop in 0..2 {
            for frame in 1..3 {
                for line in [0, last_line + 1] {
                    let mut decoded = observations();
                    decoded.observations[stop].frames[frame].line = line;
                    assert!(
                        !accepted(&decoded),
                        "stop {stop}, frame {frame}, line {line}"
                    );
                }
            }
        }
    }

    #[test]
    fn rejects_missing_or_false_frame_names() {
        let mut decoded = observations();
        decoded.observations[0].frames.remove(1);
        assert!(!accepted(&decoded));
        let mut decoded = observations();
        decoded.observations[0].frames[1].function = "other::debugger_fixture::debug_outer".into();
        assert!(!accepted(&decoded));
    }

    #[test]
    fn rejects_unreadable_values_even_with_expected_numbers() {
        let mut decoded = observations();
        decoded.observations[0]
            .locals
            .get_mut("scalar")
            .unwrap()
            .error = Some("Memory is not readable.".into());
        assert!(!accepted(&decoded));
    }

    #[test]
    fn rejects_missing_hits_wrong_lines_and_early_exit() {
        let mut decoded = observations();
        decoded.observations[0].hit_breakpoint_ids = vec![99];
        assert!(!accepted(&decoded));
        let mut decoded = observations();
        decoded.observations[0].frames[0].line = 12;
        assert!(!accepted(&decoded));
        let mut decoded = observations();
        decoded.observations.pop();
        assert!(!accepted(&decoded));
    }

    #[test]
    fn compile_success_without_state_cannot_pass() {
        let mut decoded = observations();
        decoded.observations.clear();
        assert!(!accepted(&decoded));
    }

    #[test]
    fn rejects_reordered_stops_and_unresolved_source_locations() {
        let mut decoded = observations();
        decoded.observations.swap(0, 1);
        assert!(!accepted(&decoded));
        let mut decoded = observations();
        decoded.breakpoints[0].locations.clear();
        assert!(!accepted(&decoded));
        let mut decoded = observations();
        decoded.breakpoints[0].locations[0].file = PathBuf::from("/other/debugger_fixture.rs");
        assert!(!accepted(&decoded));
    }

    #[test]
    fn rejects_signal_stops_and_repeated_breakpoint_hits() {
        let mut decoded = observations();
        decoded.observations[0].stop_reason = "signal".into();
        assert!(!accepted(&decoded));
        let mut decoded = observations();
        decoded.observations[0].hits = 2;
        assert!(!accepted(&decoded));
    }

    #[cfg(unix)]
    #[test]
    fn successful_inspection_needs_retained_fixture_files() {
        const CONTROL_ROOT: &str = "COMPILER_LAB_DEBUGGER_RETENTION_TEST_ROOT";
        const CONTROL_ACTION: &str = "COMPILER_LAB_DEBUGGER_RETENTION_TEST_ACTION";
        if let Some(root) = std::env::var_os(CONTROL_ROOT) {
            let root = PathBuf::from(root);
            let configuration: serde_json::Value = serde_json::from_slice(
                &fs::read(root.join("debugger-configuration.json")).unwrap(),
            )
            .unwrap();
            let source = PathBuf::from(configuration["source"].as_str().unwrap());
            let executable = PathBuf::from(configuration["executable"].as_str().unwrap());
            let mut decoded = observations();
            decoded.target = target_lexicon::HOST.to_string();
            decoded.executable = Some(ExecutableIdentity {
                path: executable.clone(),
                sha256: file_digest(&executable).unwrap(),
            });
            for (index, breakpoint) in decoded.breakpoints.iter_mut().enumerate() {
                let line = configuration["lines"][index].as_u64().unwrap() as u32;
                breakpoint.locations = vec![SourceLocation {
                    file: source.clone(),
                    line,
                    resolution: None,
                }];
                for frame in &mut decoded.observations[index].frames {
                    frame.file = source.clone();
                    frame.line = line;
                }
            }
            fs::write(
                configuration["result"].as_str().unwrap(),
                serde_json::to_vec(&decoded).unwrap(),
            )
            .unwrap();
            match std::env::var(CONTROL_ACTION).unwrap().as_str() {
                "commands-bytes" => {
                    use std::io::Write;
                    fs::OpenOptions::new()
                        .write(true)
                        .open(root.join("lldb_commands.txt"))
                        .unwrap()
                        .write_all(b"#")
                        .unwrap();
                }
                "driver-bytes" => {
                    use std::io::Write;
                    fs::OpenOptions::new()
                        .write(true)
                        .open(root.join("lldb_driver.py"))
                        .unwrap()
                        .write_all(&[DRIVER.as_bytes()[0] ^ 1])
                        .unwrap();
                }
                "debugger-bytes" => {
                    fs::write(
                        root.parent().unwrap().join("debugger"),
                        "# injected debugger byte change\n",
                    )
                    .unwrap();
                }
                "debugger-remove" => {
                    fs::remove_file(root.parent().unwrap().join("debugger")).unwrap();
                }
                "result-symlink" => {
                    let result = Path::new(configuration["result"].as_str().unwrap());
                    let original = root.join("observations-original.json");
                    fs::rename(result, &original).unwrap();
                    std::os::unix::fs::symlink(original, result).unwrap();
                }
                "remove" => fs::remove_file(&executable).unwrap(),
                "bytes" => {
                    use std::io::{Read, Seek, SeekFrom, Write};
                    let mut file = fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&executable)
                        .unwrap();
                    let mut byte = [0];
                    file.read_exact(&mut byte).unwrap();
                    byte[0] ^= 1;
                    file.seek(SeekFrom::Start(0)).unwrap();
                    file.write_all(&byte).unwrap();
                }
                "symlink" => {
                    let original = root.join("compiled-original");
                    fs::rename(&executable, &original).unwrap();
                    std::os::unix::fs::symlink(original, &executable).unwrap();
                }
                "directory" => {
                    fs::remove_file(&executable).unwrap();
                    fs::create_dir(&executable).unwrap();
                }
                "source-bytes" => {
                    fs::write(&source, SOURCE.replace("seed - 48", "seed - 47")).unwrap();
                }
                "source-remove" => fs::remove_file(&source).unwrap(),
                "source-symlink" => {
                    let original = root.join("source-original.rs");
                    fs::rename(&source, &original).unwrap();
                    std::os::unix::fs::symlink(original, &source).unwrap();
                }
                "source-directory" => {
                    fs::remove_file(&source).unwrap();
                    fs::create_dir(&source).unwrap();
                }
                _ => panic!("Unknown executable control"),
            }
            return;
        }
        let test_binary = std::env::current_exe().unwrap();
        let quoted = test_binary.to_str().unwrap().replace('\'', "'\\''");
        for action in [
            "commands-bytes",
            "driver-bytes",
            "debugger-bytes",
            "debugger-remove",
            "result-symlink",
            "source-bytes",
            "source-remove",
            "source-symlink",
            "source-directory",
            "remove",
            "bytes",
            "symlink",
            "directory",
        ] {
            let body = format!(
                "if [ \"$1\" = \"--version\" ]; then exit 0; fi\n\
                 {CONTROL_ROOT}=\"${{4%/*}}\" {CONTROL_ACTION}={action} \
                 exec '{quoted}' --exact \
                 validation::debugger::tests::successful_inspection_needs_retained_fixture_files \
                 --nocapture"
            );
            let (report, process) = failed_debugger(&body, "30000", "debugger-inspect");
            assert_eq!(process.status, crate::process::ProcessStatus::Success);
            assert_eq!(report["outcome"], "harness_error", "{action}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn opened_observation_fifos_cannot_supply_state() -> Result<()> {
        use std::ffi::CString;
        use std::io::Write;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};

        let directory = tempfile::tempdir()?;
        let path = directory.path().join("observations");
        let name = CString::new(path.as_os_str().as_bytes())?;
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let reader = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)?;
        assert!(reader.metadata()?.file_type().is_fifo());
        let mut writer = fs::OpenOptions::new().write(true).open(&path)?;
        writer.write_all(&serde_json::to_vec(&observations())?)?;
        drop(writer);
        assert!(
            decode_observations(&path, reader).is_err(),
            "An opened FIFO cannot supply debugger observations"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn observation_fifos_cannot_block_decode() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::FileTypeExt;
        use std::time::Duration;

        const CONTROL_PATH: &str = "COMPILER_LAB_DEBUGGER_OBSERVATION_FIFO_TEST_PATH";
        if let Some(path) = std::env::var_os(CONTROL_PATH) {
            let path = PathBuf::from(path);
            assert!(fs::symlink_metadata(&path).unwrap().file_type().is_fifo());
            assert!(read_observations(&path).is_err());
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let fifo = directory.path().join("observations");
        let name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let output = crate::process::run_command(
            Command::new(std::env::current_exe().unwrap())
                .env(CONTROL_PATH, &fifo)
                .args([
                    "--exact",
                    "validation::debugger::tests::observation_fifos_cannot_block_decode",
                    "--nocapture",
                ]),
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(
            output.status,
            crate::process::ProcessStatus::Success,
            "{output:?}"
        );
        assert_eq!(output.exit_code, Some(0));
    }

    #[cfg(unix)]
    fn failed_debugger(
        body: &str,
        timeout_ms: &str,
        command_label: &str,
    ) -> (serde_json::Value, crate::process::ProcessOutput) {
        use clap::Parser;
        use std::os::unix::fs::PermissionsExt;

        #[derive(Parser)]
        struct Cli {
            #[command(flatten)]
            options: Options,
        }

        let directory = tempfile::tempdir().unwrap();
        let debugger = directory.path().join("debugger");
        fs::write(&debugger, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&debugger, fs::Permissions::from_mode(0o700)).unwrap();
        let out = directory.path().join("out");
        let cli = Cli::parse_from([
            "debugger",
            "--debugger",
            debugger.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--timeout-ms",
            timeout_ms,
            "--min-free-mib",
            "128",
        ]);
        assert!(!run(cli.options).unwrap());
        let report = serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
        let archive = fs::read_dir(out.join("commands"))
            .unwrap()
            .map(|entry| entry.unwrap())
            .find(|entry| entry.file_name().to_string_lossy().ends_with(command_label))
            .unwrap()
            .path();
        let process =
            serde_json::from_slice(&fs::read(archive.join("process.json")).unwrap()).unwrap();
        (report, process)
    }

    #[cfg(unix)]
    #[test]
    fn changed_debugger_bytes_block_inspection() {
        let body = "if [ \"$1\" = \"--version\" ]; then\n\
                    printf '\\n# injected debugger byte change\\n' >> \"$0\"\n\
                    exit 0\n\
                    fi\n\
                    exit 23";
        let (report, process) = failed_debugger(body, "30000", "debugger-version");
        assert_eq!(process.status, crate::process::ProcessStatus::Success);
        assert_eq!(report["outcome"], "harness_error");
    }

    #[cfg(unix)]
    #[test]
    fn a_version_probe_deadline_remains_a_timeout() {
        let (report, process) = failed_debugger("exec sleep 5", "50", "debugger-version");
        assert_eq!(process.status, crate::process::ProcessStatus::Timeout);
        assert_eq!(report["outcome"], "timeout");
        assert_eq!(report["passed"], false);
    }

    #[cfg(unix)]
    #[test]
    fn broken_version_probes_remain_unavailable() {
        for (body, exit_code) in [("exit 23", Some(23)), ("kill -TERM $$", None)] {
            let (report, process) = failed_debugger(body, "10000", "debugger-version");
            assert_eq!(process.status, crate::process::ProcessStatus::Failure);
            assert_eq!(process.exit_code, exit_code);
            assert_eq!(report["outcome"], "unavailable");
            assert_eq!(report["passed"], false);
        }
    }

    #[cfg(unix)]
    #[test]
    fn malformed_observations_do_not_hide_inspection_failures() {
        use crate::process::ProcessStatus;

        for (stop, status, exit_code, outcome) in [
            ("exit 23", ProcessStatus::Failure, Some(23), "fail"),
            ("kill -TERM $$", ProcessStatus::Failure, None, "fail"),
            ("exit 0", ProcessStatus::Success, Some(0), "harness_error"),
        ] {
            let body = format!(
                "if [ \"$1\" = \"--version\" ]; then exit 0; fi\nprintf '{{' > \"${{4%/*}}/lldb_result.json\"\n{stop}"
            );
            let (report, process) = failed_debugger(&body, "30000", "debugger-inspect");
            assert_eq!(process.status, status);
            assert_eq!(process.exit_code, exit_code);
            assert_eq!(report["outcome"], outcome);
            assert_eq!(report["passed"], false);
            assert!(report["decoded"].is_null());
        }
    }

    #[test]
    fn permission_and_cleanup_errors_cannot_pass() {
        let mut decoded = observations();
        decoded.fatal_kind = Some("unavailable".into());
        decoded.error = Some("ptrace: Operation not permitted".into());
        assert!(!accepted(&decoded));
        let mut decoded = observations();
        decoded.cleanup_error = Some("The process did not terminate.".into());
        assert!(!accepted(&decoded));
    }
}
