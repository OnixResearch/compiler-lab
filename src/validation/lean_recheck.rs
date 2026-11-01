//! Gate Lean claims on official replay, an independent kernel, and invalid controls.

mod generated;
pub use generated::check_generated;

#[cfg(test)]
mod tests;

use super::{CommonOptions, Session, process_passed};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

const CONTROL: &str = include_str!("lean_recheck/ArenaInvalid.lean");
const CONTROL_SHA256: &str = "5dd7bd55ac2241c0b79f3e671114fcea059d4f7754d06dad658a1e380bbdc268";
const ALLOWED: [&str; 3] = ["propext", "Classical.choice", "Quot.sound"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profiles {
    schema: u32,
    profiles: BTreeMap<String, Profile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    lean: Tool,
    leanchecker: Tool,
    exporter: Tool,
    nanoda: Tool,
    format: String,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Tool {
    path: PathBuf,
    sha256: String,
    source_revision: String,
}

/// Recheck an existing module. No source proof or compiler replacement enters this API.
pub fn check(
    session: &mut Session,
    project: &Path,
    lean_path: &str,
    module: &str,
    declarations: &[String],
    directory: &str,
) -> Result<Value> {
    let evidence = match check_inner(session, project, lean_path, module, declarations, directory) {
        Ok(value) => value,
        Err(error) => json!({"schema":1,"outcome":"unavailable","detail":format!("{error:#}"),
            "module":module,"declarations":declarations,"accepted":false}),
    };
    session.write(&format!("{directory}/recheck.json"), &evidence)?;
    Ok(evidence)
}

pub fn check_standalone(
    project: &Path,
    lean_path: &str,
    module: &str,
    declarations: &[String],
    work: &Path,
    timeout_ms: u64,
) -> Result<Value> {
    let mut session = CommonOptions {
        out: work.to_owned(),
        toolchain: "lean".into(),
        timeout_ms,
        max_storage_mib: 8192,
        min_free_mib: 0,
        check_lifecycle: false,
    }
    .session()?;
    check(
        &mut session,
        project,
        lean_path,
        module,
        declarations,
        "kernel-recheck",
    )
}

fn check_inner(
    session: &mut Session,
    project: &Path,
    lean_path: &str,
    module: &str,
    declarations: &[String],
    directory: &str,
) -> Result<Value> {
    ensure!(
        valid_name(module)
            && !declarations.is_empty()
            && declarations.iter().all(|name| valid_name(name)),
        "Invalid or empty Lean declaration identity"
    );
    let manifest = std::env::var_os("COMPILER_LAB_LEAN_RECHECK")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".tools/lean-recheck/profiles.json"));
    let bytes = fs::read(&manifest).context("The independent Lean checker profiles are absent")?;
    let profiles: Profiles = serde_json::from_slice(&bytes)?;
    ensure!(
        profiles.schema == 1,
        "Unsupported Lean checker profile schema"
    );
    let toolchain = fs::read_to_string(project.join("lean-toolchain"))?;
    let profile = profiles
        .profiles
        .get(toolchain.trim())
        .context("No checker profile supports this exact Lean toolchain")?;
    for tool in [
        &profile.lean,
        &profile.leanchecker,
        &profile.exporter,
        &profile.nanoda,
    ] {
        ensure!(
            tool.path.is_absolute() && !tool.source_revision.is_empty(),
            "Incomplete checker identity"
        );
        ensure!(
            sha256(&tool.path)? == tool.sha256,
            "A pinned Lean checker binary changed"
        );
    }
    let root = session.root.join(directory);
    fs::create_dir_all(&root)?;
    let root = root.canonicalize()?;
    let project = project.canonicalize()?;
    let paths = std::env::join_paths(
        std::iter::once(root.clone()).chain(std::env::split_paths(lean_path)),
    )?;
    let paths = paths.to_str().context("The Lean path is not UTF-8")?;
    let module_file = std::env::split_paths(paths)
        .map(|path| path.join(module.replace('.', "/")).with_extension("olean"))
        .find(|path| path.is_file())
        .context("The accepted Lean module artifact is absent")?;
    let mut module_artifacts = BTreeMap::new();
    for suffix in ["", ".server", ".private"] {
        let path = PathBuf::from(format!("{}{suffix}", module_file.display()));
        if path.is_file() {
            module_artifacts.insert(path.clone(), sha256(&path)?);
        }
    }
    ensure!(
        format!("{:x}", Sha256::digest(CONTROL.as_bytes())) == CONTROL_SHA256,
        "The pinned Arena control source changed"
    );
    fs::write(root.join("ArenaInvalid.lean"), CONTROL)?;
    let mut compile = pinned_command(profile, &profile.lean.path, &root, paths)?;
    compile.args(["-o", "ArenaInvalid.olean", "ArenaInvalid.lean"]);
    let control_compile = session.run("lean-recheck-control-compile", &mut compile)?;
    if !process_passed(&control_compile) {
        return Ok(
            json!({"schema":1,"outcome":process_outcome(&control_compile),"stage":"control-compile","process":control_compile}),
        );
    }
    let mut export = pinned_command(profile, &profile.exporter.path, &root, paths)?;
    export.args(["ArenaInvalid", "--", "natAddLitBad"]);
    let invalid = root.join("invalid.ndjson");
    let output = session.run_to_file("lean-recheck-control-export", &mut export, &invalid)?;
    if !process_passed(&output) {
        return Ok(
            json!({"schema":1,"outcome":process_outcome(&output),"stage":"control-export","process":output}),
        );
    }
    inspect_export(&invalid, &["natAddLitBad".into()], &profile.format, false)?;
    let mut official_control = pinned_command(profile, &profile.leanchecker.path, &root, paths)?;
    official_control.args(["--fresh", "--verbose", "ArenaInvalid"]);
    let official_control = measured(
        session,
        "lean-recheck-official-control",
        official_control,
        "official",
        true,
    )?;
    let independent_control = nanoda(session, profile, &root, paths, &invalid, "control", true)?;
    let controls_passed =
        official_control["verdict"] == "rejected" && independent_control["verdict"] == "rejected";
    let mut export = pinned_command(profile, &profile.exporter.path, &project, paths)?;
    export.arg(module).arg("--").args(declarations);
    let artifact = root.join("accepted.ndjson");
    let output = session.run_to_file("lean-recheck-proof-export", &mut export, &artifact)?;
    if !process_passed(&output) {
        return Ok(
            json!({"schema":1,"outcome":process_outcome(&output),"stage":"proof-export","process":output,
            "controls":[official_control,independent_control],"controls_passed":controls_passed}),
        );
    }
    let closure = inspect_export(&artifact, declarations, &profile.format, true)?;
    let mut official = pinned_command(profile, &profile.leanchecker.path, &project, paths)?;
    official.args(["--fresh", "--verbose", module]);
    let official = measured(
        session,
        "lean-recheck-official-proof",
        official,
        "official",
        false,
    )?;
    let independent = nanoda(session, profile, &root, paths, &artifact, "proof", false)?;
    let verdicts = [
        official["verdict"].as_str().unwrap_or("error"),
        independent["verdict"].as_str().unwrap_or("error"),
    ];
    let control_verdicts = [
        official_control["verdict"].as_str().unwrap_or("error"),
        independent_control["verdict"].as_str().unwrap_or("error"),
    ];
    let (outcome, disagreement) = recheck_outcome(verdicts, control_verdicts);
    // Detect checker replacement during a run before any positive verdict escapes.
    for tool in [
        &profile.lean,
        &profile.leanchecker,
        &profile.exporter,
        &profile.nanoda,
    ] {
        ensure!(
            sha256(&tool.path)? == tool.sha256,
            "A pinned Lean checker changed during replay"
        );
    }
    for (path, digest) in &module_artifacts {
        ensure!(
            sha256(path)? == *digest,
            "The accepted Lean module changed during replay"
        );
    }
    Ok(
        json!({"schema":1,"outcome":outcome,"accepted":outcome=="accepted","checker_disagreement":disagreement,
        "toolchain":toolchain.trim(),"module":module,"declarations":declarations,
        "profile_sha256":format!("{:x}",Sha256::digest(&bytes)),
        "module_artifacts":module_artifacts,
        "identities":{"lean":profile.lean,"official":profile.leanchecker,"exporter":profile.exporter,"independent":profile.nanoda},
        "export":{"path":artifact,"sha256":sha256(&artifact)?,"closure":closure},
        "control":{"source":"https://github.com/leanprover/lean-kernel-arena/blob/ba6d8fe075c933c5b4cbfe64fb18d7987ca183e3/tests/other/nat-lit-add-bad.lean",
            "source_sha256":"437bc04ce78f39c05ad102304a6f972361ec69f59ba65db29eb04069fd11d2d0",
            "retained_source_sha256":CONTROL_SHA256,"source_change":"Remove comments only","export_sha256":sha256(&invalid)?},
        "controls_passed":controls_passed,"controls":[official_control,independent_control],"checkers":[official,independent]}),
    )
}

