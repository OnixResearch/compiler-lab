use super::{Session, Toolchain, hash_file, process_passed};
use crate::process::ProcessOutput;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DaemonKind {
    RaJit,
    Rustd,
}

impl DaemonKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::RaJit => "ra-jit",
            Self::Rustd => "rustd",
        }
    }
    fn prefix(self) -> &'static str {
        match self {
            Self::RaJit => "RA_JIT",
            Self::Rustd => "RUSTD",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct IsolatedDaemon {
    pub kind: DaemonKind,
    pub root: PathBuf,
    pub home: PathBuf,
    tools: PathBuf,
    identities: Vec<(PathBuf, String)>,
}

impl IsolatedDaemon {
    pub fn create(session: &mut Session, kind: DaemonKind, tools: &Path) -> Result<Self> {
        let tools = tools.canonicalize().map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                anyhow::anyhow!("The daemon tool directory is absent at {}", tools.display())
            } else {
                anyhow::Error::new(error).context(format!(
                    "The daemon tool directory is unreadable at {}",
                    tools.display()
                ))
            }
        })?;
        let mut names = vec![
            format!("cargo-{}", kind.name()),
            kind.name().to_owned(),
            format!("{}-rustc", kind.name()),
        ];
        if kind == DaemonKind::Rustd {
            names.push("rustd-rustc-first".into());
        }
        let mut identities = Vec::new();
        for name in names {
            let path = tools.join(&name);
            ensure!(
                path.is_file(),
                "The daemon tool {} is absent at {}",
                name,
                path.display()
            );
            identities.push((path.clone(), hash_file(&path)?));
        }
        let root = session.root.join(match kind {
            DaemonKind::RaJit => "dj",
            DaemonKind::Rustd => "dd",
        });
        ensure!(!root.exists(), "Daemon state must start empty");
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let home = root.join("h");
        // Worker sockets add 30 bytes below this directory.
        ensure!(
            home.as_os_str().len() + 35 < 104,
            "Daemon socket path is too long. Select a shorter output path"
        );
        for dir in ["h", "cache", "cargo", "home", "tmp"] {
            private_directory(&root.join(dir))?;
        }
        let daemon = Self {
            kind,
            root,
            home,
            tools,
            identities,
        };
        session.write(&format!("{}-isolation.json", kind.name()), &daemon)?;
        session.check_storage()?;
        Ok(daemon)
    }

    pub fn command(&self, toolchain: &Toolchain, workspace: &Path) -> Result<Command> {
        ensure!(
            toolchain
                .version
                .lines()
                .any(|line| line.starts_with(&format!("rustc {} ", crate::PINNED_RUST))),
            "Daemon protocol needs the pinned Rust release"
        );
        let mut command = Command::new(&toolchain.cargo);
        command.env_clear();
        for name in [
            "PATH",
            "RUSTUP_HOME",
            "LD_LIBRARY_PATH",
            "DYLD_LIBRARY_PATH",
            "SDKROOT",
            "DEVELOPER_DIR",
            "SYSTEMROOT",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        if std::env::var_os("RUSTUP_HOME").is_none()
            && let Some(home) = std::env::var_os("HOME")
        {
            command.env("RUSTUP_HOME", PathBuf::from(home).join(".rustup"));
        }
        let mut paths = vec![self.tools.clone()];
        if let Some(parent) = toolchain.rustc.parent() {
            paths.push(parent.to_owned());
        }
        if let Some(path) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&path));
        }
        command.env("PATH", std::env::join_paths(paths)?);
        command
            .current_dir(workspace)
            .arg(self.kind.name())
            .env("HOME", self.root.join("home"))
            .env("CARGO_HOME", self.root.join("cargo"))
            .env("TMPDIR", self.root.join("tmp"))
            .env("XDG_CACHE_HOME", self.root.join("cache"))
            .env("XDG_RUNTIME_DIR", &self.home)
            .env("RUSTUP_TOOLCHAIN", crate::PINNED_RUST)
            .env("RUSTC", &toolchain.rustc)
            .env("RUSTC_WRAPPER", "")
            .env("RUSTC_WORKSPACE_WRAPPER", "")
            .env("CARGO_TARGET_DIR", workspace.join("target"))
            .env("CARGO_INCREMENTAL", "0")
            .env("CARGO_TERM_COLOR", "never")
            .env(format!("{}_HOME", self.kind.prefix()), &self.home)
            .env(
                format!("{}_CACHE", self.kind.prefix()),
                self.root.join("cache"),
            )
            .env(format!("{}_CACHE_MAX", self.kind.prefix()), "64M")
            .env(format!("{}_IDLE_SECS", self.kind.prefix()), "60")
            .env(format!("{}_BACKEND", self.kind.prefix()), "cranelift")
            .env(format!("{}_OPT", self.kind.prefix()), "0");
        Ok(command)
    }

    pub fn status(
        &self,
        session: &mut Session,
        toolchain: &Toolchain,
        workspace: &Path,
        label: &str,
    ) -> Result<ProcessOutput> {
        self.verify_private_state()?;
        session.run(label, self.command(toolchain, workspace)?.arg("status"))
    }

    pub fn verify_private_state(&self) -> Result<()> {
        verify_directory(&self.home)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
            let metadata = fs::symlink_metadata(self.home.join("daemon.sock"))?;
            ensure!(
                metadata.file_type().is_socket(),
                "Daemon endpoint is not a socket"
            );
            ensure!(
                metadata.uid() == unsafe { libc::geteuid() },
                "Daemon socket has another owner"
            );
            ensure!(
                metadata.permissions().mode() & 0o777 == 0o600,
                "Daemon socket is not private"
            );
        }
        Ok(())
    }

    pub(crate) fn epoch(&self, session: &Session) -> Result<String> {
        self.verify_private_state()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let metadata = fs::symlink_metadata(self.home.join("daemon.sock"))?;
            let value = serde_json::json!({
                "socket": self.home.join("daemon.sock"), "device": metadata.dev(),
                "inode": metadata.ino(), "ctime": metadata.ctime(), "ctime_ns": metadata.ctime_nsec(),
                "mtime": metadata.mtime(), "mtime_ns": metadata.mtime_nsec(), "uid": metadata.uid(),
            });
            let bytes = serde_json::to_vec_pretty(&value)?;
            let epoch = blake3::hash(&bytes).to_hex().to_string();
            let directory = session.root.join("daemon-epochs");
            fs::create_dir_all(&directory)?;
            fs::write(directory.join(format!("{epoch}.json")), bytes)?;
            Ok(epoch)
        }
        #[cfg(not(unix))]
        anyhow::bail!("Daemon epochs need Unix socket metadata")
    }

    pub fn finish(
        &self,
        session: &mut Session,
        toolchain: &Toolchain,
        workspace: &Path,
    ) -> Result<bool> {
        let passed = self.stop(session, toolchain, workspace, "shutdown")?;
        // Keep all private state when shutdown lacks proof.
        if passed {
            crate::storage::remove_owned_tree(&session.root, &self.root)?;
        }
        Ok(passed)
    }

    pub(crate) fn stop(
        &self,
        session: &mut Session,
        toolchain: &Toolchain,
        workspace: &Path,
        label: &str,
    ) -> Result<bool> {
        if let Err(error) = self.verify_private_state() {
            session.write(
                &format!("{}-{label}.json", self.kind.name()),
                &serde_json::json!({
                    "passed": false, "stop_sent": false, "isolation_error": format!("{error:#}"),
                }),
            )?;
            return Ok(false);
        }
        let before = self.status(
            session,
            toolchain,
            workspace,
            &format!("{}-{label}-status", self.kind.name()),
        );
        let stop = session.run(
            &format!("{}-{label}-stop", self.kind.name()),
            self.command(toolchain, workspace)?.arg("stop"),
        );
        let started = Instant::now();
        while self.home.join("daemon.sock").exists() && started.elapsed() < session.timeout {
            std::thread::sleep(Duration::from_millis(25));
        }
        let stopped = !self.home.join("daemon.sock").exists();
        let archive = session
            .root
            .join(format!("{}-{label}-evidence", self.kind.name()));
        fs::create_dir_all(&archive)?;
        archive_files(&self.home, &archive)?;
        session.check_storage()?;
        let passed = before.as_ref().is_ok_and(process_passed)
            && stop.as_ref().is_ok_and(process_passed)
            && stopped;
        session.write(
            &format!("{}-{label}.json", self.kind.name()),
            &serde_json::json!({
                "status_error": before.as_ref().err().map(|e| format!("{e:#}")),
                "stop_error": stop.as_ref().err().map(|e| format!("{e:#}")),
                "socket_removed": stopped, "passed": passed,
            }),
        )?;
        Ok(passed)
    }
}

