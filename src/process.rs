use crate::storage::{StorageBudget, StorageLimitError};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessOutput {
    pub status: ProcessStatus,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub elapsed_ms: u64,
}

pub fn run_command(command: &mut Command, timeout: Duration) -> Result<ProcessOutput> {
    #[cfg(unix)]
    {
        unix::run(command, timeout, None, None)
    }
    #[cfg(not(unix))]
    {
        let _ = (command, timeout);
        anyhow::bail!("bounded process execution needs Unix process groups")
    }
}

/// Stream stdout to a file without the pipe capture limit.
pub fn run_command_to_file(
    command: &mut Command,
    timeout: Duration,
    stdout: &Path,
) -> Result<ProcessOutput> {
    #[cfg(unix)]
    {
        unix::run(command, timeout, Some(stdout), None)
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
        unix::run(command, timeout, None, Some(budget))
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
        unix::run(command, timeout, Some(stdout), Some(budget))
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

    struct ProcessGroup {
        child: Child,
        group: libc::pid_t,
        reaped: bool,
        termination_requested: bool,
    }

    impl ProcessGroup {
        fn terminate(&mut self) -> Result<()> {
            // A second signal can target a reused group ID.
            if self.termination_requested {
                return Ok(());
            }
            // The child starts a new group before exec. Kill descendants as well.
            let result = unsafe { libc::kill(-self.group, libc::SIGKILL) };
            if result < 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::ESRCH) {
                    return Err(error).context("cannot terminate child process group");
                }
            }
            self.termination_requested = true;
            Ok(())
        }
    }

    impl Drop for ProcessGroup {
        fn drop(&mut self) {
            let _ = self.terminate();
            if !self.reaped {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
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
            let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL) };
            if flags < 0
                || unsafe { libc::fcntl(descriptor, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
            {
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

        fn drain(&mut self) -> Result<()> {
            let mut buffer = [0_u8; 8192];
            // Limit work per pass so an endless writer cannot prevent timeout control.
            for _ in 0..32 {
                match self.pipe.read(&mut buffer) {
                    Ok(0) => {
                        self.eof = true;
                        break;
                    }
                    Ok(count) => {
                        let retained = count.min(OUTPUT_LIMIT - self.bytes.len());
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

        fn finish(self) -> String {
            let mut output = String::from_utf8_lossy(&self.bytes).into_owned();
            if self.truncated {
                output.push_str(TRUNCATION_NOTICE);
            }
            output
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
    ) -> Result<ProcessOutput> {
        let start = Instant::now();
        if let Some(cause) = storage_cause(budget)? {
            return Ok(ProcessOutput {
                status: ProcessStatus::StorageLimit,
                exit_code: None,
                stdout: String::new(),
                stderr: format!("[compiler-lab: {cause}]\n"),
                elapsed_ms: start.elapsed().as_millis().min(u64::MAX as u128) as u64,
            });
        }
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
        let child = command
            .spawn()
            .with_context(|| format!("cannot start command {command:?}"))?;
        let group = child.id() as libc::pid_t;
        let mut process = ProcessGroup {
            child,
            group,
            reaped: false,
            termination_requested: false,
        };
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
        let mut exit = None;
        let mut timed_out = false;
        let mut storage_limit = None;
        let mut next_storage_check = Instant::now() + STORAGE_CHECK_INTERVAL;
        loop {
            if let Some(stdout) = &mut stdout {
                stdout.drain()?;
            }
            stderr.drain()?;
            if exit.is_none() {
                exit = process
                    .child
                    .try_wait()
                    .context("cannot wait for child process")?;
                process.reaped = exit.is_some();
            }
            if budget.is_some() && Instant::now() >= next_storage_check {
                storage_limit = storage_cause(budget)?;
                next_storage_check = Instant::now() + STORAGE_CHECK_INTERVAL;
            }
            if storage_limit.is_none()
                && exit.is_some()
                && stdout.as_ref().is_none_or(|pipe| pipe.eof)
                && stderr.eof
            {
                break;
            }
            if storage_limit.is_some() || start.elapsed() >= timeout {
                timed_out = storage_limit.is_none();
                process.terminate()?;
                if exit.is_none() {
                    exit = Some(
                        process
                            .child
                            .wait()
                            .context("cannot reap stopped process")?,
                    );
                    process.reaped = true;
                }
                // Drain bytes already in the pipes. Do not wait for detached pipe holders.
                if let Some(stdout) = &mut stdout {
                    stdout.drain()?;
                }
                stderr.drain()?;
                break;
            }
            std::thread::sleep(
                Duration::from_millis(5).min(timeout.saturating_sub(start.elapsed())),
            );
        }
        if let Some(cause) = storage_cause(budget)? {
            storage_limit.get_or_insert(cause);
            process.terminate()?;
        }
        let exit = exit.context("child exit status is absent")?;
        let mut stderr = stderr.finish();
        if let Some(cause) = &storage_limit {
            if !stderr.is_empty() && !stderr.ends_with('\n') {
                stderr.push('\n');
            }
            stderr.push_str(&format!("[compiler-lab: {cause}]\n"));
        }
        Ok(ProcessOutput {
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
            stdout: stdout.map_or_else(String::new, Capture::finish),
            stderr,
            elapsed_ms: start.elapsed().as_millis().min(u64::MAX as u128) as u64,
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::storage::StorageLimits;
    use std::time::Instant;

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
    fn timeout_kills_descendants_with_open_pipes() {
        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("escaped");
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg("(sleep 1; printf escaped > \"$1\") & wait")
            .arg("sh")
            .arg(&marker);
        let start = Instant::now();
        let output = run_command(&mut command, Duration::from_millis(50)).unwrap();
        assert_eq!(output.status, ProcessStatus::Timeout);
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(1200));
        assert!(!marker.exists());
    }

    #[test]
    fn exited_parent_cannot_leave_a_pipe_open_forever() {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg("sleep 30 & exit 0");
        let output = run_command(&mut command, Duration::from_millis(50)).unwrap();
        assert_eq!(output.status, ProcessStatus::Timeout);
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
        let output = run_command_to_file_with_budget(
            &mut command,
            Duration::from_secs(1),
            &evidence,
            &budget,
        )
        .unwrap();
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
    fn storage_breach_kills_descendants_and_retains_diagnostics() {
        let directory = tempfile::tempdir().unwrap();
        let markers = tempfile::tempdir().unwrap();
        let marker = markers.path().join("escaped");
        let budget = StorageBudget::new(
            directory.path(),
            StorageLimits {
                max_bytes: 1024,
                min_free_bytes: 0,
            },
        )
        .unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(
                "(sleep 1; printf escaped > \"$2\") & printf child-started; dd if=/dev/zero of=\"$1\" bs=2048 count=1 2>/dev/null; printf diagnostic >&2; wait",
            )
            .arg("sh")
            .arg(directory.path().join("large"))
            .arg(&marker);
        let start = Instant::now();
        let output =
            run_command_with_budget(&mut command, Duration::from_secs(10), &budget).unwrap();
        assert_eq!(output.status, ProcessStatus::StorageLimit);
        assert!(start.elapsed() < Duration::from_secs(3));
        assert!(output.stdout.contains("child-started"));
        assert!(output.stderr.starts_with("diagnostic"));
        assert!(output.stderr.contains("2048"));
        assert!(output.stderr.contains("1024"));
        std::thread::sleep(Duration::from_millis(1200));
        assert!(!marker.exists());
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
            .arg("printf abcd > \"$1\"; printf retained; exit 0")
            .arg("sh")
            .arg(directory.path().join("large"));
        let output =
            run_command_with_budget(&mut command, Duration::from_secs(5), &budget).unwrap();
        assert_eq!(output.status, ProcessStatus::StorageLimit);
        assert_eq!(output.exit_code, Some(0));
        assert_eq!(output.stdout, "retained");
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
        command
            .arg("-c")
            .arg("dd if=/dev/zero bs=2048 count=1 2>/dev/null; printf diagnostic >&2; sleep 30");
        let output =
            run_command_to_file_with_budget(&mut command, Duration::from_secs(10), &path, &budget)
                .unwrap();
        assert_eq!(output.status, ProcessStatus::StorageLimit);
        assert!(output.stdout.is_empty());
        assert!(output.stderr.starts_with("diagnostic"));
        assert_eq!(std::fs::metadata(path).unwrap().len(), 2048);
    }
}