fn command(program: &Path, project: &Path, lean_path: &str) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(project)
        .env("LEAN_PATH", lean_path)
        .env("LEAN_ABORT_ON_PANIC", "1");
    command
}

fn pinned_command(
    profile: &Profile,
    program: &Path,
    project: &Path,
    lean_path: &str,
) -> Result<Command> {
    let mut command = command(program, project, lean_path);
    let bin = profile
        .lean
        .path
        .parent()
        .context("The pinned Lean binary has no parent")?;
    let sysroot = bin
        .parent()
        .context("The pinned Lean toolchain has no root")?;
    command
        .env("LEAN_SYSROOT", sysroot)
        .env_remove("LEAN_TOOLCHAIN");
    Ok(command)
}

fn nanoda(
    session: &mut Session,
    profile: &Profile,
    root: &Path,
    lean_path: &str,
    export: &Path,
    suffix: &str,
    control: bool,
) -> Result<Value> {
    let config = root.join(format!("nanoda-{suffix}.json"));
    fs::write(
        &config,
        serde_json::to_vec_pretty(&json!({"export_file_path":export,"use_stdin":false,
        "num_threads":1,"stack_size_bytes":268435456,"permitted_axioms":ALLOWED,
        "unpermitted_axiom_hard_error":true,"unsafe_permit_all_axioms":false,
        "nat_extension":true,"string_extension":true,"print_success_message":true,"pp_to_stdout":true}))?,
    )?;
    let mut command = command(&profile.nanoda.path, root, lean_path);
    command.arg(&config);
    measured(
        session,
        &format!("lean-recheck-nanoda-{suffix}"),
        command,
        "nanoda",
        control,
    )
}

