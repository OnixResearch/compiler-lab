use crate::storage::{StorageBudget, StorageLimitError};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fs::File;
use std::path::Path;
use std::process::Command;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Duration;

#[cfg(unix)]
struct RequestControl {
    check: Box<dyn Fn() -> Result<()>>,
    budget: StorageBudget,
}

#[cfg(unix)]
thread_local! {
    static REQUEST_CONTROL: std::cell::RefCell<Option<RequestControl>> = const { std::cell::RefCell::new(None) };
}

/// Limit process work on this thread for the duration of one local request.
#[cfg(unix)]
pub fn with_request_control<T>(
    check: impl Fn() -> Result<()> + 'static,
    budget: StorageBudget,
    run: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<RequestControl>);
    impl Drop for Restore {
        fn drop(&mut self) {
            REQUEST_CONTROL.with(|slot| slot.replace(self.0.take()));
        }
    }
    let saved = REQUEST_CONTROL.with(|slot| {
        slot.replace(Some(RequestControl {
            check: Box::new(check),
            budget,
        }))
    });
    let _scope = Restore(saved);
    run()
}

#[cfg(unix)]
fn check_request() -> Result<()> {
    REQUEST_CONTROL.with(|slot| match slot.borrow().as_ref() {
        Some(control) => (control.check)(),
        None => Ok(()),
    })
}

/// A program that cannot start because its file is absent.
///
/// The type keeps the advice text and the `NotFound` meaning without an OS tail.
#[derive(Debug)]
pub struct MissingProgram {
    pub command: String,
}

impl std::fmt::Display for MissingProgram {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Cannot start the command {}. Add its program to PATH or name an explicit path",
            self.command
        )
    }
}

impl std::error::Error for MissingProgram {}

/// A program that the host cannot execute, with the cause and the remedy.
#[derive(Debug)]
pub struct UnstartableProgram {
    pub command: String,
    pub cause: String,
}

impl std::fmt::Display for UnstartableProgram {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Cannot start the command {}: {}. Name a program that the host can execute",
            self.command, self.cause
        )
    }
}

impl std::error::Error for UnstartableProgram {}

/// A retained input that is absent, with the sentence that names it.
#[derive(Debug)]
pub struct AbsentInput {
    pub subject: String,
    pub path: String,
}

impl AbsentInput {
    /// Classify `NotFound` as [`AbsentInput`] and attach unreadable context otherwise.
    pub fn wrap_io(error: std::io::Error, subject: &str, path: &Path) -> anyhow::Error {
        if error.kind() == std::io::ErrorKind::NotFound {
            Self {
                subject: subject.to_owned(),
                path: path.display().to_string(),
            }
            .into()
        } else {
            anyhow::Error::new(error)
                .context(format!("{subject} is unreadable at {}", path.display()))
        }
    }
}

impl std::fmt::Display for AbsentInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} is absent at {}", self.subject, self.path)
    }
}

impl std::error::Error for AbsentInput {}

/// A missing prerequisite, with the advice that repairs it.
#[derive(Debug)]
pub struct AbsentPrerequisite {
    pub subject: String,
    pub path: String,
    pub advice: String,
}

impl std::fmt::Display for AbsentPrerequisite {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} is absent at {}. {}",
            self.subject, self.path, self.advice
        )
    }
}

impl std::error::Error for AbsentPrerequisite {}

/// Map `NotFound` to a caller-formatted error and attach context to any other I/O failure.
pub fn map_not_found(
    error: std::io::Error,
    absent: impl FnOnce() -> String,
    unreadable: impl FnOnce() -> String,
) -> anyhow::Error {
    if error.kind() == std::io::ErrorKind::NotFound {
        anyhow::anyhow!("{}", absent())
    } else {
        anyhow::Error::new(error).context(unreadable())
    }
}

/// Read a required regular file inside a named bundle directory with explicit missing/unreadable errors.
pub fn read_bundle_file(bundle: &Path, bundle_kind: &str, filename: &str) -> Result<Vec<u8>> {
    let path = bundle.join(filename);
    anyhow::ensure!(
        !path.exists() || path.is_file(),
        "The {bundle_kind} {filename} is not a file at {}",
        path.display()
    );
    std::fs::read(&path).map_err(|error| {
        map_not_found(
            error,
            || format!("The {bundle_kind} needs {filename} at {}", path.display()),
            || {
                format!(
                    "The {bundle_kind} cannot read {filename} at {}",
                    path.display()
                )
            },
        )
    })
}

/// Each pipe retains at most this many bytes, plus a truncation notice.
pub const OUTPUT_LIMIT: usize = 1024 * 1024;
const TRUNCATION_NOTICE: &str = "\n[compiler-lab: output limit reached]\n";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProcessStatus {
    Success,
    Failure,
    Timeout,
    StorageLimit,
}

