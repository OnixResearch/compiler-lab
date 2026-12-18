//! Gate Lean claims on official replay, an independent kernel, and invalid controls.

mod controls;
mod generated;
use controls::*;
pub use generated::check_generated;

#[cfg(test)]
mod tests;

use super::{CommonOptions, Session, process_passed};
use crate::process::{OUTPUT_LIMIT, ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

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
    official_export: Tool,
    replay_lean: Tool,
    replay_toolchain: String,
    replay_distribution: Value,
    producer_runtime: Vec<Tool>,
    replay_runtime: Vec<Tool>,
    official_adapter_sha256: String,
    official_exporter_revision: String,
    controls_directory: PathBuf,
    format: String,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Tool {
    path: PathBuf,
    sha256: String,
    source_revision: String,
}

#[derive(Debug, Clone, Copy)]
enum Checker<'a> {
    Producer(&'a str),
    OfficialExport,
    Nanoda,
}

impl Checker<'_> {
    fn name(self) -> &'static str {
        match self {
            Self::Producer(_) => "official",
            Self::OfficialExport => "official-export",
            Self::Nanoda => "nanoda",
        }
    }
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
        profiles.schema == 2,
        "Unsupported Lean checker profile schema"
    );
    let toolchain = fs::read_to_string(project.join("lean-toolchain"))?;
    let profile = profiles
        .profiles
        .get(toolchain.trim())
        .context("No checker profile supports this exact Lean toolchain")?;
    authenticate_profile(profile, toolchain.trim())?;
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
    let (control, controls, control_verdicts) = invalid_controls(session, profile, &root, paths)?;
    let controls_passed = !control_verdicts.is_empty()
        && control_verdicts
            .iter()
            .all(|pair| pair == &["rejected", "rejected"]);
    let mut export = pinned_command(profile, &profile.exporter.path, &project, paths)?;
    export.arg(module).arg("--").args(declarations);
    let artifact = root.join("accepted.ndjson");
    let output = session.run_to_file("lean-recheck-proof-export", &mut export, &artifact)?;
    if !process_passed(&output) {
        return Ok(
            json!({"schema":1,"outcome":process_outcome(&output),"stage":"proof-export","process":output,
            "control":control,"controls":controls,"controls_passed":controls_passed,"accepted":false}),
        );
    }
    let closure = inspect_export(&artifact, declarations, &profile.format, true)?;
    let artifact_sha256 = sha256(&artifact)?;
    let official = official_export(session, profile, &root, paths, &artifact, "proof", false)
        .unwrap_or_else(|error| checker_error(Checker::OfficialExport, false, error));
    let mut producer_replay = pinned_command(profile, &profile.leanchecker.path, &project, paths)?;
    producer_replay.args(["--fresh", "--verbose", module]);
    let producer_replay = measured(
        session,
        "lean-recheck-producer-proof",
        producer_replay,
        Checker::Producer(module),
        false,
    )
    .unwrap_or_else(|error| checker_error(Checker::Producer(module), false, error));
    let independent = nanoda(session, profile, &root, paths, &artifact, "proof", false)
        .unwrap_or_else(|error| checker_error(Checker::Nanoda, false, error));
    let verdicts = [
        official["verdict"].as_str().unwrap_or("error"),
        independent["verdict"].as_str().unwrap_or("error"),
    ];
    let producer_verdict = producer_replay["verdict"].as_str().unwrap_or("error");
    let (outcome, disagreement) = recheck_outcome(verdicts, producer_verdict, &control_verdicts);
    // Detect checker or runtime replacement before a positive verdict escapes.
    authenticate_profile(profile, toolchain.trim())?;
    ensure!(
        sha256(&artifact)? == artifact_sha256,
        "The accepted export changed during replay"
    );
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
        "replay_toolchain":profile.replay_toolchain,"producer_soundness":producer_soundness(toolchain.trim()),
        "replay_distribution":profile.replay_distribution,
        "identities":{"lean":profile.lean,"official":profile.official_export,"exporter":profile.exporter,"independent":profile.nanoda,
            "producer_replay":profile.leanchecker,"replay_lean":profile.replay_lean,
            "producer_runtime":profile.producer_runtime,"replay_runtime":profile.replay_runtime},
        "export":{"path":artifact,"sha256":sha256(&artifact)?,"closure":closure},
        "control":control,"controls_passed":controls_passed,"controls":controls,
        "producer_replay":producer_replay,"checkers":[official,independent]}),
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
    let settings = json!({"export_file_path":export,"use_stdin":false,
        "num_threads":1,"stack_size_bytes":268435456,"permitted_axioms":ALLOWED,
        "unpermitted_axiom_hard_error":true,"unsafe_permit_all_axioms":false,
        "nat_extension":true,"string_extension":true,"print_success_message":true,"pp_to_stdout":true});
    let bytes = serde_json::to_vec_pretty(&settings)?;
    fs::write(&config, &bytes)?;
    let mut command = command(&profile.nanoda.path, root, lean_path);
    command.arg(&config);
    let mut record = measured(
        session,
        &format!("lean-recheck-nanoda-{suffix}"),
        command,
        Checker::Nanoda,
        control,
    )?;
    record["configuration"] = json!({"path":config});
    record["configuration"]["sha256"] = Value::String(format!("{:x}", Sha256::digest(&bytes)));
    record["configuration"]["settings"] = settings;
    if matches!(
        record["verdict"].as_str(),
        Some("timeout" | "storage-limit")
    ) {
        record["axiom_audit"]["mode"] = json!("unverified");
    } else if let Err(error) = verify_nanoda_configuration(&config, &bytes) {
        record["observed_verdict"] = record["verdict"].take();
        record["verdict"] = json!("error");
        record["integrity_error"] = json!(format!("{error:#}"));
        record["axiom_audit"]["mode"] = json!("unverified");
    }
    Ok(record)
}