fn measured(
    session: &mut Session,
    label: &str,
    original: Command,
    implementation: &str,
    control: bool,
) -> Result<Value> {
    let mut timed = Command::new("/usr/bin/time");
    timed
        .arg(if cfg!(target_os = "macos") {
            "-l"
        } else {
            "-v"
        })
        .arg(original.get_program())
        .args(original.get_args());
    if let Some(directory) = original.get_current_dir() {
        timed.current_dir(directory);
    }
    for (name, value) in original.get_envs() {
        if let Some(value) = value {
            timed.env(name, value);
        } else {
            timed.env_remove(name);
        }
    }
    let result = session.run(label, &mut timed)?;
    let verdict = checker_verdict(implementation, &result);
    let memory = result.stderr.lines().find_map(|line| {
        if cfg!(target_os = "macos") && line.contains("maximum resident set size") {
            line.split_whitespace().next()?.parse::<u64>().ok()
        } else if line.contains("Maximum resident set size (kbytes):") {
            line.rsplit(':')
                .next()?
                .trim()
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        } else {
            None
        }
    });
    let verdict = if verdict == "accepted" && memory.is_none() {
        "error"
    } else {
        verdict
    };
    Ok(
        json!({"implementation":implementation,"role":if control {"invalid-control"} else {"proof"},
        "verdict":verdict,"elapsed_ms":result.elapsed_ms,"peak_rss_bytes":memory,
        "axiom_audit":if implementation=="nanoda" {json!({"mode":"enforced-allowlist","allowed":ALLOWED})}
            else {json!({"mode":"not-supported","detail":"leanchecker replays axioms. The export closure audit supplies the separate policy result."})},
        "process":result}),
    )
}

