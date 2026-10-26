use anyhow::{Context, Result};
use clap::{Args, ValueEnum};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

#[derive(Args)]
pub struct Options {
    #[arg(long, value_enum)]
    mode: Mode,
    #[arg(long)]
    large: PathBuf,
    #[arg(long)]
    marker: PathBuf,
}

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Mode {
    NormalExit,
    NonzeroExit,
    RedirectedStdout,
    ExitedParentOpenPipes,
    TimeoutDescendants,
    StoragePrecheck,
    StorageStop,
    LateStorage,
    StreamedStorage,
    StorageOverTimeout,
    HoldPipes,
    DelayedMarker,
}

impl Mode {
    fn argument(self) -> &'static str {
        match self {
            Self::NormalExit => "normal-exit",
            Self::NonzeroExit => "nonzero-exit",
            Self::RedirectedStdout => "redirected-stdout",
            Self::ExitedParentOpenPipes => "exited-parent-open-pipes",
            Self::TimeoutDescendants => "timeout-descendants",
            Self::StoragePrecheck => "storage-precheck",
            Self::StorageStop => "storage-stop",
            Self::LateStorage => "late-storage",
            Self::StreamedStorage => "streamed-storage",
            Self::StorageOverTimeout => "storage-over-timeout",
            Self::HoldPipes => "hold-pipes",
            Self::DelayedMarker => "delayed-marker",
        }
    }
}

pub(super) fn command(mode: Mode, large: &Path, marker: &Path) -> Result<Command> {
    let executable = std::env::current_exe().context("Locate the lifecycle probe executable")?;
    let mut command = Command::new(executable);
    command
        .arg("__lifecycle-probe")
        .arg("--mode")
        .arg(mode.argument())
        .arg("--large")
        .arg(large)
        .arg("--marker")
        .arg(marker);
    Ok(command)
}

fn descendant(options: &Options, mode: Mode) -> Result<Child> {
    // Inherit the process group and both pipes from the direct child.
    command(mode, &options.large, &options.marker)?
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .context("Spawn the lifecycle probe descendant")
}

fn output(stdout: &[u8], stderr: &[u8]) -> Result<()> {
    // Emit diagnostics before redirected stdout can exceed a storage budget.
    let mut err = io::stderr().lock();
    err.write_all(stderr)?;
    err.flush()?;
    let mut out = io::stdout().lock();
    out.write_all(stdout)?;
    out.flush()?;
    Ok(())
}

pub fn run(options: Options) -> Result<bool> {
    match options.mode {
        Mode::NormalExit => output(b"retained", b"diagnostic")?,
        Mode::NonzeroExit => {
            output(b"", b"failed")?;
            std::process::exit(7);
        }
        Mode::RedirectedStdout => output(b"streamed", b"diagnostic")?,
        Mode::ExitedParentOpenPipes => {
            // Drop does not wait. The descendant retains the inherited pipes.
            drop(descendant(&options, Mode::HoldPipes)?);
        }
        Mode::TimeoutDescendants => {
            let mut child = descendant(&options, Mode::DelayedMarker)?;
            child
                .wait()
                .context("Wait for the lifecycle probe descendant")?;
        }
        Mode::StoragePrecheck => fs::write(&options.marker, b"spawned")?,
        Mode::StorageStop => {
            let mut child = descendant(&options, Mode::DelayedMarker)?;
            output(b"retained", b"diagnostic")?;
            fs::write(&options.large, [0_u8; 2048])?;
            child
                .wait()
                .context("Wait for the lifecycle probe descendant")?;
        }
        Mode::LateStorage => {
            fs::write(&options.large, b"abcd")?;
            output(b"retained", b"")?;
        }
        Mode::StreamedStorage => {
            output(&[0_u8; 2048], b"diagnostic")?;
            std::thread::sleep(Duration::from_secs(30));
        }
        Mode::StorageOverTimeout => {
            fs::write(&options.large, b"abcd")?;
            std::thread::sleep(Duration::from_secs(30));
        }
        Mode::HoldPipes => std::thread::sleep(Duration::from_secs(30)),
        Mode::DelayedMarker => {
            std::thread::sleep(Duration::from_secs(1));
            fs::write(&options.marker, b"escaped")?;
        }
    }
    Ok(true)
}