impl ProcessStatus {
    /// Name the status for report details.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
            Self::Timeout => "timeout",
            Self::StorageLimit => "storage_limit",
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProcessTermination {
    schema: u32,
    state: TerminationState,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TerminationState {
    Exit {
        code: i32,
    },
    UnixSignal {
        signal: i32,
        os: Cow<'static, str>,
        arch: Cow<'static, str>,
        core_dumped: bool,
    },
    Unknown {
        reason: UnknownTermination,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnknownTermination {
    NotStarted,
    Unavailable,
    Legacy,
}

impl ProcessTermination {
    pub fn exit(code: i32) -> Self {
        Self {
            schema: 1,
            state: TerminationState::Exit { code },
        }
    }

    pub fn unknown(reason: UnknownTermination) -> Self {
        Self {
            schema: 1,
            state: TerminationState::Unknown { reason },
        }
    }

    pub fn state(&self) -> &TerminationState {
        &self.state
    }

    #[cfg(unix)]
    fn observed(status: std::process::ExitStatus) -> Self {
        use std::os::unix::process::ExitStatusExt;
        if let Some(code) = status.code() {
            Self::exit(code)
        } else if let Some(signal) = status.signal() {
            Self {
                schema: 1,
                state: TerminationState::UnixSignal {
                    signal,
                    os: Cow::Borrowed(std::env::consts::OS),
                    arch: Cow::Borrowed(std::env::consts::ARCH),
                    core_dumped: status.core_dumped(),
                },
            }
        } else {
            Self::unknown(UnknownTermination::Unavailable)
        }
    }
}

impl Default for ProcessTermination {
    fn default() -> Self {
        Self::unknown(UnknownTermination::Legacy)
    }
}

impl<'de> Deserialize<'de> for ProcessTermination {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Record {
            schema: u32,
            state: TerminationState,
        }
        let record = Record::deserialize(deserializer)?;
        if record.schema != 1 {
            return Err(serde::de::Error::custom(
                "Unsupported process termination schema",
            ));
        }
        if let TerminationState::UnixSignal {
            signal, os, arch, ..
        } = &record.state
        {
            if !(1..=127).contains(signal) {
                return Err(serde::de::Error::custom(
                    "A Unix terminating signal must be between 1 and 127",
                ));
            }
            let valid_cohort = |value: &str| {
                !value.is_empty()
                    && value.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
                    })
            };
            if !valid_cohort(os) || !valid_cohort(arch) {
                return Err(serde::de::Error::custom(
                    "A Unix signal needs an operating system and architecture cohort",
                ));
            }
        }
        Ok(Self {
            schema: record.schema,
            state: record.state,
        })
    }
}

struct GroupRssSampler {
    stop: Arc<AtomicBool>,
    peak: Arc<AtomicU64>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl GroupRssSampler {
    fn start(group: libc::pid_t) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let peak = Arc::new(AtomicU64::new(0));
        let thread_stop = Arc::clone(&stop);
        let thread_peak = Arc::clone(&peak);
        let handle = std::thread::spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                if let Some(rss) = process_group_rss(group) {
                    thread_peak.fetch_max(rss, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        Self {
            stop,
            peak,
            handle: Some(handle),
        }
    }

    fn finish(mut self) -> Option<u64> {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let peak = self.peak.load(Ordering::Relaxed);
        (peak > 0).then_some(peak)
    }
}

impl Drop for GroupRssSampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn process_group_rss(group: libc::pid_t) -> Option<u64> {
    let output = Command::new("ps")
        .args(["-axo", "pid=,pgid=,rss="])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut total = 0_u64;
    let mut matched = false;
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let _pid = fields.next()?.parse::<u32>().ok()?;
        let pgid = fields.next()?.parse::<u32>().ok()?;
        let rss = fields.next()?.parse::<u64>().ok()?;
        if pgid == group as u32 {
            total = total.saturating_add(rss.saturating_mul(1024));
            matched = true;
        }
    }
    matched.then_some(total)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProcessOutput {
    pub status: ProcessStatus,
    pub exit_code: Option<i32>,
    pub termination: ProcessTermination,
    pub stdout: String,
    pub stderr: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout_utf8: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr_utf8: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout_raw: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr_raw: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_group_rss_bytes: Option<u64>,
    pub elapsed_ms: u64,
}

impl ProcessOutput {
    pub fn stdout_matches(&self, expected: &str) -> bool {
        Self::stream_matches(
            &self.stdout,
            self.stdout_utf8,
            self.stdout_raw.as_deref(),
            expected,
        )
    }

    pub fn stderr_matches(&self, expected: &str) -> bool {
        Self::stream_matches(
            &self.stderr,
            self.stderr_utf8,
            self.stderr_raw.as_deref(),
            expected,
        )
    }

    fn stream_matches(text: &str, utf8: Option<bool>, raw: Option<&[u8]>, expected: &str) -> bool {
        if text.len() > OUTPUT_LIMIT {
            return false;
        }
        match (utf8, raw) {
            (Some(true), None) => text.as_bytes() == expected.as_bytes(),
            _ => false,
        }
    }
}

impl<'de> Deserialize<'de> for ProcessOutput {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Record {
            status: ProcessStatus,
            exit_code: Option<i32>,
            #[serde(default)]
            termination: ProcessTermination,
            stdout: String,
            stderr: String,
            stdout_utf8: Option<bool>,
            stderr_utf8: Option<bool>,
            stdout_raw: Option<Vec<u8>>,
            stderr_raw: Option<Vec<u8>>,
            #[serde(default)]
            peak_group_rss_bytes: Option<u64>,
            elapsed_ms: u64,
        }
        let record = Record::deserialize(deserializer)?;
        for (utf8, raw) in [
            (record.stdout_utf8, record.stdout_raw.as_deref()),
            (record.stderr_utf8, record.stderr_raw.as_deref()),
        ] {
            match (utf8, raw) {
                (None | Some(true), None) => {}
                (Some(false), Some(bytes)) if std::str::from_utf8(bytes).is_err() => {}
                _ => {
                    return Err(serde::de::Error::custom(
                        "Process output encoding differs from its raw bytes",
                    ));
                }
            }
        }
        match record.termination.state() {
            TerminationState::Exit { code } => {
                if record.exit_code != Some(*code)
                    || (record.status == ProcessStatus::Success && *code != 0)
                    || (record.status == ProcessStatus::Failure && *code == 0)
                {
                    return Err(serde::de::Error::custom(
                        "The observed exit differs from its process result",
                    ));
                }
            }
            TerminationState::UnixSignal { .. } => {
                if record.exit_code.is_some() || record.status == ProcessStatus::Success {
                    return Err(serde::de::Error::custom(
                        "A Unix signal cannot have an exit code or success status",
                    ));
                }
            }
            TerminationState::Unknown { .. } => {}
        }
        Ok(Self {
            status: record.status,
            exit_code: record.exit_code,
            termination: record.termination,
            stdout: record.stdout,
            stderr: record.stderr,
            stdout_utf8: record.stdout_utf8,
            stderr_utf8: record.stderr_utf8,
            stdout_raw: record.stdout_raw,
            stderr_raw: record.stderr_raw,
            peak_group_rss_bytes: record.peak_group_rss_bytes,
            elapsed_ms: record.elapsed_ms,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessTrace {
    pub schema: u32,
    pub stdout_captured: bool,
    pub budget_enabled: bool,
    pub events: Vec<ProcessEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProcessEvent {
    PrecheckPassed {},
    PrecheckBlocked {},
    Spawned {},
    StdoutClosed {},
    StderrClosed {},
    Reaped { success: bool },
    StorageObserved {},
    Stop { cause: StopCause },
    GroupCleanupRequested {},
    TerminationRequested {},
    ExecutionFinished {},
    FinalStorageChecked { exceeded: bool },
    ResultSelected { status: ProcessStatus },
    CleanupFinished {},
    Returned { status: ProcessStatus },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopCause {
    Timeout,
    StorageLimit,
}

trait EventSink {
    const ENABLED: bool;

    fn emit(&mut self, event: impl FnOnce() -> ProcessEvent);
}

struct NoTrace;

impl EventSink for NoTrace {
    const ENABLED: bool = false;

    #[inline(always)]
    fn emit(&mut self, _event: impl FnOnce() -> ProcessEvent) {}
}

impl EventSink for ProcessTrace {
    const ENABLED: bool = true;

    fn emit(&mut self, event: impl FnOnce() -> ProcessEvent) {
        self.events.push(event());
    }
}

/// Return process events, including cleanup events, when execution fails.
pub fn run_command_traced(
    command: &mut Command,
    timeout: Duration,
    stdout_path: Option<&Path>,
    budget: Option<&StorageBudget>,
) -> (Result<ProcessOutput>, ProcessTrace) {
    let mut trace = ProcessTrace {
        schema: 1,
        stdout_captured: stdout_path.is_none(),
        budget_enabled: budget.is_some(),
        events: Vec::new(),
    };
    #[cfg(unix)]
    let result = unix::run_with_sink(
        command,
        timeout,
        stdout_path,
        budget,
        &mut trace,
        false,
        None,
    );
    #[cfg(not(unix))]
    let result = {
        let _ = (command, timeout, stdout_path, budget);
        Err(anyhow::anyhow!(
            "bounded process execution needs Unix process groups"
        ))
    };
    (result, trace)
}

pub fn run_command(command: &mut Command, timeout: Duration) -> Result<ProcessOutput> {
    #[cfg(unix)]
    {
        unix::run(command, timeout, None, None, false)
    }
    #[cfg(not(unix))]
    {
        let _ = (command, timeout);
        anyhow::bail!("bounded process execution needs Unix process groups")
    }
}

/// Share a byte budget across both streams and successive commands.
/// Return whether this command discarded any bytes. The budget counts raw bytes.
/// Check the truncation flag before comparing captured output to expected output.
pub fn run_command_with_capture_budget(
    command: &mut Command,
    timeout: Duration,
    remaining: &mut usize,
) -> Result<(ProcessOutput, bool)> {
    #[cfg(unix)]
    {
        let mut capture = CaptureBudget {
            remaining,
            truncated: false,
        };
        let output = unix::run_with_sink(
            command,
            timeout,
            None,
            None,
            &mut NoTrace,
            false,
            Some(&mut capture),
        )?;
        Ok((output, capture.truncated))
    }
    #[cfg(not(unix))]
    {
        let _ = (command, timeout, remaining);
        anyhow::bail!("bounded process execution needs Unix process groups")
    }
}

#[cfg(unix)]
struct CaptureBudget<'a> {
    remaining: &'a mut usize,
    truncated: bool,
}

/// Stream stdout to a file without the pipe capture limit.
pub fn run_command_to_file(
    command: &mut Command,
    timeout: Duration,
    stdout: &Path,
) -> Result<ProcessOutput> {
    #[cfg(unix)]
    {
        unix::run(command, timeout, Some(stdout), None, false)
    }
    #[cfg(not(unix))]
    {
        let _ = (command, timeout, stdout);
        anyhow::bail!("bounded process execution needs Unix process groups")
    }
}

/// Check storage before, during, and after the command.
/// Checks occur near 100 ms intervals. Accounting time can extend each interval.
/// This guard is not an operating-system disk quota.
pub fn run_command_with_budget(
    command: &mut Command,
    timeout: Duration,
    budget: &StorageBudget,
) -> Result<ProcessOutput> {
    #[cfg(unix)]
    {
        unix::run(command, timeout, None, Some(budget), false)
    }
    #[cfg(not(unix))]
    {
        let _ = (command, timeout, budget);
        anyhow::bail!("bounded process execution needs Unix process groups")
    }
}

/// Sample the process-group peak RSS while the command runs.
pub fn run_command_sampled_group(
    command: &mut Command,
    timeout: Duration,
) -> Result<ProcessOutput> {
    #[cfg(unix)]
    {
        unix::run(command, timeout, None, None, true)
    }
    #[cfg(not(unix))]
    {
        let _ = (command, timeout);
        anyhow::bail!("bounded process execution needs Unix process groups")
    }
}

/// Sample the process-group peak RSS under a storage budget.
pub fn run_command_sampled_group_with_budget(
    command: &mut Command,
    timeout: Duration,
    budget: &StorageBudget,
) -> Result<ProcessOutput> {
    #[cfg(unix)]
    {
        unix::run(command, timeout, None, Some(budget), true)
    }
    #[cfg(not(unix))]
    {
        let _ = (command, timeout, budget);
        anyhow::bail!("bounded process execution needs Unix process groups")
    }
}

/// Stream stdout under the budget root without traversal through symbolic links.
pub fn run_command_to_file_with_budget(
    command: &mut Command,
    timeout: Duration,
    stdout: &Path,
    budget: &StorageBudget,
) -> Result<ProcessOutput> {
    #[cfg(unix)]
    {
        unix::run(command, timeout, Some(stdout), Some(budget), false)
    }
    #[cfg(not(unix))]
    {
        let _ = (command, timeout, stdout, budget);
        anyhow::bail!("bounded process execution needs Unix process groups")
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::io::{self, Read};
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Stdio};
    use std::time::Instant;

    const STORAGE_CHECK_INTERVAL: Duration = Duration::from_millis(100);

    struct ProcessGroup<'a, S: EventSink> {
        child: Child,
        group: libc::pid_t,
        reaped: bool,
        termination_requested: bool,
        sink: &'a mut S,
    }

    impl<S: EventSink> ProcessGroup<'_, S> {
        fn exited(&mut self) -> Result<bool> {
            // SAFETY: Zero is valid for the integer and pointer fields of siginfo_t.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            loop {
                // SAFETY: info is writable for one siginfo_t. P_PID selects our child.
                // WNOWAIT keeps its PID reserved until we reap it.
                let result = unsafe {
                    libc::waitid(
                        libc::P_PID,
                        self.group as libc::id_t,
                        &mut info,
                        libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                    )
                };
                if result == 0 {
                    // SAFETY: WEXITED selects child status information. With no event,
                    // the PID field stays zero or is set to zero by waitid.
                    return Ok(unsafe { info.si_pid() } != 0);
                }
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                if error.raw_os_error() == Some(libc::ECHILD) {
                    // Without wait ownership, do not use this PID again.
                    self.reaped = true;
                }
                return Err(error).context("cannot observe child process exit");
            }
        }

        fn reap(&mut self) -> Result<std::process::ExitStatus> {
            let status = self.child.wait().context("cannot reap child process")?;
            self.reaped = true;
            self.sink.emit(|| ProcessEvent::Reaped {
                success: status.success(),
            });
            Ok(status)
        }

        #[cfg(target_os = "macos")]
        fn only_leader_in_group(&self) -> bool {
            const PROC_PGRP_ONLY: u32 = 2; // <sys/proc_info.h>
            let mut members = [0 as libc::pid_t; 2];
            // SAFETY: The buffer holds two process IDs. The group ID is positive.
            let count = unsafe {
                libc::proc_listpids(
                    PROC_PGRP_ONLY,
                    self.group as u32,
                    members.as_mut_ptr().cast(),
                    std::mem::size_of_val(&members) as libc::c_int,
                )
            };
            count == std::mem::size_of::<libc::pid_t>() as libc::c_int && members[0] == self.group
        }

        fn terminate(&mut self) -> Result<()> {
            self.signal_group(|| ProcessEvent::TerminationRequested {})
        }

        fn signal_group(&mut self, event: impl FnOnce() -> ProcessEvent) -> Result<()> {
            if self.reaped || self.termination_requested {
                return Ok(());
            }
            // SAFETY: process_group(0) gives the child its own group with a positive
            // PID. We signal that group only while we own the unreaped child PID.
            let result = unsafe { libc::kill(-self.group, libc::SIGKILL) };
            if result < 0 {
                let error = io::Error::last_os_error();
                let empty = error.raw_os_error() == Some(libc::ESRCH);
                // macOS returns EPERM for a group with only an exited leader.
                // Keep the error if the group contains another member.
                #[cfg(target_os = "macos")]
                let empty = empty
                    || error.raw_os_error() == Some(libc::EPERM)
                        && self.exited()?
                        && self.only_leader_in_group();
                if !empty {
                    return Err(error).context("cannot terminate child process group");
                }
            }
            self.termination_requested = true;
            self.sink.emit(event);
            Ok(())
        }
    }

    impl<S: EventSink> Drop for ProcessGroup<'_, S> {
        fn drop(&mut self) {
            let _ = self.terminate();
            if !self.reaped {
                let _ = self.child.kill();
                let status = self.child.wait();
                if S::ENABLED
                    && let Ok(status) = status
                {
                    self.reaped = true;
                    self.sink.emit(|| ProcessEvent::Reaped {
                        success: status.success(),
                    });
                }
            }
            self.sink.emit(|| ProcessEvent::CleanupFinished {});
        }
    }

    struct Capture<R> {
        pipe: R,
        bytes: Vec<u8>,
        truncated: bool,
        eof: bool,
    }

    impl<R: Read + AsRawFd> Capture<R> {
        fn new(pipe: R) -> Result<Self> {
            let descriptor = pipe.as_raw_fd();
            // SAFETY: pipe owns this open descriptor. F_GETFL takes no extra argument.
            let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL) };
            if flags < 0 {
                return Err(io::Error::last_os_error()).context("cannot read child pipe flags");
            }
            // SAFETY: The descriptor is still open. F_SETFL takes a c_int and changes
            // the status flags of the parent read end, not the child's write end.
            if unsafe { libc::fcntl(descriptor, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
                return Err(io::Error::last_os_error())
                    .context("cannot set nonblocking child pipe");
            }
            Ok(Self {
                pipe,
                bytes: Vec::new(),
                truncated: false,
                eof: false,
            })
        }

        fn drain<S: EventSink>(
            &mut self,
            sink: &mut S,
            budget: &mut Option<&mut CaptureBudget<'_>>,
            closed: impl FnOnce() -> ProcessEvent,
        ) -> Result<()> {
            let mut buffer = [0_u8; 8192];
            // Limit work per pass so an endless writer cannot prevent timeout control.
            for _ in 0..32 {
                match self.pipe.read(&mut buffer) {
                    Ok(0) => {
                        if S::ENABLED && !self.eof {
                            sink.emit(closed);
                        }
                        self.eof = true;
                        return Ok(());
                    }
                    Ok(count) => {
                        let retained = if let Some(budget) = budget.as_deref_mut() {
                            let retained = count.min(*budget.remaining);
                            *budget.remaining -= retained;
                            budget.truncated |= retained != count;
                            retained
                        } else {
                            count.min(OUTPUT_LIMIT - self.bytes.len())
                        };
                        self.bytes.extend_from_slice(&buffer[..retained]);
                        self.truncated |= retained != count;
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error).context("cannot read child output"),
                }
            }
            Ok(())
        }

        fn finish(self, annotate_truncation: bool) -> (String, Option<bool>, Option<Vec<u8>>) {
            let (mut output, utf8, raw) = match String::from_utf8(self.bytes) {
                Ok(text) => (text, Some(true), None),
                Err(error) => {
                    let bytes = error.into_bytes();
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    (text, Some(false), Some(bytes))
                }
            };
            if self.truncated && annotate_truncation {
                output.push_str(TRUNCATION_NOTICE);
            }
            (output, utf8, raw)
        }
    }

    fn storage_cause(budget: Option<&StorageBudget>) -> Result<Option<String>> {
        let Some(budget) = budget else {
            return Ok(None);
        };
        match budget.check() {
            Ok(_) => Ok(None),
            Err(error) if error.is::<StorageLimitError>() => Ok(Some(error.to_string())),
            Err(error) => Err(error),
        }
    }

    pub(super) fn run(
        command: &mut Command,
        timeout: Duration,
        stdout_path: Option<&Path>,
        budget: Option<&StorageBudget>,
        sample_group_rss: bool,
    ) -> Result<ProcessOutput> {
        run_with_sink(
            command,
            timeout,
            stdout_path,
            budget,
            &mut NoTrace,
            sample_group_rss,
            None,
        )
    }

    pub(super) fn run_with_sink<S: EventSink>(
        command: &mut Command,
        timeout: Duration,
        stdout_path: Option<&Path>,
        budget: Option<&StorageBudget>,
        sink: &mut S,
        sample_group_rss: bool,
        mut capture: Option<&mut CaptureBudget<'_>>,
    ) -> Result<ProcessOutput> {
        let request_budget = REQUEST_CONTROL
            .with(|slot| slot.borrow().as_ref().map(|control| control.budget.clone()));
        let budget = budget.or(request_budget.as_ref());
        let start = Instant::now();
        if let Some(cause) = storage_cause(budget)? {
            sink.emit(|| ProcessEvent::PrecheckBlocked {});
            sink.emit(|| ProcessEvent::Returned {
                status: ProcessStatus::StorageLimit,
            });
            return Ok(ProcessOutput {
                status: ProcessStatus::StorageLimit,
                exit_code: None,
                termination: ProcessTermination::unknown(UnknownTermination::NotStarted),
                stdout: String::new(),
                stderr: format!("[compiler-lab: {cause}]\n"),
                stdout_utf8: None,
                stderr_utf8: None,
                stdout_raw: None,
                stderr_raw: None,
                peak_group_rss_bytes: None,
                elapsed_ms: start.elapsed().as_millis().min(u64::MAX as u128) as u64,
            });
        }
        sink.emit(|| ProcessEvent::PrecheckPassed {});
        let stdout_file = stdout_path
            .map(|path| match budget {
                Some(budget) => budget.create_stdout(path),
                None => File::create(path)
                    .with_context(|| format!("Create command output {}", path.display())),
            })
            .transpose()?;
        let capture_stdout = stdout_file.is_none();
        command
            .stdin(Stdio::null())
            .stdout(stdout_file.map(Stdio::from).unwrap_or_else(Stdio::piped))
            .stderr(Stdio::piped());
        command.process_group(0);
        check_request()?;
        let child = command.spawn().map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                MissingProgram {
                    command: format!("{command:?}"),
                }
                .into()
            } else {
                anyhow::Error::new(UnstartableProgram {
                    command: format!("{command:?}"),
                    cause: error.to_string(),
                })
            }
        })?;
        let group = child.id() as libc::pid_t;
        let rss = sample_group_rss.then(|| GroupRssSampler::start(group));
        let mut process = ProcessGroup {
            child,
            group,
            reaped: false,
            termination_requested: false,
            sink,
        };
        process.sink.emit(|| ProcessEvent::Spawned {});
        let mut stdout = if capture_stdout {
            Some(Capture::new(
                process
                    .child
                    .stdout
                    .take()
                    .context("child stdout is absent")?,
            )?)
        } else {
            None
        };
        let mut stderr = Capture::new(
            process
                .child
                .stderr
                .take()
                .context("child stderr is absent")?,
        )?;
        let mut timed_out = false;
        let mut storage_limit = None;
        let mut next_storage_check = Instant::now() + STORAGE_CHECK_INTERVAL;
        let exit = loop {
            check_request()?;
            if let Some(stdout) = &mut stdout {
                stdout.drain(process.sink, &mut capture, || ProcessEvent::StdoutClosed {})?;
            }
            stderr.drain(process.sink, &mut capture, || ProcessEvent::StderrClosed {})?;
            if budget.is_some() && Instant::now() >= next_storage_check {
                storage_limit = storage_cause(budget)?;
                if S::ENABLED && storage_limit.is_some() {
                    process.sink.emit(|| ProcessEvent::StorageObserved {});
                }
                next_storage_check = Instant::now() + STORAGE_CHECK_INTERVAL;
            }
            if storage_limit.is_none()
                && stdout.as_ref().is_none_or(|pipe| pipe.eof)
                && stderr.eof
                && process.exited()?
            {
                process.signal_group(|| ProcessEvent::GroupCleanupRequested {})?;
                break process.reap()?;
            }
            if storage_limit.is_some() || start.elapsed() >= timeout {
                timed_out = storage_limit.is_none();
                process.sink.emit(|| ProcessEvent::Stop {
                    cause: if timed_out {
                        StopCause::Timeout
                    } else {
                        StopCause::StorageLimit
                    },
                });
                process.terminate()?;
                let status = process.reap()?;
                // Drain bytes already in the pipes. Do not wait for detached pipe holders.
                if let Some(stdout) = &mut stdout {
                    stdout.drain(process.sink, &mut capture, || ProcessEvent::StdoutClosed {})?;
                }
                stderr.drain(process.sink, &mut capture, || ProcessEvent::StderrClosed {})?;
                break status;
            }
            std::thread::sleep(
                Duration::from_millis(5).min(timeout.saturating_sub(start.elapsed())),
            );
        };
        process.sink.emit(|| ProcessEvent::ExecutionFinished {});
        let final_storage = storage_cause(budget)?;
        process.sink.emit(|| ProcessEvent::FinalStorageChecked {
            exceeded: final_storage.is_some(),
        });
        if let Some(cause) = final_storage {
            storage_limit.get_or_insert(cause);
        }
        let annotate_truncation = capture.is_none();
        let (stdout, stdout_utf8, stdout_raw) = stdout.map_or_else(
            || (String::new(), None, None),
            |stdout| stdout.finish(annotate_truncation),
        );
        let (mut stderr, stderr_utf8, stderr_raw) = stderr.finish(annotate_truncation);
        if let Some(cause) = &storage_limit {
            if !stderr.is_empty() && !stderr.ends_with('\n') {
                stderr.push('\n');
            }
            stderr.push_str(&format!("[compiler-lab: {cause}]\n"));
        }
        let elapsed_ms = start.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let peak_group_rss_bytes = rss.and_then(GroupRssSampler::finish);
        let output = ProcessOutput {
            status: if storage_limit.is_some() {
                ProcessStatus::StorageLimit
            } else if timed_out {
                ProcessStatus::Timeout
            } else if exit.success() {
                ProcessStatus::Success
            } else {
                ProcessStatus::Failure
            },
            exit_code: exit.code(),
            termination: ProcessTermination::observed(exit),
            stdout,
            stderr,
            stdout_utf8,
            stderr_utf8,
            stdout_raw,
            stderr_raw,
            peak_group_rss_bytes,
            elapsed_ms,
        };
        process.sink.emit(|| ProcessEvent::ResultSelected {
            status: output.status.clone(),
        });
        drop(process);
        sink.emit(|| ProcessEvent::Returned {
            status: output.status.clone(),
        });
        Ok(output)
    }
}