fn verify_nanoda_configuration(path: &Path, expected: &[u8]) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    ensure!(
        fs::symlink_metadata(path)?.file_type().is_file(),
        "The frozen Nanoda configuration must remain a regular file: {}",
        path.display()
    );
    let mut file = options
        .open(path)
        .with_context(|| format!("Open the frozen Nanoda configuration {}", path.display()))?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() == expected.len() as u64,
        "The frozen Nanoda configuration type or length changed at {}",
        path.display()
    );
    let mut buffer = [0u8; 4096];
    for chunk in expected.chunks(buffer.len()) {
        file.read_exact(&mut buffer[..chunk.len()])?;
        ensure!(
            &buffer[..chunk.len()] == chunk,
            "The frozen Nanoda configuration bytes changed at {}",
            path.display()
        );
    }
    ensure!(
        file.read(&mut buffer[..1])? == 0,
        "The frozen Nanoda configuration grew at {}",
        path.display()
    );
    Ok(())
}

fn measured(
    session: &mut Session,
    label: &str,
    original: Command,
    checker: Checker<'_>,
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
    let verdict = checker_verdict(checker, &result);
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
    let verdict = if matches!(verdict, "accepted" | "rejected") && memory.is_none() {
        "error"
    } else {
        verdict
    };
    Ok(
        json!({"implementation":checker.name(),"role":if control {"invalid-control"} else {"proof"},
        "verdict":verdict,"elapsed_ms":result.elapsed_ms,"peak_rss_bytes":memory,
        "axiom_audit":if matches!(checker, Checker::Nanoda) {json!({"mode":"enforced-allowlist","allowed":ALLOWED})}
            else {json!({"mode":"not-supported","detail":"leanchecker replays axioms. The export closure audit supplies the separate policy result."})},
        "process":result}),
    )
}

