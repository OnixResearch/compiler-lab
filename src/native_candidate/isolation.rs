use super::Isolation;
use crate::dataset::digest;
use crate::validation::{Session, find_tool};
use anyhow::{Result, ensure};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::process::Command;

pub(super) fn command(
    session: &Session,
    isolation: Isolation,
    image: &str,
    stage: &str,
    program: &Path,
    arguments: &[String],
    writable: bool,
) -> Result<(Command, Option<String>)> {
    match isolation {
        Isolation::Unavailable => anyhow::bail!("No security isolation is available"),
        Isolation::Linux => anyhow::bail!("Linux commands require the verified native candidate gate"),
        Isolation::Darwin => {
            ensure!(
                std::env::consts::OS == "macos" && std::env::consts::ARCH == "aarch64",
                "Darwin isolation needs an Apple AArch64 host"
            );
            let sandbox = find_tool("sandbox-exec")?;
            let quote =
                |path: &Path| serde_json::to_string(&path.to_string_lossy()).expect("Path JSON");
            let root = quote(&session.root);
            let executable = quote(program);
            let profile = if writable {
                format!(
                    "(version 1)\n(deny default)\n(allow file-read-metadata)\n(allow file-read* (literal \"/\") (subpath {root}) (subpath \"/nix/store\") (subpath \"/System\") (subpath \"/Library/Developer\") (subpath \"/Applications/Xcode.app\") (subpath \"/usr\") (subpath \"/bin\") (subpath \"/private/var/db/dyld\") (literal \"/dev/null\") (literal \"/dev/urandom\"))\n(allow file-write* (subpath {root}) (literal \"/dev/null\"))\n(allow process-exec (subpath \"/nix/store\") (subpath \"/usr/bin\") (subpath \"/bin\"))\n(allow process-fork)\n(allow sysctl-read)\n"
                )
            } else {
                format!(
                    "(version 1)\n(deny default)\n(allow file-read-metadata)\n(allow file-read* (literal \"/\") (literal {executable}) (subpath \"/nix/store\") (subpath \"/System\") (subpath \"/usr/lib\") (subpath \"/private/var/db/dyld\") (literal \"/dev/urandom\"))\n(allow process-exec (literal {executable}))\n(allow sysctl-read)\n"
                )
            };
            let profile_path = session.root.join(format!("sandbox-{stage}.sb"));
            fs::write(&profile_path, &profile)?;
            session.write(&format!("isolation-{stage}.json"), &json!({"boundary": "Darwin Seatbelt security policy",
                "profile": profile, "network": "deny", "writes": if writable {"owned evidence directory"} else {"deny"},
                "fork": writable, "process_limits_are_not_isolation": true}))?;
            let mut command = Command::new(sandbox);
            if !writable {
                command
                    .env_clear()
                    .env("PATH", "/usr/bin:/bin")
                    .env("LANG", "C")
                    .env("LC_ALL", "C");
            }
            command
                .arg("-f")
                .arg(profile_path)
                .arg(program)
                .args(arguments)
                .current_dir(&session.root)
                .env("TMPDIR", &session.root);
            Ok((command, None))
        }
        Isolation::AppleContainer => {
            let tool = find_tool("container")?;
            let identity = digest(session.root.as_os_str().as_encoded_bytes());
            let name = format!("compiler-lab-{}-{stage}", &identity[..16]);
            let mut command = Command::new(tool);
            command.args([
                "run",
                "--rm",
                "--name",
                &name,
                "--arch",
                "arm64",
                "--network",
                "none",
                "--no-dns",
                "--read-only",
                "--cap-drop",
                "ALL",
                "--memory",
                "256M",
                "--cpus",
                "1",
                "--volume",
                "/nix/store:/nix/store:ro",
                "--volume",
            ]);
            command
                .arg(format!(
                    "{}:/work{}",
                    session.root.display(),
                    if writable { "" } else { ":ro" }
                ))
                .args([
                    "--workdir",
                    "/work",
                    "--env",
                    "TMPDIR=/work",
                    "--entrypoint",
                ])
                .arg(program)
                .arg(image)
                .args(arguments);
            session.write(
                &format!("isolation-{stage}.json"),
                &json!({"boundary": "Apple Virtualization ARM64 Linux VM",
                "image": image, "name": name, "network": "none", "root": "read-only",
                "nix_store": "read-only", "work": if writable {"read-write"} else {"read-only"},
                "process_limits_are_not_isolation": true}),
            )?;
            Ok((command, Some(name)))
        }
    }
}

pub(super) fn cleanup(session: &mut Session, name: Option<String>) -> Result<()> {
    if let Some(name) = name {
        let mut command = Command::new(find_tool("container")?);
        command.args(["delete", "--force", &name]);
        // A successful --rm run can remove the owned container before this command.
        let output = session.run("owned-container-cleanup", &mut command)?;
        session.write("container-cleanup.json", &output)?;
    }
    Ok(())
}

pub(super) fn work_path(isolation: Isolation, root: &Path, name: &str) -> String {
    if isolation == Isolation::AppleContainer {
        format!("/work/{name}")
    } else {
        root.join(name).to_string_lossy().into_owned()
    }
}