#[cfg(test)]
mod termination_tests {
    use super::*;

    fn signal_record() -> serde_json::Value {
        serde_json::json!({
            "status": "failure",
            "exit_code": null,
            "termination": {
                "schema": 1,
                "state": {
                    "kind": "unix_signal",
                    "signal": 11,
                    "os": "macos",
                    "arch": "aarch64",
                    "core_dumped": false
                }
            },
            "stdout": "",
            "stderr": "",
            "elapsed_ms": 1
        })
    }

    #[test]
    fn legacy_display_text_cannot_supply_exact_output_bytes() {
        let mut record = signal_record();
        record["stdout"] = "\u{fffd}".into();
        record["stderr"] = "diagnostic".into();
        let process: ProcessOutput = serde_json::from_value(record).unwrap();
        assert!(!process.stdout_matches("\u{fffd}"));
        assert!(!process.stderr_matches("diagnostic"));
        let restored: ProcessOutput =
            serde_json::from_slice(&serde_json::to_vec(&process).unwrap()).unwrap();
        assert!(!restored.stdout_matches("\u{fffd}"));
        assert!(!restored.stderr_matches("diagnostic"));
    }

    #[test]
    fn crossed_or_incomplete_output_encoding_cannot_decode() {
        for stream in ["stdout", "stderr"] {
            for (utf8, raw) in [
                (Some(true), Some(serde_json::json!([255]))),
                (Some(false), None),
                (None, Some(serde_json::json!([255]))),
                (Some(false), Some(serde_json::json!([239, 191, 189]))),
                (Some(false), Some(serde_json::json!([]))),
            ] {
                let mut record = signal_record();
                if let Some(utf8) = utf8 {
                    record[format!("{stream}_utf8")] = utf8.into();
                }
                if let Some(raw) = raw {
                    record[format!("{stream}_raw")] = raw;
                }
                assert!(
                    serde_json::from_value::<ProcessOutput>(record.clone()).is_err(),
                    "{record}"
                );
            }
        }
    }

