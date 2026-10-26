#![cfg(unix)]

use compiler_lab::process::{ProcessStatus, run_command, run_command_with_budget};
use compiler_lab::storage::{StorageBudget, StorageLimits};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn descendant_command(mode: &str, large: &Path, marker: &Path) -> Command {
    // A native sleep and marker share one process. Shell cancellation cannot emit the marker.
    let mut command = Command::new(env!("CARGO_BIN_EXE_compiler-lab"));
    command
        .arg("__lifecycle-probe")
        .arg("--mode")
        .arg(mode)
        .arg("--large")
        .arg(large)
        .arg("--marker")
        .arg(marker);
    command
}

#[test]
fn timeout_kills_descendants_with_open_pipes() {
    let directory = tempfile::tempdir().unwrap();
    let marker = directory.path().join("escaped");
    let mut command = descendant_command(
        "timeout-descendants",
        &directory.path().join("large"),
        &marker,
    );
    let start = Instant::now();
    let output = run_command(&mut command, Duration::from_millis(50)).unwrap();
    assert_eq!(output.status, ProcessStatus::Timeout);
    assert!(start.elapsed() < Duration::from_secs(3));
    std::thread::sleep(Duration::from_millis(1200));
    assert!(!marker.exists());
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
    let mut command = descendant_command("storage-stop", &directory.path().join("large"), &marker);
    let start = Instant::now();
    let output = run_command_with_budget(&mut command, Duration::from_secs(10), &budget).unwrap();
    assert_eq!(output.status, ProcessStatus::StorageLimit);
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(output.stdout, "retained");
    assert!(output.stderr.starts_with("diagnostic"));
    assert!(output.stderr.contains("2048"));
    assert!(output.stderr.contains("1024"));
    std::thread::sleep(Duration::from_millis(1200));
    assert!(!marker.exists());
}
