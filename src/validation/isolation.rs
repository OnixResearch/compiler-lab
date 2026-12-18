//! Installed-binary checks for the unchanged repair sandbox policies.

use super::repair_checker::{Artifact, Sandbox};
use super::{CommonOptions, Outcome, Session, hash_file, process_passed};
use crate::process::ProcessOutput;
use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const NETWORK_BYTES: &[u8] = b"compiler-lab-isolation-control";

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
}

#[derive(Args)]
pub struct ProbeOptions {
    #[arg(long, value_enum)]
    operation: Operation,
    #[arg(long)]
    path: Option<PathBuf>,
    #[arg(long)]
    address: Option<SocketAddr>,
    #[arg(long, default_value = "changed")]
    contents: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Operation {
    Write,
    Temporary,
    Connect,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProbeEvidence {
    schema: u32,
    operation: Operation,
    path: Option<PathBuf>,
    address: Option<SocketAddr>,
    temporary_environment: BTreeMap<String, Option<PathBuf>>,
    success: bool,
    error_kind: Option<String>,
    raw_os_error: Option<i32>,
    detail: Option<String>,
}

/// Report operation errors as JSON. Only a complete probe returns a successful exit status.
pub fn run_probe(options: ProbeOptions) -> Result<bool> {
    let mut evidence = ProbeEvidence {
        schema: 1,
        operation: options.operation,
        path: options.path,
        address: options.address,
        temporary_environment: BTreeMap::new(),
        success: false,
        error_kind: None,
        raw_os_error: None,
        detail: None,
    };
    let result = match options.operation {
        Operation::Write => {
            let path = evidence
                .path
                .as_ref()
                .context("The write probe needs --path")?;
            fs::write(path, options.contents.as_bytes())
        }
        Operation::Temporary => {
            for name in ["TMPDIR", "TMP", "TEMP"] {
                evidence
                    .temporary_environment
                    .insert(name.into(), std::env::var_os(name).map(PathBuf::from));
            }
            let directory = evidence.temporary_environment["TMPDIR"]
                .as_ref()
                .context("The temporary probe needs TMPDIR")?;
            evidence.path = Some(directory.join("probe"));
            fs::write(evidence.path.as_ref().unwrap(), options.contents.as_bytes())
        }
        Operation::Connect => {
            let address = evidence
                .address
                .context("The connection probe needs --address")?;
            // The listener needs a real TCP connection, not name resolution or a socket allocation.
            TcpStream::connect_timeout(&address, Duration::from_secs(2)).and_then(|mut stream| {
                stream.set_write_timeout(Some(Duration::from_secs(2)))?;
                stream.write_all(NETWORK_BYTES)
            })
        }
    };
    match result {
        Ok(()) => evidence.success = true,
        Err(error) => {
            evidence.error_kind = Some(format!("{:?}", error.kind()));
            evidence.raw_os_error = error.raw_os_error();
            evidence.detail = Some(error.to_string());
        }
    }
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &evidence)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(true)
}

#[derive(Serialize)]
struct FileState {
    bytes: Vec<u8>,
    blake3: String,
    mode: u32,
    uid: u32,
    gid: u32,
}

#[derive(Serialize)]
struct FileEvidence {
    path: PathBuf,
    expected_bytes: Vec<u8>,
    before: Option<FileState>,
    after: Option<FileState>,
    bytes_match: bool,
    permissions_match: bool,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Expected {
    Allow,
    PermissionDenied,
}

#[derive(Serialize)]
struct NetworkEvidence {
    address: SocketAddr,
    expected_bytes: Vec<u8>,
    received_bytes: Vec<u8>,
    accepted_peer: Option<SocketAddr>,
    error_kind: Option<String>,
    raw_os_error: Option<i32>,
    detail: Option<String>,
    matched: bool,
}

#[derive(Serialize)]
struct Case {
    name: &'static str,
    matched_controls: &'static [&'static str],
    expected: Expected,
    outcome: Outcome,
    process: Option<ProcessOutput>,
    probe: Option<ProbeEvidence>,
    files: Vec<FileEvidence>,
    network: Option<NetworkEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    scope: &'static str,
    executables: BTreeMap<PathBuf, String>,
    source_snapshots: BTreeMap<String, String>,
    cases: Vec<Case>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("request.json", &options)?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::HarnessError,
        scope: "Installed native CLI probes for checker and generator isolation. No sandbox policy changes.",
        executables: BTreeMap::new(),
        source_snapshots: BTreeMap::new(),
        cases: Vec::new(),
        detail: None,
    };
    match check(&mut session, &mut report) {
        Ok(()) => {
            let offender = report
                .cases
                .iter()
                .find(|case| case.outcome != Outcome::Pass);
            report.outcome = offender.map_or(Outcome::Pass, |case| case.outcome);
            if let Some(case) = offender {
                report.detail = Some(super::sentence(format!(
                    "The {} probe ended with {}",
                    case.name,
                    case.outcome.label()
                )));
            }
        }
        Err(error) => {
            report.outcome = Outcome::from_error(&error);
            report.detail = Some(super::sentence(format!("{error:#}")));
        }
    }
    if report.outcome == Outcome::Pass {
        report.detail = Some(pass_detail(report.cases.len()));
    }
    session.finish(&report, report.outcome == Outcome::Pass)
}