    #[test]
    fn historical_process_records_keep_absent_termination_explicit() {
        let mut legacy = signal_record();
        legacy.as_object_mut().unwrap().remove("termination");
        let process: ProcessOutput = serde_json::from_value(legacy).unwrap();
        assert_eq!(
            process.termination,
            ProcessTermination::unknown(UnknownTermination::Legacy)
        );
        assert_eq!(process.exit_code, None);
    }

    #[test]
    fn crossed_termination_records_and_versions_cannot_decode() {
        let mut wrong_schema = signal_record();
        wrong_schema["termination"]["schema"] = 2.into();
        let mut signal_with_code = signal_record();
        signal_with_code["exit_code"] = 11.into();
        let mut successful_signal = signal_record();
        successful_signal["status"] = "success".into();
        let mut crossed_exit = signal_record();
        crossed_exit["exit_code"] = 23.into();
        crossed_exit["termination"]["state"] = serde_json::json!({"kind": "exit", "code": 24});
        let mut failed_zero = signal_record();
        failed_zero["exit_code"] = 0.into();
        failed_zero["termination"]["state"] = serde_json::json!({"kind": "exit", "code": 0});
        let mut null_termination = signal_record();
        null_termination["termination"] = serde_json::Value::Null;
        let mut unknown_with_signal = signal_record();
        unknown_with_signal["termination"]["state"] =
            serde_json::json!({"kind": "unknown", "reason": "unavailable", "signal": 11});
        for record in [
            wrong_schema,
            signal_with_code,
            successful_signal,
            crossed_exit,
            failed_zero,
            null_termination,
            unknown_with_signal,
        ] {
            assert!(
                serde_json::from_value::<ProcessOutput>(record.clone()).is_err(),
                "{record}"
            );
        }
    }