fn checker_verdict(implementation: &str, result: &ProcessOutput) -> &'static str {
    let lower = result.stderr.to_lowercase();
    let positive = if implementation == "nanoda" {
        result.stdout.lines().any(|line| {
            line.starts_with("Checked ")
                && line.ends_with(" declarations with no errors")
                && !line.starts_with("Checked 0 ")
        })
    } else {
        result.stdout.contains("replaying ") && result.stdout.contains(" with --fresh")
    };
    let rejected = result.exit_code.is_some_and(|code| code != 0)
        && if implementation == "nanoda" {
            result
                .stderr
                .contains("assertion failed: self.def_eq(u, v)")
        } else {
            lower.contains("type mismatch") && lower.contains("kernel")
        };
    if matches!(result.status, ProcessStatus::Timeout) {
        "timeout"
    } else if matches!(result.status, ProcessStatus::StorageLimit) {
        "storage-limit"
    } else if process_passed(result) && positive {
        "accepted"
    } else if rejected {
        "rejected"
    } else {
        "error"
    }
}

fn recheck_outcome(verdicts: [&str; 2], controls: [&str; 2]) -> (&'static str, bool) {
    let disagreement = (verdicts.contains(&"accepted") && verdicts.contains(&"rejected"))
        || (controls.contains(&"accepted") && controls.contains(&"rejected"));
    let outcome = if disagreement {
        "checker-disagreement"
    } else if controls != ["rejected", "rejected"] {
        "invalid-control-failure"
    } else if verdicts == ["accepted", "accepted"] {
        "accepted"
    } else if verdicts.contains(&"timeout") {
        "timeout"
    } else if verdicts.contains(&"storage-limit") {
        "storage-limit"
    } else if verdicts.contains(&"rejected") {
        "proof-failure"
    } else {
        "unavailable"
    };
    (outcome, disagreement)
}

fn process_outcome(output: &ProcessOutput) -> &'static str {
    match output.status {
        ProcessStatus::Timeout => "timeout",
        ProcessStatus::StorageLimit => "storage-limit",
        _ => "unavailable",
    }
}

fn inspect_export(
    path: &Path,
    roots: &[String],
    format: &str,
    enforce_axioms: bool,
) -> Result<Value> {
    let mut names = BTreeMap::from([(0u64, String::new())]);
    let mut found = BTreeSet::new();
    let mut axioms = BTreeSet::new();
    let mut metadata = None;
    for line in BufReader::new(File::open(path)?).lines() {
        let item: Value = serde_json::from_str(&line?)?;
        if item.get("meta").is_some() {
            metadata = Some(item["meta"].clone());
        }
        if let Some(index) = item["in"].as_u64() {
            let part = item
                .get("str")
                .or_else(|| item.get("num"))
                .context("Unknown exported name")?;
            let prefix = names
                .get(&part["pre"].as_u64().context("Missing name prefix")?)
                .context("Unknown name prefix")?;
            let tail = part["str"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| part["i"].as_u64().map(|n| n.to_string()))
                .context("Missing name suffix")?;
            names.insert(
                index,
                if prefix.is_empty() {
                    tail
                } else {
                    format!("{prefix}.{tail}")
                },
            );
        }
        for kind in ["axiom", "def", "thm", "opaque"] {
            if let Some(id) = item[kind]["name"].as_u64() {
                let name = names.get(&id).context("Unknown declaration name")?;
                if kind == "axiom" {
                    axioms.insert(name.clone());
                }
                if kind == "thm" {
                    found.insert(name.clone());
                }
            }
        }
    }
    let metadata = metadata.context("Missing export metadata")?;
    ensure!(
        metadata["format"]["version"] == format,
        "Incompatible Lean export format"
    );
    ensure!(
        roots.iter().all(|name| found.contains(name)),
        "The actual declaration export omits a requested theorem"
    );
    if enforce_axioms {
        ensure!(
            axioms.iter().all(|name| ALLOWED.contains(&name.as_str())),
            "The exported closure uses an unapproved axiom: {axioms:?}"
        );
    }
    Ok(
        json!({"metadata":metadata,"theorems":found.len(),"roots":roots,"axioms":axioms,"axiom_policy_passed":true}),
    )
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '\'')
        })
}

fn sha256(path: &Path) -> Result<String> {
    let mut input = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