fn check(session: &mut Session, report: &mut Report) -> Result<()> {
    ensure!(cfg!(unix), "Isolation evidence needs Unix file permissions");
    for (name, bytes) in [
        ("isolation.rs", include_bytes!("isolation.rs").as_slice()),
        (
            "repair_checker.rs",
            include_bytes!("repair_checker.rs").as_slice(),
        ),
        ("validation-mod.rs", include_bytes!("mod.rs").as_slice()),
        ("main.rs", include_bytes!("../main.rs").as_slice()),
    ] {
        let relative = format!("sources/{name}");
        write_bytes(session, &relative, bytes)?;
        report
            .source_snapshots
            .insert(relative, blake3::hash(bytes).to_hex().to_string());
    }
    let executable = std::env::current_exe()?.canonicalize()?;
    report
        .executables
        .insert(executable.clone(), hash_file(&executable)?);
    let sandbox = Sandbox::locate()?;
    let fixtures = session.root.join("fixtures");
    let case_directory = fixtures.join("case");
    let external = fixtures.join("external");
    let run = fixtures.join("run");
    let cache = fixtures.join("cache");
    for path in [&case_directory, &external, &run, &cache] {
        fs::create_dir_all(path)?;
        #[cfg(unix)]
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    let frozen = fixtures.join("original.rs");
    let tool = external.join("tool");
    write_bytes(session, "fixtures/original.rs", b"original")?;
    write_bytes(session, "fixtures/external/tool", b"original")?;
    #[cfg(unix)]
    {
        fs::set_permissions(&frozen, fs::Permissions::from_mode(0o600))?;
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o700))?;
    }
    let artifacts = [Artifact {
        path: tool.canonicalize()?,
        blake3: hash_file(&tool)?,
    }];

    // The unrestricted controls use the same target and bytes as each denied write.
    let command = write_command(&executable, &frozen, "changed");
    execute_case(
        session,
        report,
        ("frozen-write-control", &["checker-frozen-write-denial"]),
        command,
        Expected::Allow,
        Some((&frozen, b"changed")),
        None,
    )?;
    write_bytes(session, "fixtures/original.rs", b"original")?;
    let command = sandbox.wrap(
        &write_command(&executable, &frozen, "changed"),
        std::slice::from_ref(&case_directory),
        false,
        true,
    )?;
    execute_case(
        session,
        report,
        (
            "checker-frozen-write-denial",
            &["frozen-write-control", "checker-case-write-control"],
        ),
        command,
        Expected::PermissionDenied,
        Some((&frozen, b"original")),
        None,
    )?;
    let output = case_directory.join("result");
    let command = sandbox.wrap(
        &write_command(&executable, &output, "changed"),
        std::slice::from_ref(&case_directory),
        false,
        true,
    )?;
    execute_case(
        session,
        report,
        (
            "checker-case-write-control",
            &["checker-frozen-write-denial"],
        ),
        command,
        Expected::Allow,
        Some((&output, b"changed")),
        None,
    )?;

    execute_case(
        session,
        report,
        (
            "trusted-tool-write-control",
            &["generator-tool-write-denial"],
        ),
        write_command(&executable, &tool, "changed"),
        Expected::Allow,
        Some((&tool, b"changed")),
        None,
    )?;
    write_bytes(session, "fixtures/external/tool", b"original")?;
    let command = sandbox.generator(
        &write_command(&executable, &tool, "changed"),
        &external,
        &run,
        &cache,
        &artifacts,
    )?;
    execute_case(
        session,
        report,
        (
            "generator-tool-write-denial",
            &[
                "trusted-tool-write-control",
                "generator-result-write-control",
            ],
        ),
        command,
        Expected::PermissionDenied,
        Some((&tool, b"original")),
        None,
    )?;
    let result = external.join("results/result");
    let command = sandbox.generator(
        &write_command(&executable, &result, "result"),
        &external,
        &run,
        &cache,
        &artifacts,
    )?;
    execute_case(
        session,
        report,
        (
            "generator-result-write-control",
            &["generator-tool-write-denial"],
        ),
        command,
        Expected::Allow,
        Some((&result, b"result")),
        None,
    )?;
    let temporary = run.join("generator-tmp/probe");
    let mut command = Command::new(&executable);
    command.args([
        "__isolation-probe",
        "--operation",
        "temporary",
        "--contents",
        "temporary",
    ]);
    let command = sandbox.generator(&command, &external, &run, &cache, &artifacts)?;
    execute_case(
        session,
        report,
        (
            "generator-private-temporary-control",
            &["generator-tool-write-denial"],
        ),
        command,
        Expected::Allow,
        Some((&temporary, b"temporary")),
        None,
    )?;

    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    let mut connection = Command::new(&executable);
    connection
        .args(["__isolation-probe", "--operation", "connect", "--address"])
        .arg(address.to_string());
    let allowed = sandbox.generator(&connection, &external, &run, &cache, &artifacts)?;
    execute_case(
        session,
        report,
        ("generator-network-control", &["checker-network-denial"]),
        allowed,
        Expected::Allow,
        None,
        Some(&listener),
    )?;
    let denied = sandbox.wrap(
        &connection,
        std::slice::from_ref(&case_directory),
        false,
        true,
    )?;
    execute_case(
        session,
        report,
        (
            "checker-network-denial",
            &["generator-network-control", "generator-network-recheck"],
        ),
        denied,
        Expected::PermissionDenied,
        None,
        Some(&listener),
    )?;
    let allowed = sandbox.generator(&connection, &external, &run, &cache, &artifacts)?;
    execute_case(
        session,
        report,
        ("generator-network-recheck", &["checker-network-denial"]),
        allowed,
        Expected::Allow,
        None,
        Some(&listener),
    )?;
    session.check_storage()
}