fn reports_positive_count(stdout: &str, prefix: &str, suffix: &str) -> bool {
    stdout.lines().any(|line| {
        line.strip_prefix(prefix)
            .and_then(|tail| tail.strip_suffix(suffix))
            .is_some_and(|count| {
                count.as_bytes().first().is_some_and(u8::is_ascii_digit)
                    && count.parse::<std::num::NonZeroU64>().is_ok()
            })
    })
}

fn checker_verdict(checker: Checker<'_>, result: &ProcessOutput) -> &'static str {
    match result.status {
        ProcessStatus::Timeout => return "timeout",
        ProcessStatus::StorageLimit => return "storage-limit",
        _ => {}
    }
    if result.stdout_utf8 != Some(true)
        || result.stderr_utf8 != Some(true)
        || result.stdout.len() > OUTPUT_LIMIT
        || result.stderr.len() > OUTPUT_LIMIT
    {
        return "error";
    }
    if let Checker::Producer(module) = checker
        && !result.stdout.lines().any(|line| {
            line.strip_prefix("replaying ")
                .and_then(|rest| rest.strip_suffix(" with --fresh"))
                == Some(module)
        })
    {
        return "error";
    }
    if process_passed(result) {
        let positive = match checker {
            Checker::Nanoda => {
                reports_positive_count(&result.stdout, "Checked ", " declarations with no errors")
            }
            Checker::OfficialExport => reports_positive_count(
                &result.stdout,
                "COMPILER_LAB_KERNEL_ACCEPTED: ",
                " declarations",
            ),
            Checker::Producer(_) => true,
        };
        return if positive { "accepted" } else { "error" };
    }
    let rejected = result.exit_code.is_some_and(|code| code != 0)
        && match checker {
            Checker::Nanoda => [
                "assertion failed: self.def_eq(u, v)",
                "assertion failed: !ctx.has_nested_pfx(ctor_data.info.ty, nested_pfx)",
                "assertion failed: self.which_valid_ind_app(",
                "ensur_sort could not produce a sort",
                "expected a sort",
                "infer_sort_of could not infer a sort",
                "Invalid projection:",
                "infer_proj prop",
                "non-positive occurrence",
                "Error: export file declares unpermitted axiom",
            ]
            .iter()
            .any(|message| result.stderr.contains(message)),
            Checker::OfficialExport => result
                .stderr
                .lines()
                .any(|line| line.starts_with("COMPILER_LAB_KERNEL_REJECTED: ")),
            Checker::Producer(_) => {
                let lower = result.stderr.to_lowercase();
                lower.contains("type mismatch") && lower.contains("kernel")
            }
        };
    if rejected { "rejected" } else { "error" }
}

fn recheck_outcome(
    verdicts: [&str; 2],
    producer: &str,
    controls: &[[impl AsRef<str>; 2]],
) -> (&'static str, bool) {
    let disagreement = (producer == "accepted" || verdicts.contains(&"accepted"))
        && (producer == "rejected" || verdicts.contains(&"rejected"))
        || controls.iter().any(|[left, right]| {
            matches!(
                (left.as_ref(), right.as_ref()),
                ("accepted", "rejected") | ("rejected", "accepted")
            )
        });
    let outcome = if disagreement {
        "checker-disagreement"
    } else if controls.len() != CONTROL_COUNT
        || controls
            .iter()
            .any(|[left, right]| left.as_ref() != "rejected" || right.as_ref() != "rejected")
    {
        "invalid-control-failure"
    } else if verdicts == ["accepted", "accepted"] && producer == "accepted" {
        "accepted"
    } else if producer == "timeout" || verdicts.contains(&"timeout") {
        "timeout"
    } else if producer == "storage-limit" || verdicts.contains(&"storage-limit") {
        "storage-limit"
    } else if verdicts.contains(&"rejected") {
        "proof-failure"
    } else if verdicts == ["accepted", "accepted"] {
        "producer-replay-failure"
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