    #[test]
    fn a_signal_needs_its_number_cohort_and_observed_core_flag() {
        for field in ["signal", "os", "arch", "core_dumped"] {
            let mut record = signal_record();
            record["termination"]["state"]
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(
                serde_json::from_value::<ProcessOutput>(record).is_err(),
                "{field}"
            );
        }
        for (field, invalid) in [
            ("signal", serde_json::json!(0)),
            ("signal", serde_json::json!(128)),
            ("os", serde_json::json!("")),
            ("arch", serde_json::json!("not an architecture")),
            ("core_dumped", serde_json::Value::Null),
        ] {
            let mut record = signal_record();
            record["termination"]["state"][field] = invalid;
            assert!(
                serde_json::from_value::<ProcessOutput>(record).is_err(),
                "{field}"
            );
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::storage::StorageLimits;

    #[test]
    fn distinct_unix_signals_preserve_real_child_termination() {
        for diagnostic in ["", "same diagnostic\n"] {
            let observations = [libc::SIGABRT, libc::SIGSEGV].map(|signal| {
                let mut command = Command::new("/bin/sh");
                command
                    .args([
                        "-c",
                        "ulimit -c 0 || exit 125; printf '%s' \"$1\" >&2; kill -s \"$2\" $$",
                        "signal-control",
                        diagnostic,
                    ])
                    .arg(signal.to_string());
                let process = run_command(&mut command, Duration::from_secs(5)).unwrap();
                assert_eq!(process.status, ProcessStatus::Failure);
                assert_eq!(process.exit_code, None);
                assert_eq!(process.stderr, diagnostic);
                let TerminationState::UnixSignal {
                    signal: observed,
                    os,
                    arch,
                    ..
                } = process.termination.state()
                else {
                    panic!("The child lacks its Unix signal observation");
                };
                assert_eq!(*observed, signal);
                assert_eq!(os, std::env::consts::OS);
                assert_eq!(arch, std::env::consts::ARCH);
                process
            });
            assert_ne!(observations[0].termination, observations[1].termination);
            let restored: ProcessOutput =
                serde_json::from_slice(&serde_json::to_vec(&observations[0]).unwrap()).unwrap();
            assert_eq!(restored, observations[0]);
        }
    }

    #[test]
    fn native_non_utf8_output_stays_distinct_from_valid_replacement_text() {
        let mut invalid = Command::new("/bin/sh");
        invalid.args(["-c", "printf '\\377'; printf '\\376' >&2"]);
        let invalid = run_command(&mut invalid, Duration::from_secs(5)).unwrap();
        assert_eq!(invalid.status, ProcessStatus::Success);
        assert_eq!(invalid.stdout, "\u{fffd}");
        assert_eq!(invalid.stderr, "\u{fffd}");
        assert_eq!(invalid.stdout_raw.as_deref(), Some(&[255][..]));
        assert_eq!(invalid.stderr_raw.as_deref(), Some(&[254][..]));
        assert!(!invalid.stdout_matches("\u{fffd}"));
        assert!(!invalid.stderr_matches("\u{fffd}"));
        let restored: ProcessOutput =
            serde_json::from_slice(&serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert_eq!(restored, invalid);
        assert!(!restored.stdout_matches("\u{fffd}"));
        assert!(!restored.stderr_matches("\u{fffd}"));

        let mut valid = Command::new("/bin/sh");
        valid.args([
            "-c",
            "printf '\\357\\277\\275'; printf '\\357\\277\\275' >&2",
        ]);
        let valid = run_command(&mut valid, Duration::from_secs(5)).unwrap();
        assert_eq!(valid.stdout, invalid.stdout);
        assert_eq!(valid.stderr, invalid.stderr);
        assert!(valid.stdout_matches("\u{fffd}"));
        assert!(valid.stderr_matches("\u{fffd}"));
        let restored: ProcessOutput =
            serde_json::from_slice(&serde_json::to_vec(&valid).unwrap()).unwrap();
        assert!(restored.stdout_matches("\u{fffd}"));
        assert!(restored.stderr_matches("\u{fffd}"));
    }

    #[test]
    fn non_utf8_raw_prefix_excludes_the_truncation_notice() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "printf '\\377'; dd if=/dev/zero bs=1048576 count=2 2>/dev/null; \
             printf '\\376' >&2; dd if=/dev/zero bs=1048576 count=2 >&2 2>/dev/null",
        ]);
        let output = run_command(&mut command, Duration::from_secs(10)).unwrap();
        assert_eq!(output.status, ProcessStatus::Success);
        for (text, raw, first) in [
            (&output.stdout, output.stdout_raw.as_ref().unwrap(), 255),
            (&output.stderr, output.stderr_raw.as_ref().unwrap(), 254),
        ] {
            assert!(text.ends_with(TRUNCATION_NOTICE));
            assert_eq!(raw.len(), OUTPUT_LIMIT);
            assert_eq!(raw[0], first);
            assert!(raw[1..].iter().all(|byte| *byte == 0));
        }
        let restored: ProcessOutput =
            serde_json::from_slice(&serde_json::to_vec(&output).unwrap()).unwrap();
        assert_eq!(restored, output);
    }