fn write_command(executable: &Path, path: &Path, contents: &str) -> Command {
    let mut command = Command::new(executable);
    command
        .args(["__isolation-probe", "--operation", "write", "--path"])
        .arg(path)
        .arg("--contents")
        .arg(contents);
    command
}

fn write_bytes(session: &Session, relative: &str, bytes: &[u8]) -> Result<()> {
    session.check_storage()?;
    let path = session.root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = session.budget.create_stdout(&path)?;
    file.write_all(bytes)?;
    file.flush()?;
    session.check_storage()
}

fn file_state(path: &Path) -> Result<Option<FileState>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        metadata.is_file(),
        "The probe target is not a regular file: {}",
        path.display()
    );
    let bytes = fs::read(path)
        .with_context(|| format!("Cannot read the probe target {}", path.display()))?;
    #[cfg(unix)]
    let (mode, uid, gid) = (metadata.mode() & 0o7777, metadata.uid(), metadata.gid());
    #[cfg(not(unix))]
    anyhow::bail!("Isolation evidence needs Unix file permissions");
    #[cfg(unix)]
    Ok(Some(FileState {
        blake3: blake3::hash(&bytes).to_hex().to_string(),
        bytes,
        mode,
        uid,
        gid,
    }))
}

fn execute_case(
    session: &mut Session,
    report: &mut Report,
    (name, matched_controls): (&'static str, &'static [&'static str]),
    mut command: Command,
    expected: Expected,
    file: Option<(&Path, &[u8])>,
    listener: Option<&TcpListener>,
) -> Result<()> {
    let program = PathBuf::from(command.get_program()).canonicalize()?;
    if let std::collections::btree_map::Entry::Vacant(entry) = report.executables.entry(program) {
        let identity = hash_file(entry.key())?;
        entry.insert(identity);
    }
    let before = file
        .map(|(path, _)| file_state(path))
        .transpose()?
        .flatten();
    let mut case = Case {
        name,
        matched_controls,
        expected,
        outcome: Outcome::HarnessError,
        process: None,
        probe: None,
        files: Vec::new(),
        network: None,
        detail: None,
    };
    match session.run(name, &mut command) {
        Ok(process) => {
            if process_passed(&process) {
                match serde_json::from_str::<ProbeEvidence>(&process.stdout) {
                    Ok(probe) => {
                        let temporary = command.get_args().any(|arg| arg == "temporary");
                        let valid_target = if let Some((path, _)) = file {
                            probe.path.as_deref() == Some(path)
                                && probe.address.is_none()
                                && probe.operation
                                    == if temporary {
                                        Operation::Temporary
                                    } else {
                                        Operation::Write
                                    }
                        } else if let Some(listener) = listener {
                            probe.operation == Operation::Connect
                                && probe.address == Some(listener.local_addr()?)
                                && probe.path.is_none()
                        } else {
                            false
                        };
                        let valid_environment = !temporary
                            || file.is_some_and(|(path, _)| {
                                ["TMPDIR", "TMP", "TEMP"].iter().all(|name| {
                                    probe
                                        .temporary_environment
                                        .get(*name)
                                        .and_then(Option::as_deref)
                                        == path.parent()
                                })
                            });
                        let expected_result = match expected {
                            Expected::Allow => {
                                probe.success
                                    && probe.error_kind.is_none()
                                    && probe.raw_os_error.is_none()
                                    && probe.detail.is_none()
                            }
                            Expected::PermissionDenied => {
                                !probe.success
                                    && probe.error_kind.as_deref() == Some("PermissionDenied")
                                    && probe.raw_os_error.is_some_and(|code| {
                                        code == libc::EACCES || code == libc::EPERM
                                    })
                            }
                        };
                        case.outcome = if probe.schema == 1
                            && valid_target
                            && valid_environment
                            && expected_result
                        {
                            Outcome::Pass
                        } else {
                            Outcome::Fail
                        };
                        case.probe = Some(probe);
                    }
                    Err(error) => {
                        case.detail = Some(format!(
                            "The child did not return valid probe JSON: {error}"
                        ))
                    }
                }
            } else {
                case.outcome = match Outcome::from_process(&process) {
                    Outcome::Fail => Outcome::HarnessError,
                    outcome => outcome,
                };
                case.detail = Some(
                    "The probe did not complete. A launch failure is not a denial.".to_owned(),
                );
            }
            case.process = Some(process);
        }
        Err(error) => {
            case.outcome = Outcome::from_error(&error);
            case.detail = Some(format!("The probe did not complete: {error:#}"));
        }
    }
    if let Some((path, bytes)) = file {
        let after = file_state(path)?;
        let bytes_match = after.as_ref().is_some_and(|state| state.bytes == bytes);
        let permissions_match = after.as_ref().is_some_and(|state| {
            state.mode & 0o600 == 0o600
                && before.as_ref().is_none_or(|before| {
                    (state.mode, state.uid, state.gid) == (before.mode, before.uid, before.gid)
                })
        });
        if case.outcome == Outcome::Pass && (!bytes_match || !permissions_match) {
            case.outcome = Outcome::Fail;
        }
        case.files.push(FileEvidence {
            path: path.to_owned(),
            expected_bytes: bytes.to_vec(),
            before,
            after,
            bytes_match,
            permissions_match,
        });
    }
    if let Some(listener) = listener {
        let network = observe_network(listener, expected)?;
        if case.outcome == Outcome::Pass && !network.matched {
            case.outcome = Outcome::Fail;
        }
        case.network = Some(network);
    }
    if case.outcome != Outcome::Pass && case.detail.is_none() {
        case.detail = Some(case_detail(&case));
    }
    session.write(&format!("cases/{name}.json"), &case)?;
    report.cases.push(case);
    Ok(())
}

/// The pass sentence names the cases and the checked evidence.
fn pass_detail(cases: usize) -> String {
    format!(
        "Every one of the {cases} isolation cases matched its expected result, the exact bytes, and the permissions."
    )
}

/// The expected result names its label in prose.
fn expected_label(expected: Expected) -> &'static str {
    match expected {
        Expected::Allow => "allow",
        Expected::PermissionDenied => "permission_denied",
    }
}

/// The refusal names each part that differs from the expected result.
fn case_detail(case: &Case) -> String {
    let mut mismatches = Vec::new();
    for file in &case.files {
        if !file.bytes_match {
            mismatches.push(format!("the bytes at {} differ", file.path.display()));
        }
        if !file.permissions_match {
            mismatches.push(format!("the permissions at {} differ", file.path.display()));
        }
    }
    if case
        .network
        .as_ref()
        .is_some_and(|network| !network.matched)
    {
        mismatches.push("the network bytes did not match".to_owned());
    }
    if mismatches.is_empty() {
        let probe = case
            .probe
            .as_ref()
            .map(|probe| {
                format!(
                    "success {}, error kind {:?}",
                    probe.success, probe.error_kind
                )
            })
            .unwrap_or_else(|| "no probe result".to_owned());
        return format!(
            "The {} probe reports {probe}, and the expected result is {}",
            case.name,
            expected_label(case.expected)
        );
    }
    format!("The {} case fails: {}", case.name, mismatches.join(", "))
}

fn observe_network(listener: &TcpListener, expected: Expected) -> Result<NetworkEvidence> {
    let mut evidence = NetworkEvidence {
        address: listener.local_addr()?,
        expected_bytes: NETWORK_BYTES.to_vec(),
        received_bytes: Vec::new(),
        accepted_peer: None,
        error_kind: None,
        raw_os_error: None,
        detail: None,
        matched: false,
    };
    match listener.accept() {
        Ok((mut stream, peer)) => {
            evidence.accepted_peer = Some(peer);
            stream.set_read_timeout(Some(Duration::from_secs(2)))?;
            let mut bytes = [0_u8; NETWORK_BYTES.len()];
            match stream.read_exact(&mut bytes) {
                Ok(()) => {
                    evidence.received_bytes.extend_from_slice(&bytes);
                    evidence.matched =
                        matches!(expected, Expected::Allow) && bytes.as_slice() == NETWORK_BYTES;
                }
                Err(error) => {
                    evidence.error_kind = Some(format!("{:?}", error.kind()));
                    evidence.raw_os_error = error.raw_os_error();
                    evidence.detail = Some(error.to_string());
                }
            }
        }
        Err(error) => {
            evidence.matched = matches!(expected, Expected::PermissionDenied)
                && error.kind() == io::ErrorKind::WouldBlock;
            evidence.error_kind = Some(format!("{:?}", error.kind()));
            evidence.raw_os_error = error.raw_os_error();
            evidence.detail = Some(error.to_string());
        }
    }
    Ok(evidence)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(name: &'static str, outcome: Outcome, expected: Expected) -> Case {
        Case {
            name,
            matched_controls: &["checker-frozen-write-denial"],
            expected,
            outcome,
            process: None,
            probe: None,
            files: Vec::new(),
            network: None,
            detail: None,
        }
    }

    /// A differing file names its path and the part that differs.
    #[test]
    fn a_differing_file_names_its_path() {
        let mut frozen = case("frozen-write-control", Outcome::Fail, Expected::Allow);
        frozen.files.push(FileEvidence {
            path: "/tmp/fixtures/original.rs".into(),
            expected_bytes: b"changed".to_vec(),
            before: None,
            after: None,
            bytes_match: false,
            permissions_match: true,
        });
        assert_eq!(
            case_detail(&frozen),
            "The frozen-write-control case fails: the bytes at /tmp/fixtures/original.rs differ"
        );
    }

    /// A probe-only mismatch names the probe result and the expected result.
    #[test]
    fn a_probe_mismatch_names_both_results() {
        let only_probe = case("network-probe", Outcome::Fail, Expected::PermissionDenied);
        assert_eq!(
            case_detail(&only_probe),
            "The network-probe probe reports no probe result, and the expected result is permission_denied"
        );
        assert_eq!(
            pass_detail(3),
            "Every one of the 3 isolation cases matched its expected result, the exact bytes, and the permissions."
        );
        assert_eq!(expected_label(Expected::Allow), "allow");
        assert_eq!(
            expected_label(Expected::PermissionDenied),
            "permission_denied"
        );
    }
}