pub fn compiler_proof(output: &ProcessOutput, kind: DaemonKind) -> bool {
    let marker = format!("`dev` profile [{}] target(s) in ", kind.name());
    process_passed(output)
        && output
            .stdout
            .lines()
            .chain(output.stderr.lines())
            .any(|line| {
                line.trim_start()
                    .strip_prefix("Finished ")
                    .is_some_and(|tail| tail.starts_with(&marker))
            })
}

fn private_directory(path: &Path) -> Result<()> {
    fs::create_dir(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    verify_directory(path)
}

fn verify_directory(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "Daemon home is not an owned directory"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() }
                && metadata.permissions().mode() & 0o777 == 0o700,
            "Daemon home is not private"
        );
    }
    Ok(())
}

fn archive_files(source: &Path, destination: &Path) -> Result<()> {
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = destination.join(entry.file_name());
        if kind.is_dir() {
            fs::create_dir_all(&target)?;
            archive_files(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::ProcessStatus;

    #[test]
    fn cargo_success_does_not_prove_daemon_compilation() {
        let mut output = ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: ProcessStatus::Success,
            exit_code: Some(0),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: String::new(),
            stderr: "Finished `dev` profile [unoptimized + debuginfo] target(s) in 1s".into(),
            elapsed_ms: 1,
        };
        assert!(!compiler_proof(&output, DaemonKind::Rustd));
        output.stderr = "    Finished `dev` profile [rustd] target(s) in 1s".into();
        assert!(compiler_proof(&output, DaemonKind::Rustd));
        assert!(!compiler_proof(&output, DaemonKind::RaJit));
        output.status = ProcessStatus::Failure;
        assert!(!compiler_proof(&output, DaemonKind::Rustd));
    }

    #[cfg(unix)]
    #[test]
    fn private_home_rejects_shared_permissions_and_links() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        private_directory(&home).unwrap();
        fs::set_permissions(&home, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(verify_directory(&home).is_err());
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        let link = temp.path().join("link");
        symlink(&home, &link).unwrap();
        assert!(verify_directory(&link).is_err());
    }
}