    #[test]
    fn exact_output_refuses_truncation_notices_but_accepts_the_capture_bound() {
        for size in [OUTPUT_LIMIT, OUTPUT_LIMIT + 1] {
            let mut command = Command::new("/bin/sh");
            command.args([
                "-c",
                "dd if=/dev/zero bs=\"$1\" count=1 2>/dev/null; \
                 dd if=/dev/zero bs=\"$1\" count=1 >&2 2>/dev/null",
                "capture-bound",
            ]);
            command.arg(size.to_string());
            let output = run_command(&mut command, Duration::from_secs(10)).unwrap();
            assert_eq!(output.status, ProcessStatus::Success);
            if size == OUTPUT_LIMIT {
                assert_eq!(output.stdout.len(), OUTPUT_LIMIT);
                assert_eq!(output.stderr.len(), OUTPUT_LIMIT);
                assert!(output.stdout_matches(&output.stdout));
                assert!(output.stderr_matches(&output.stderr));
            } else {
                assert!(output.stdout.ends_with(TRUNCATION_NOTICE));
                assert!(output.stderr.ends_with(TRUNCATION_NOTICE));
                assert!(!output.stdout_matches(&output.stdout));
                assert!(!output.stderr_matches(&output.stderr));
            }
            let restored: ProcessOutput =
                serde_json::from_slice(&serde_json::to_vec(&output).unwrap()).unwrap();
            assert_eq!(
                restored.stdout_matches(&restored.stdout),
                size == OUTPUT_LIMIT
            );
            assert_eq!(
                restored.stderr_matches(&restored.stderr),
                size == OUTPUT_LIMIT
            );
        }
    }

    #[test]
    fn trace_events_reject_unknown_fields_instead_of_discarding_evidence() {
        let source = r#"{
            "schema": 1,
            "stdout_captured": false,
            "budget_enabled": true,
            "events": [
                {"event": "precheck_blocked", "unexpected": true},
                {"event": "returned", "status": "storage_limit"}
            ]
        }"#;
        assert!(serde_json::from_str::<ProcessTrace>(source).is_err());
    }

    #[test]
    fn trace_orders_completion_and_cleanup_for_captured_and_redirected_stdout() {
        for redirected in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("stdout");
            let mut command = Command::new("/bin/sh");
            command
                .arg("-c")
                .arg("printf output; printf diagnostic >&2; exit 7");
            let (result, trace) = run_command_traced(
                &mut command,
                Duration::from_secs(5),
                redirected.then_some(path.as_path()),
                None,
            );
            let output = result.unwrap();
            assert_eq!(output.status, ProcessStatus::Failure);
            assert_eq!(output.exit_code, Some(7));
            assert_eq!(trace.stdout_captured, !redirected);
            let events = &trace.events;
            assert!(matches!(events[0], ProcessEvent::PrecheckPassed {}));
            assert!(matches!(events[1], ProcessEvent::Spawned {}));
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(event, ProcessEvent::StdoutClosed {}))
                    .count(),
                usize::from(!redirected),
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(event, ProcessEvent::StderrClosed {}))
                    .count(),
                1,
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(event, ProcessEvent::Reaped { success: false }))
                    .count(),
                1,
            );
            assert!(matches!(
                &events[events.len() - 7..],
                [
                    ProcessEvent::GroupCleanupRequested {},
                    ProcessEvent::Reaped { success: false },
                    ProcessEvent::ExecutionFinished {},
                    ProcessEvent::FinalStorageChecked { exceeded: false },
                    ProcessEvent::ResultSelected {
                        status: ProcessStatus::Failure
                    },
                    ProcessEvent::CleanupFinished {},
                    ProcessEvent::Returned {
                        status: ProcessStatus::Failure
                    },
                ]
            ));
            if redirected {
                assert_eq!(std::fs::read_to_string(&path).unwrap(), "output");
                assert!(output.stdout.is_empty());
            } else {
                assert_eq!(output.stdout, "output");
            }
            assert_eq!(output.stderr, "diagnostic");
        }
    }

    #[test]
    fn spawn_error_retains_only_observed_precheck() {
        let directory = tempfile::tempdir().unwrap();
        let mut command = Command::new(directory.path().join("absent"));
        let (result, trace) = run_command_traced(&mut command, Duration::from_secs(1), None, None);
        assert!(result.is_err());
        assert!(matches!(
            trace.events.as_slice(),
            [ProcessEvent::PrecheckPassed {}]
        ));
    }

    #[test]
    fn both_pipes_drain_after_the_capture_limit() {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg(
            "dd if=/dev/zero bs=1048576 count=2 2>/dev/null; dd if=/dev/zero bs=1048576 count=2 1>&2 2>/dev/null",
        );
        let output = run_command(&mut command, Duration::from_secs(10)).unwrap();
        assert_eq!(output.status, ProcessStatus::Success);
        for text in [&output.stdout, &output.stderr] {
            assert!(text.len() <= OUTPUT_LIMIT + TRUNCATION_NOTICE.len());
            assert!(text.ends_with(TRUNCATION_NOTICE));
        }
    }

    #[test]
    fn exited_parent_cannot_leave_a_pipe_open_forever() {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg("sleep 30 & exit 0");
        let (result, trace) =
            run_command_traced(&mut command, Duration::from_millis(50), None, None);
        let output = result.unwrap();
        assert_eq!(output.status, ProcessStatus::Timeout);
        assert_eq!(
            trace
                .events
                .iter()
                .filter(|event| matches!(event, ProcessEvent::TerminationRequested {}))
                .count(),
            1,
        );
        assert_eq!(
            trace
                .events
                .iter()
                .filter(|event| matches!(event, ProcessEvent::Reaped { .. }))
                .count(),
            1,
        );
        let stop = trace
            .events
            .iter()
            .position(|event| {
                matches!(
                    event,
                    ProcessEvent::Stop {
                        cause: StopCause::Timeout
                    }
                )
            })
            .unwrap();
        assert!(matches!(
            trace.events[stop + 1],
            ProcessEvent::TerminationRequested {}
        ));
        assert!(matches!(
            trace.events[stop + 2],
            ProcessEvent::Reaped { .. }
        ));
        assert!(matches!(
            &trace.events[trace.events.len() - 3..],
            [
                ProcessEvent::ResultSelected {
                    status: ProcessStatus::Timeout
                },
                ProcessEvent::CleanupFinished {},
                ProcessEvent::Returned {
                    status: ProcessStatus::Timeout
                },
            ]
        ));
    }

    #[test]
    fn storage_precheck_prevents_spawn_and_preserves_output_files() {
        let directory = tempfile::tempdir().unwrap();
        let evidence = directory.path().join("evidence");
        std::fs::write(&evidence, "retain").unwrap();
        let budget = StorageBudget::new(
            directory.path(),
            StorageLimits {
                max_bytes: 1,
                min_free_bytes: 0,
            },
        )
        .unwrap();
        let marker = directory.path().join("spawned");
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg("touch \"$1\"").arg("sh").arg(&marker);
        let output =
            run_command_with_budget(&mut command, Duration::from_secs(1), &budget).unwrap();
        assert_eq!(output.status, ProcessStatus::StorageLimit);
        assert_eq!(output.exit_code, None);
        assert!(!marker.exists());
        let (output, trace) = run_command_traced(
            &mut command,
            Duration::from_secs(1),
            Some(&evidence),
            Some(&budget),
        );
        let output = output.unwrap();
        assert!(matches!(
            trace.events.as_slice(),
            [
                ProcessEvent::PrecheckBlocked {},
                ProcessEvent::Returned {
                    status: ProcessStatus::StorageLimit
                },
            ]
        ));
        assert_eq!(output.status, ProcessStatus::StorageLimit);
        assert_eq!(std::fs::read_to_string(evidence).unwrap(), "retain");
        assert!(!marker.exists());
    }

    #[test]
    fn free_space_precheck_needs_no_full_disk() {
        let directory = tempfile::tempdir().unwrap();
        let budget = StorageBudget::new(
            directory.path(),
            StorageLimits {
                max_bytes: 1024,
                min_free_bytes: u64::MAX,
            },
        )
        .unwrap();
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg("exit 0");
        let output =
            run_command_with_budget(&mut command, Duration::from_secs(1), &budget).unwrap();
        assert_eq!(output.status, ProcessStatus::StorageLimit);
        assert_eq!(output.exit_code, None);
        assert!(output.stderr.contains(&u64::MAX.to_string()));
    }

    #[test]
    fn exit_checks_storage_even_before_the_first_poll() {
        let directory = tempfile::tempdir().unwrap();
        let budget = StorageBudget::new(
            directory.path(),
            StorageLimits {
                max_bytes: 3,
                min_free_bytes: 0,
            },
        )
        .unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg("printf '\\377' >&2; printf abcd > \"$1\"; printf retained; exit 0")
            .arg("sh")
            .arg(directory.path().join("large"));
        let output =
            run_command_with_budget(&mut command, Duration::from_secs(5), &budget).unwrap();
        assert_eq!(output.status, ProcessStatus::StorageLimit);
        assert_eq!(output.exit_code, Some(0));
        assert_eq!(output.stdout, "retained");
        assert_eq!(output.stderr_raw.as_deref(), Some(&[255][..]));
        assert!(output.stderr.starts_with("\u{fffd}\n[compiler-lab: "));
        assert!(!output.stderr_matches(&output.stderr));
        let restored: ProcessOutput =
            serde_json::from_slice(&serde_json::to_vec(&output).unwrap()).unwrap();
        assert_eq!(restored, output);
    }

    #[test]
    fn budgeted_stdout_streams_beyond_the_capture_limit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stdout");
        let budget = StorageBudget::new(
            directory.path(),
            StorageLimits {
                max_bytes: 2 * OUTPUT_LIMIT as u64,
                min_free_bytes: 0,
            },
        )
        .unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg("dd if=/dev/zero bs=1048576 count=2 2>/dev/null; printf diagnostic >&2");
        let output =
            run_command_to_file_with_budget(&mut command, Duration::from_secs(10), &path, &budget)
                .unwrap();
        assert_eq!(output.status, ProcessStatus::Success);
        assert!(output.stdout.is_empty());
        assert!(!output.stdout_matches(""));
        assert!(output.stderr_matches("diagnostic"));
        assert_eq!(output.stderr, "diagnostic");
        assert_eq!(
            std::fs::metadata(path).unwrap().len(),
            2 * OUTPUT_LIMIT as u64
        );
    }

    #[test]
    fn streamed_stdout_counts_toward_the_budget() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stdout");
        let budget = StorageBudget::new(
            directory.path(),
            StorageLimits {
                max_bytes: 1024,
                min_free_bytes: 0,
            },
        )
        .unwrap();
        let mut command = Command::new("/bin/sh");
        // The budget can stop the child as soon as stdout exceeds its limit.
        command
            .arg("-c")
            .arg("printf diagnostic >&2; dd if=/dev/zero bs=2048 count=1 2>/dev/null; sleep 30");
        let output =
            run_command_to_file_with_budget(&mut command, Duration::from_secs(10), &path, &budget)
                .unwrap();
        assert_eq!(output.status, ProcessStatus::StorageLimit);
        assert!(output.stdout.is_empty());
        assert!(output.stderr.starts_with("diagnostic"));
        assert_eq!(std::fs::metadata(path).unwrap().len(), 2048);
    }
}
