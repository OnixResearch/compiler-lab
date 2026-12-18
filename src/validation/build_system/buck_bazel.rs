use super::super::{Outcome, Session};
use super::model::{Adapter, BuildRequest, BuildResult, Setup};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Command;

const PINS: &str = include_str!("buck-bazel-pins.json");

fn bazel_family(adapter: Adapter) -> bool {
    matches!(adapter, Adapter::Bazel | Adapter::BazelRulesRs)
}

#[derive(Deserialize)]
struct Targets {
    build: Vec<String>,
    test: Vec<String>,
    binary: Vec<String>,
}

fn tool<'a>(setup: &'a Setup, name: &str) -> Result<&'a Path> {
    let path = setup
        .tools
        .get(name)
        .with_context(|| format!("Missing prerequisite: {name}"))?;
    ensure!(path.is_file(), "Missing prerequisite: {}", path.display());
    Ok(path)
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    fs::create_dir_all(path.parent().context("The evidence path has no parent")?)?;
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            let same = target.is_file()
                && entry.metadata()?.len() == fs::metadata(&target)?.len()
                && super::super::hash_file(&entry.path())? == super::super::hash_file(&target)?;
            if !same {
                fs::copy(entry.path(), target)?;
            }
        } else if kind.is_symlink() {
            #[cfg(unix)]
            {
                let link = fs::read_link(entry.path())?;
                if fs::symlink_metadata(&target).is_ok() {
                    fs::remove_file(&target)?;
                }
                std::os::unix::fs::symlink(link, target)?;
            }
            #[cfg(not(unix))]
            bail!("Native build adapters need a Unix host");
        }
    }
    Ok(())
}

fn collect_manifests(
    root: &Path,
    directory: &Path,
    files: &mut BTreeMap<PathBuf, String>,
) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let name = path.file_name().context("The manifest entry has no name")?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if matches!(
                name.to_str(),
                Some(".git" | ".tools" | "buck-out" | "vendor")
            ) || name == "target" && (directory == root || crate::storage::has_cache_tag(&path))
                || name.as_encoded_bytes().starts_with(b"bazel-")
            {
                continue;
            }
            collect_manifests(root, &path, files)?;
        } else if kind.is_file()
            && (name == "Cargo.toml" || directory == root && name == "Cargo.lock")
        {
            files.insert(
                path.strip_prefix(root)?.to_owned(),
                blake3::hash(&fs::read(&path)?).to_hex().to_string(),
            );
        }
    }
    Ok(())
}

fn graph_identity(setup: &Setup, request: &BuildRequest) -> Result<Value> {
    let mut files = BTreeMap::new();
    collect_manifests(&request.source, &request.source, &mut files)?;
    Ok(
        json!({"schema": 1, "files": files, "pins": blake3::hash(PINS.as_bytes()).to_hex().to_string(),
        "compiler": setup.identities.get("buck-bazel-rustc"), "toolchain": setup.toolchain,
        "target": request.target, "profile": request.profile, "features": request.features, "adapter": request.adapter}),
    )
}

fn cache_root(setup: &Setup, request: &BuildRequest) -> Result<PathBuf> {
    let key = blake3::hash(&serde_json::to_vec(&graph_identity(setup, request)?)?)
        .to_hex()
        .to_string();
    Ok(setup
        .root
        .join("prefetch")
        .join(request.adapter.name())
        .join(key))
}

fn linux_offline_command(setup: &Setup, program: &Path) -> Result<Command> {
    let mut command = Command::new(tool(setup, "buck-bazel-network-isolation")?);
    command
        .args(["--user", "--map-root-user", "--net", "--"])
        .arg(tool(setup, "buck-bazel-python")?)
        .args([
            "-c",
            "import os, subprocess, sys\nsubprocess.run([sys.argv[1], 'link', 'set', 'dev', 'lo', 'up'], check=True)\nos.execv(sys.argv[2], sys.argv[2:])",
        ])
        .arg(tool(setup, "buck-bazel-ip")?)
        .arg(program);
    Ok(command)
}

fn native_runtime_path(setup: &Setup) -> Result<&str> {
    let path = setup
        .identities
        .get("buck-bazel-path")
        .context("Missing declared native tool PATH")?;
    ensure!(!path.is_empty(), "The declared native tool PATH is empty");
    Ok(path)
}

fn command(
    setup: &Setup,
    request: &BuildRequest,
    program: &Path,
    offline: bool,
) -> Result<Command> {
    let mut command = if offline {
        if cfg!(target_os = "linux") {
            linux_offline_command(setup, program)?
        } else if cfg!(target_os = "macos") {
            let mut command = Command::new(tool(setup, "buck-bazel-network-isolation")?);
            command.args([
                "-p",
                "(version 1)(allow default)(deny network*)(allow network* (local unix-socket))",
            ]);
            command.arg(program);
            command
        } else {
            bail!("Native build adapters support Linux and Darwin only");
        }
    } else {
        Command::new(program)
    };
    let home = request.state.join("home");
    fs::create_dir_all(&home)?;
    let path = native_runtime_path(setup)?;
    command
        .env_clear()
        .env("PATH", path)
        .env("HOME", home)
        .env("LANG", "C.UTF-8")
        .env("USER", "compiler-lab")
        .env("TMPDIR", request.state.join("tmp"))
        .env("CARGO_HOME", &setup.cargo_home)
        .env("CARGO_NET_OFFLINE", if offline { "true" } else { "false" })
        .env("RUSTC", setup.toolchain.join("bin/rustc"))
        .env("RUSTDOC", setup.toolchain.join("bin/rustdoc"))
        .env("CC", tool(setup, "buck-bazel-cc")?)
        .env("CXX", tool(setup, "buck-bazel-cc")?)
        .env("LIBTOOL", "/usr/bin/libtool")
        .env(
            "LIBRARY_PATH",
            "/nix/store/0ky902fxkz0zkr9b0j6rbxwfb4jpgp8a-libiconv-115.100.1/lib",
        );
    if let Some(value) = std::env::var_os("SDKROOT") {
        command.env("SDKROOT", value);
    }
    if let Some(value) = std::env::var_os("DEVELOPER_DIR") {
        command.env("DEVELOPER_DIR", value);
    }
    fs::create_dir_all(request.state.join("tmp"))?;
    Ok(command)
}

fn successful(output: &ProcessOutput, phase: &str) -> Result<()> {
    ensure!(
        output.status == ProcessStatus::Success,
        "{phase} failed: {:?}: {}",
        output.status,
        output.stderr
    );
    Ok(())
}

fn failed(output: &ProcessOutput, phase: &str, native_report: Value) -> BuildResult {
    let outcome = match output.status {
        ProcessStatus::Success => Outcome::Unverified,
        ProcessStatus::Failure => Outcome::Fail,
        ProcessStatus::Timeout => Outcome::Timeout,
        ProcessStatus::StorageLimit => Outcome::StorageLimit,
    };
    BuildResult {
        outcome,
        products: vec![],
        tests_passed: false,
        native_report,
        reuse: json!({"granularity": "unverified", "phase": phase}),
        detail: format!("{phase}: {}", output.status.label()),
    }
}

const COMPILE_CONTROL_MARKER: &str = "compiler-lab controlled compilation failure";
const TIMEOUT_CONTROL_MARKER: &str = "compiler-lab:timeout-control-entered";

fn timeout_token(request: &BuildRequest) -> String {
    blake3::hash(request.evidence.as_os_str().as_encoded_bytes())
        .to_hex()
        .to_string()
}

fn timeout_receipt(directory: &Path, token: &str) -> Result<Option<PathBuf>> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if let Some(path) = timeout_receipt(&entry.path(), token)? {
                return Ok(Some(path));
            }
        } else if kind.is_file()
            && entry.file_name() == "compiler-lab-timeout-entered"
            && entry.metadata()?.len() <= 4096
        {
            let contents = fs::read_to_string(entry.path())?;
            if contents.contains(TIMEOUT_CONTROL_MARKER) && contents.contains(token) {
                return Ok(Some(entry.path()));
            }
        }
    }
    Ok(None)
}

fn arm_timeout_control(request: &BuildRequest, work: &Path) -> Result<()> {
    if request.control.as_deref() != Some("timeout") {
        return Ok(());
    }
    let script = work.join("consumer/build.rs");
    let original = fs::read_to_string(&script)?;
    ensure!(
        original.matches("fn main() {").count() == 1 && original.contains("std::thread::sleep"),
        "The timeout control does not contain the declared build-script sleep"
    );
    let receipt = format!("{TIMEOUT_CONTROL_MARKER}\n{}\n", timeout_token(request));
    let receipt_literal = serde_json::to_string(&receipt)?;
    let instrumented = original.replacen("fn main() {", &format!(
        "fn main() {{ std::fs::write(std::path::PathBuf::from(std::env::var_os(\"OUT_DIR\").expect(\"native build-script OUT_DIR\")).join(\"compiler-lab-timeout-entered\"), {receipt_literal}).expect(\"write native timeout receipt\");"), 1);
    fs::write(&script, &instrumented)?;
    fs::create_dir_all(request.evidence.join("control-inputs"))?;
    fs::write(
        request.evidence.join("control-inputs/timeout-build.rs"),
        &instrumented,
    )?;
    write_json(
        &request
            .evidence
            .join("control-inputs/timeout-instrumentation.json"),
        &json!({
            "original_blake3": blake3::hash(original.as_bytes()).to_hex().to_string(),
            "instrumented_blake3": blake3::hash(instrumented.as_bytes()).to_hex().to_string(),
            "receipt_marker": TIMEOUT_CONTROL_MARKER, "receipt_token": timeout_token(request),
            "write_location": "native build-script OUT_DIR/ compiler-lab-timeout-entered"
        }),
    )
}

fn control_match(
    control: &str,
    phase: &str,
    status: &ProcessStatus,
    diagnostics: &str,
    stale_marker: Option<&str>,
    timeout_observed: bool,
) -> (&'static str, &'static str, bool) {
    match control {
        "compile-failure" => (
            "build",
            "compile-error",
            phase == "build"
                && *status == ProcessStatus::Failure
                && diagnostics.contains(COMPILE_CONTROL_MARKER),
        ),
        "invalid-dependency" => (
            "dependency-validation",
            "dependency-checksum",
            matches!(
                phase,
                "generation" | "locked-input-check" | "reindeer-buckify"
            ) && *status == ProcessStatus::Failure
                && diagnostics.contains("checksum")
                && diagnostics.contains("itoa"),
        ),
        "stale-generation" => (
            "generation",
            "stale-input-identity",
            phase == "build"
                && *status == ProcessStatus::Failure
                && stale_marker.is_some_and(|marker| diagnostics.contains(marker)),
        ),
        "timeout" => (
            "build",
            "build-script-timeout",
            phase == "build"
                && *status == ProcessStatus::Timeout
                && (timeout_observed || diagnostics.contains(TIMEOUT_CONTROL_MARKER)),
        ),
        _ => ("unsupported", "unsupported", false),
    }
}

fn failed_request(
    request: &BuildRequest,
    output: &ProcessOutput,
    phase: &str,
    native_report: Value,
    cache: &Path,
) -> Result<BuildResult> {
    let mut result = failed(output, phase, native_report);
    let Some(control) = request.control.as_deref() else {
        return Ok(result);
    };
    fs::create_dir_all(&request.evidence)?;
    let native_diagnostics = result
        .native_report
        .get("report")
        .filter(|value| !value.is_null())
        .map(Value::to_string)
        .unwrap_or_default();
    let diagnostics = format!(
        "{}\n{}\n{}",
        output.stdout, output.stderr, native_diagnostics
    );
    let path = request.evidence.join(format!("{phase}-native-failure.txt"));
    fs::write(&path, &diagnostics)?;
    let stale_path = request.evidence.join("generated/lab-stale-generation.json");
    let stale = if control == "stale-generation" && stale_path.is_file() {
        Some(serde_json::from_slice::<Value>(&fs::read(stale_path)?)?)
    } else {
        None
    };
    let stale_marker = stale
        .as_ref()
        .and_then(|value| value["diagnostic_marker"].as_str());
    let mut evidence = Vec::new();
    let mut timeout_observed = false;
    if control == "timeout" && phase == "build" && output.status == ProcessStatus::Timeout {
        let token = timeout_token(request);
        if let Some(receipt) =
            timeout_receipt(&request.state, &token)?.or(timeout_receipt(cache, &token)?)
        {
            let retained = request.evidence.join("native-timeout-receipt.txt");
            fs::copy(&receipt, &retained)?;
            write_json(
                &request.evidence.join("native-timeout-receipt-origin.json"),
                &json!({
                    "native_path": receipt, "blake3": super::super::hash_file(&retained)?,
                    "native_phase": "build-script-execution"
                }),
            )?;
            evidence.push(json!({"path": retained, "excerpt": TIMEOUT_CONTROL_MARKER}));
            timeout_observed = true;
        }
    }
    let (intended_phase, cause, matched) = control_match(
        control,
        phase,
        &output.status,
        &diagnostics,
        stale_marker,
        timeout_observed,
    );
    let marker = match control {
        "compile-failure" => COMPILE_CONTROL_MARKER,
        "invalid-dependency" => "checksum",
        "stale-generation" => stale_marker.unwrap_or(""),
        "timeout" => TIMEOUT_CONTROL_MARKER,
        _ => "",
    };
    if !marker.is_empty() && diagnostics.contains(marker) {
        let excerpt = diagnostics
            .lines()
            .find(|line| line.contains(marker))
            .unwrap_or(marker);
        evidence.push(json!({"path": path, "excerpt": excerpt}));
    }
    result.native_report["control_evidence"] = json!({
        "schema": 1, "control": control, "phase": intended_phase, "cause": cause,
        "matched": matched,
        "evidence": evidence
    });
    result.native_report["control_native_observation"] = json!({
        "observed_command_phase": phase, "native_status": output.status
    });
    Ok(result)
}

fn stale_buck_inputs(text: &str, selected_version: &str) -> Result<(String, String, usize)> {
    let previous = match selected_version {
        "1.0.15" => "1.0.14",
        "1.0.14" => "1.0.15",
        _ => bail!("The stale-generation control does not support itoa {selected_version}"),
    };
    let selected = format!("itoa-{selected_version}");
    let stale = format!("itoa-{previous}-stale-input");
    let replacements = text.matches(&selected).count();
    ensure!(
        replacements > 0 && text.contains(&format!("vendor/{selected}/")),
        "The generated Buck inputs do not reference the selected itoa {selected_version}"
    );
    let changed = text.replace(&selected, &stale);
    ensure!(
        changed != text && !changed.contains(&format!("vendor/{selected}/")),
        "The stale-generation control did not change the selected itoa sources"
    );
    Ok((changed, stale, replacements))
}

// Cargo metadata includes optional dependencies outside the active native graph.
// Keep the original metadata and tree as evidence, then select exact metadata IDs.
fn native_package_ids(metadata: &Value, tree: &str) -> Result<Vec<String>> {
    let packages = metadata["packages"]
        .as_array()
        .context("Cargo metadata contains no package array")?;
    let mut identities = BTreeMap::new();
    for package in packages {
        let name = package["name"]
            .as_str()
            .context("Cargo metadata package name is absent")?;
        let version = package["version"]
            .as_str()
            .context("Cargo metadata package version is absent")?;
        let id = package["id"]
            .as_str()
            .context("Cargo metadata package ID is absent")?;
        identities
            .entry((name, version))
            .and_modify(|identity| *identity = None)
            .or_insert(Some(id));
    }
    let mut selected = BTreeSet::new();
    for line in tree.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if matches!(line, "[build-dependencies]" | "[dev-dependencies]") {
            continue;
        }
        let mut fields = line.split_whitespace();
        let name = fields.next().context("Cargo tree package name is absent")?;
        let version = fields
            .next()
            .and_then(|value| value.strip_prefix('v'))
            .with_context(|| format!("Invalid Cargo tree package row: {line}"))?;
        let identity = identities
            .get(&(name, version))
            .with_context(|| format!("Cargo tree package is absent from metadata: {line}"))?;
        selected.insert(
            (*identity)
                .with_context(|| format!("Cargo tree package identity is ambiguous: {line}"))?,
        );
    }
    ensure!(!selected.is_empty(), "The native Cargo tree is empty");
    for member in metadata["workspace_members"]
        .as_array()
        .context("Cargo metadata workspace members are absent")?
    {
        ensure!(
            selected.contains(member.as_str().context("Invalid Cargo workspace member")?),
            "The native Cargo tree omits workspace member {member}"
        );
    }
    Ok(selected.into_iter().map(str::to_owned).collect())
}

fn prepare(
    session: &mut Session,
    setup: &Setup,
    request: &BuildRequest,
    work: &Path,
    offline: bool,
) -> Result<ProcessOutput> {
    fs::create_dir_all(&request.evidence)?;
    fs::create_dir_all(work)?;
    super::corpus::copy_source(&request.source, work, &[session.root.as_path()])?;
    if request.adapter == Adapter::Buck2 {
        let prelude = setup
            .sources
            .get("buck2-prelude")
            .context("Missing prerequisite: pinned Buck2 prelude")?;
        copy_tree(prelude, &work.join("prelude"))?;
    }
    if offline && request.adapter == Adapter::Buck2 {
        let cache = cache_root(setup, request)?;
        if cache.join("inputs.json").is_file() {
            copy_tree(&cache.join("project/vendor"), &work.join("vendor"))?;
            fs::create_dir_all(work.join(".cargo"))?;
            fs::copy(
                cache.join("project/.cargo/config.toml"),
                work.join(".cargo/config.toml"),
            )?;
        }
    }
    write_json(&request.evidence.join("request.json"), request)?;
    write_json(&request.evidence.join("setup.json"), setup)?;
    fs::write(request.evidence.join("pins.json"), PINS)?;
    let mut metadata = command(setup, request, &setup.toolchain.join("bin/cargo"), offline)?;
    metadata
        .current_dir(work)
        .args([
            "metadata",
            "--format-version=1",
            "--locked",
            "--filter-platform",
        ])
        .arg(&request.target);
    if offline {
        metadata.arg("--offline");
    }
    if !request.features.is_empty() {
        metadata.arg("--features").arg(request.features.join(","));
    }
    let metadata_file = request.evidence.join("cargo-metadata.json");
    let output = session.run_to_file(
        "native-builder-cargo-metadata",
        &mut metadata,
        &metadata_file,
    )?;
    if output.status != ProcessStatus::Success {
        return Ok(output);
    }
    if request.adapter == Adapter::Buck2 {
        let mut tree = command(setup, request, &setup.toolchain.join("bin/cargo"), offline)?;
        tree.current_dir(work).args([
            "tree",
            "--locked",
            "--workspace",
            "--target",
            &request.target,
            "--edges",
            "normal,build,dev",
            "--prefix",
            "none",
            "--format",
            "{p}",
            "--color",
            "never",
        ]);
        if offline {
            tree.arg("--offline");
        }
        if !request.features.is_empty() {
            tree.arg("--features").arg(request.features.join(","));
        }
        let tree_file = request.evidence.join("cargo-native-tree.txt");
        let output = session.run_to_file("native-builder-cargo-tree", &mut tree, &tree_file)?;
        if output.status != ProcessStatus::Success {
            return Ok(output);
        }
        let metadata: Value = serde_json::from_slice(&fs::read(&metadata_file)?)?;
        let packages = native_package_ids(&metadata, &fs::read_to_string(tree_file)?)?;
        write_json(
            &request.evidence.join("cargo-native-packages.json"),
            &packages,
        )?;
    }
    let mut generator = command(setup, request, tool(setup, "buck-bazel-python")?, offline)?;
    generator
        .arg(tool(setup, "buck-bazel-generator")?)
        .arg("generate")
        .arg(request.evidence.join("setup.json"))
        .arg(request.evidence.join("request.json"))
        .arg(&metadata_file)
        .arg(work);
    session.run("native-builder-generate", &mut generator)
}

fn bind_buck_libraries(
    session: &mut Session,
    setup: &Setup,
    request: &BuildRequest,
    work: &Path,
    offline: bool,
) -> Result<ProcessOutput> {
    let mut command = command(setup, request, tool(setup, "buck-bazel-python")?, offline)?;
    command
        .arg(tool(setup, "buck-bazel-generator")?)
        .arg("bind-buck")
        .arg(work);
    session.run("buck2-bind-library-targets", &mut command)
}

fn reindeer(setup: &Setup, request: &BuildRequest, work: &Path, offline: bool) -> Result<Command> {
    let mut cmd = command(setup, request, tool(setup, "reindeer")?, offline)?;
    cmd.current_dir(work)
        .arg("--config")
        .arg(work.join("reindeer.toml"))
        .arg("--cargo-options=--locked");
    if offline {
        cmd.arg("--cargo-options=--offline");
    }
    Ok(cmd)
}

fn bazel(setup: &Setup, request: &BuildRequest, work: &Path, offline: bool) -> Result<Command> {
    let cache = cache_root(setup, request)?;
    let mut cmd = command(setup, request, tool(setup, "bazel")?, offline)?;
    cmd.current_dir(work)
        .env("BAZEL_SH", tool(setup, "buck-bazel-shell")?)
        .arg("--batch")
        .arg("--ignore_all_rc_files")
        .arg(format!(
            "--output_user_root={}",
            cache.join("bazel-user").display()
        ))
        .arg(format!(
            "--output_base={}",
            cache.join("bazel-output").display()
        ))
        .env(
            "CARGO_BAZEL_GENERATOR_URL",
            format!("file://{}", tool(setup, "cargo-bazel")?.display()),
        )
        .env(
            "CARGO_BAZEL_GENERATOR_SHA256",
            setup
                .identities
                .get("cargo-bazel")
                .context("The cargo-bazel hash is absent")?,
        )
        .env("CARGO_BAZEL_ISOLATED", "false")
        .env("CARGO_BAZEL_REPIN", if offline { "false" } else { "true" });
    Ok(cmd)
}

fn bazel_options(
    cmd: &mut Command,
    setup: &Setup,
    request: &BuildRequest,
    cache: &Path,
    offline: bool,
) -> Result<()> {
    let path = native_runtime_path(setup)?;
    cmd.arg(format!("--action_env=PATH={path}"))
        // Bazel 9 maps host_action_env to action_env at the exec transition.
        // The rules_rust process wrapper is an exec-config tool.
        .arg(format!("--host_action_env=PATH={path}"))
        .arg(format!("--test_env=PATH={path}"))
        .arg("--test_env=USER=compiler-lab")
        .arg(format!(
            "--shell_executable={}",
            tool(setup, "buck-bazel-shell")?.display()
        ));
    cmd.arg(format!(
        "--repository_cache={}",
        cache.join("repository-cache").display()
    ))
    .arg(format!(
        "--vendor_dir={}",
        request.state.join("bazel-vendor").display()
    ))
    .arg("--remote_cache=")
    .arg("--remote_executor=")
    .arg("--noremote_accept_cached")
    .arg("--noremote_upload_local_results")
    .arg("--experimental_repository_downloader_retries=0")
    .arg("--jobs=2")
    .arg("--local_resources=cpu=2")
    .arg(format!(
        "--compilation_mode={}",
        if request.profile == "release" {
            "opt"
        } else {
            "dbg"
        }
    ));
    if offline {
        cmd.arg("--repository_disable_download").arg(
            if request.control.as_deref() == Some("stale-generation") {
                "--lockfile_mode=update"
            } else {
                "--lockfile_mode=error"
            },
        );
    }
    Ok(())
}

fn buck(setup: &Setup, request: &BuildRequest, work: &Path, offline: bool) -> Result<Command> {
    let mut cmd = command(setup, request, tool(setup, "buck2")?, offline)?;
    cmd.current_dir(work)
        .arg("--no-buckd")
        .arg("--isolation-dir=compiler-lab");
    Ok(cmd)
}

fn preserve_generated(work: &Path, evidence: &Path) -> Result<()> {
    let output = evidence.join("generated");
    fs::create_dir_all(&output)?;
    for entry in fs::read_dir(work)? {
        let entry = entry?;
        let name = entry.file_name();
        if entry.file_type()?.is_file()
            && (name.to_string_lossy().starts_with("lab-")
                || [
                    "BUCK",
                    ".buckconfig",
                    ".buckroot",
                    "reindeer.toml",
                    "MODULE.bazel",
                    "MODULE.bazel.lock",
                    "process_wrapper_bin",
                    "process_wrapper.BUILD.bazel",
                    "Cargo.toml",
                    "Cargo.lock",
                    "cargo-bazel-lock.json",
                    "stale-cargo-bazel-lock.json",
                    "rust-toolchain.BUILD.bazel",
                    "BUILD.bazel",
                ]
                .iter()
                .any(|n| name == *n))
        {
            fs::copy(entry.path(), output.join(name))?;
        }
    }
    for name in ["toolchains", "fixups"] {
        if work.join(name).is_dir() {
            copy_tree(&work.join(name), &output.join(name))?;
        }
    }
    for name in ["consumer", "answer"] {
        for file in ["BUILD.bazel", "Cargo.toml", "Cargo.lock"] {
            if work.join(name).join(file).is_file() {
                fs::create_dir_all(output.join(name))?;
                fs::copy(work.join(name).join(file), output.join(name).join(file))?;
            }
        }
    }
    Ok(())
}

pub fn prefetch(session: &mut Session, setup: &Setup, request: &BuildRequest) -> Result<()> {
    ensure!(
        matches!(
            request.adapter,
            Adapter::Buck2 | Adapter::Bazel | Adapter::BazelRulesRs
        ),
        "The adapter is not Buck2 or Bazel"
    );
    ensure!(
        !request.offline,
        "Prefetch must explicitly permit network access"
    );
    ensure!(
        request.target == setup.target,
        "The native builder target differs from setup"
    );
    ensure!(
        matches!(request.profile.as_str(), "dev" | "debug" | "release"),
        "Unsupported native builder profile"
    );
    let cache = cache_root(setup, request)?;
    let work = cache.join("project");
    let output = prepare(session, setup, request, &work, false)?;
    successful(&output, "Native build-file generation")?;
    match request.adapter {
        Adapter::Buck2 => {
            let mut vendor = reindeer(setup, request, &work, false)?;
            vendor.args(["vendor", "--locked"]);
            successful(
                &session.run("buck2-reindeer-vendor", &mut vendor)?,
                "Reindeer vendor",
            )?;
            let mut generate = reindeer(setup, request, &work, false)?;
            generate.arg("buckify");
            successful(
                &session.run("buck2-reindeer-buckify", &mut generate)?,
                "Reindeer buckify",
            )?;
            successful(
                &bind_buck_libraries(session, setup, request, &work, false)?,
                "Reindeer binary/library target binding",
            )?;
        }
        Adapter::BazelRulesRs => {
            let targets: Targets =
                serde_json::from_slice(&fs::read(work.join("lab-targets.json"))?)?;
            let labels: BTreeSet<String> = targets
                .build
                .into_iter()
                .chain(targets.test)
                .chain(targets.binary)
                .collect();
            let mut build = bazel(setup, request, &work, false)?;
            build.arg("build");
            let control_revision = matches!(
                request.revision.as_str(),
                "compile-failure" | "invalid-dependency" | "stale-generation" | "timeout"
            );
            if request.control.is_some() || control_revision {
                build.arg("--nobuild");
            }
            build
                .arg(format!(
                    "--repository_cache={}",
                    cache.join("repository-cache").display()
                ))
                .args(&labels);
            successful(
                &session.run("bazel-rules-rs-fetch", &mut build)?,
                "rules_rs dependency fetch",
            )?;
            let mut frozen = bazel(setup, request, &work, false)?;
            frozen
                .arg("build")
                .arg("--nobuild")
                .arg(format!(
                    "--repository_cache={}",
                    cache.join("repository-cache").display()
                ))
                .arg("--lockfile_mode=error")
                .args(&labels);
            successful(
                &session.run("bazel-rules-rs-freeze-module-lock", &mut frozen)?,
                "rules_rs module lock",
            )?;
            ensure!(
                work.join("MODULE.bazel.lock").is_file(),
                "rules_rs did not preserve its module lockfile"
            );
        }
        Adapter::Bazel => {
            let targets: Targets =
                serde_json::from_slice(&fs::read(work.join("lab-targets.json"))?)?;
            let labels: BTreeSet<String> = targets
                .build
                .into_iter()
                .chain(targets.test)
                .chain(targets.binary)
                .collect();
            let home = format!("--action_env=HOME={}", request.state.join("home").display());
            let cargo_home = format!("--action_env=CARGO_HOME={}", setup.cargo_home.display());
            let repo_home = format!("--repo_env=HOME={}", request.state.join("home").display());
            let repo_cargo_home = format!("--repo_env=CARGO_HOME={}", setup.cargo_home.display());
            let library_path = "--action_env=LIBRARY_PATH=/nix/store/0ky902fxkz0zkr9b0j6rbxwfb4jpgp8a-libiconv-115.100.1/lib".to_string();
            let mut vendor = bazel(setup, request, &work, false)?;
            vendor
                .arg("vendor")
                .arg(&home)
                .arg(&cargo_home)
                .arg(&repo_home)
                .arg(&repo_cargo_home)
                .arg(&library_path)
                .arg(format!("--vendor_dir={}", cache.join("vendor").display()))
                .arg(format!(
                    "--repository_cache={}",
                    cache.join("repository-cache").display()
                ))
                .args(&labels);
            successful(&session.run("bazel-vendor", &mut vendor)?, "Bazel vendor")?;
            let mut frozen = bazel(setup, request, &work, false)?;
            frozen
                .env("CARGO_BAZEL_REPIN", "false")
                .arg("vendor")
                .arg(&library_path)
                .arg(format!("--vendor_dir={}", cache.join("vendor").display()))
                .arg(format!(
                    "--repository_cache={}",
                    cache.join("repository-cache").display()
                ))
                .args(&labels);
            successful(
                &session.run("bazel-freeze-module-lock", &mut frozen)?,
                "Bazel module lock",
            )?;
            ensure!(
                work.join("MODULE.bazel.lock").is_file(),
                "Bazel did not preserve its module lockfile"
            );
            ensure!(
                !fs::read(work.join("cargo-bazel-lock.json"))?.is_empty(),
                "Crate Universe did not generate its lockfile"
            );
        }
        _ => unreachable!(),
    }
    preserve_generated(&work, &request.evidence)?;
    write_json(&cache.join("inputs.json"), &graph_identity(setup, request)?)?;
    write_json(
        &request.evidence.join("prefetch.json"),
        &json!({"cache": cache, "network": "explicit prefetch", "compiler": setup.toolchain}),
    )?;
    Ok(())
}

pub fn build(session: &mut Session, setup: &Setup, request: &BuildRequest) -> Result<BuildResult> {
    ensure!(
        request.offline,
        "Native validation must disable network access"
    );
    if !matches!(
        request.adapter,
        Adapter::Buck2 | Adapter::Bazel | Adapter::BazelRulesRs
    ) {
        bail!("The adapter is not Buck2, Bazel, or rules_rs");
    }
    if request.target != setup.target
        || !matches!(request.profile.as_str(), "dev" | "debug" | "release")
    {
        return Ok(BuildResult {
            outcome: Outcome::Unsupported,
            products: vec![],
            tests_passed: false,
            native_report: json!({}),
            reuse: json!({}),
            detail: "The native target or profile is unsupported".into(),
        });
    }
    if request.adapter == Adapter::BazelRulesRs
        && request.control.as_deref() == Some("stale-generation")
    {
        return Ok(BuildResult {
            outcome: Outcome::Unsupported,
            products: vec![],
            tests_passed: false,
            native_report: json!({
                "control": "stale-generation",
                "reason": "The Bazel module lock accepts each generated-input mutation."
            }),
            reuse: json!({}),
            detail: "The rules_rs arm has no stale-generation control.".into(),
        });
    }
    let mut prerequisites = vec![
        "buck-bazel-python",
        "buck-bazel-generator",
        "buck-bazel-network-isolation",
        "buck-bazel-runtime-env",
        "buck-bazel-shell",
        "buck-bazel-cc",
        if request.adapter == Adapter::BazelRulesRs {
            "bazel"
        } else {
            request.adapter.name()
        },
    ];
    prerequisites.push("buck-bazel-cc-linker");
    prerequisites.push(if request.adapter == Adapter::Buck2 {
        "reindeer"
    } else {
        "cargo-bazel"
    });
    if cfg!(target_os = "linux") {
        prerequisites.push("buck-bazel-ip");
    }
    if request.adapter == Adapter::Buck2 {
        prerequisites.extend([
            "buck-bazel-c-compiler",
            "buck-bazel-cxx",
            "buck-bazel-linker",
            "buck-bazel-archiver",
            "buck-bazel-cxx-utilities",
            "buck-bazel-llvm-link",
            "buck-bazel-lld",
        ]);
    }
    if request.adapter == Adapter::Buck2
        && !setup
            .sources
            .get("buck2-prelude")
            .is_some_and(|path| path.is_dir())
    {
        return Ok(BuildResult {
            outcome: Outcome::Unavailable,
            products: vec![],
            tests_passed: false,
            native_report: json!({}),
            reuse: json!({}),
            detail: "The pinned Buck2 prelude is absent".into(),
        });
    }
    for name in prerequisites {
        if let Err(error) = tool(setup, name) {
            return Ok(BuildResult {
                outcome: Outcome::Unavailable,
                products: vec![],
                tests_passed: false,
                native_report: json!({}),
                reuse: json!({}),
                detail: error.to_string(),
            });
        }
    }
    if let Some(control) = request.control.as_deref() {
        ensure!(
            [
                "compile-failure",
                "invalid-dependency",
                "stale-generation",
                "timeout"
            ]
            .contains(&control),
            "Unsupported native builder control: {control}"
        );
    }
    fs::create_dir_all(&request.state)?;
    let mut isolation = command(setup, request, tool(setup, "buck-bazel-python")?, true)?;
    isolation.args(["-c", "pass"]);
    let isolation = session.run("native-builder-network-isolation", &mut isolation)?;
    if isolation.status != ProcessStatus::Success {
        return Ok(BuildResult {
            outcome: Outcome::Unavailable,
            products: vec![],
            tests_passed: false,
            native_report: json!({"network_isolation": isolation}),
            reuse: json!({}),
            detail: "The host cannot apply the required network policy".into(),
        });
    }
    let cache = cache_root(setup, request)?;
    let work = request.state.join("project");
    let output = prepare(session, setup, request, &work, true)?;
    if output.status != ProcessStatus::Success {
        return failed_request(
            request,
            &output,
            "generation",
            json!({"phase": "generation"}),
            &cache,
        );
    }
    // Cargo checks the immutable package checksums. It does not compile products.
    let mut verify = command(setup, request, &setup.toolchain.join("bin/cargo"), true)?;
    verify
        .current_dir(&work)
        .args(["vendor", "--locked", "--offline"])
        .arg(request.state.join("checksum-inputs"));
    let output = session.run("native-builder-locked-input-check", &mut verify)?;
    if output.status != ProcessStatus::Success {
        return failed_request(
            request,
            &output,
            "locked-input-check",
            json!({"phase": "cargo vendor checksum verification"}),
            &cache,
        );
    }
    if !cache.join("inputs.json").is_file() {
        return Ok(BuildResult {
            outcome: Outcome::Unavailable,
            products: vec![],
            tests_passed: false,
            native_report: json!({"cache": cache}),
            reuse: json!({}),
            detail: "Prefetch is absent for this dependency graph and compiler".into(),
        });
    }
    let expected = graph_identity(setup, request)?;
    let recorded: Value = serde_json::from_slice(&fs::read(cache.join("inputs.json"))?)?;
    ensure!(
        recorded == expected,
        "The prefetched graph identity does not match the request"
    );
    match request.adapter {
        Adapter::Buck2 => {
            let mut generate = reindeer(setup, request, &work, true)?;
            generate.arg("buckify");
            let output = session.run("buck2-reindeer-buckify", &mut generate)?;
            if output.status != ProcessStatus::Success {
                return failed_request(request, &output, "reindeer-buckify", json!({}), &cache);
            }
            let output = bind_buck_libraries(session, setup, request, &work, true)?;
            if output.status != ProcessStatus::Success {
                return failed_request(request, &output, "generation", json!({}), &cache);
            }
        }
        Adapter::Bazel | Adapter::BazelRulesRs => {
            fs::copy(
                cache.join("project").join("MODULE.bazel.lock"),
                work.join("MODULE.bazel.lock"),
            )?;
            if request.adapter == Adapter::Bazel {
                fs::copy(
                    cache.join("project").join("cargo-bazel-lock.json"),
                    work.join("cargo-bazel-lock.json"),
                )?;
                copy_tree(&cache.join("vendor"), &request.state.join("bazel-vendor"))?;
            } else {
                fs::create_dir_all(request.state.join("bazel-vendor"))?;
            }
        }
        _ => unreachable!(),
    }
    if request.control.as_deref() == Some("stale-generation") {
        // Preserve stale generated inputs, then ask the pinned builder to reject them.
        // The package sources and Cargo lockfile remain unchanged.
        match request.adapter {
            Adapter::Buck2 => {
                let path = work.join("BUCK");
                let text = fs::read_to_string(&path)?;
                let lock: toml::Value =
                    toml::from_str(&fs::read_to_string(request.source.join("Cargo.lock"))?)?;
                let selected = lock["package"]
                    .as_array()
                    .context("The Cargo lockfile has no package list")?
                    .iter()
                    .find(|package| package["name"].as_str() == Some("itoa"))
                    .and_then(|package| package["version"].as_str())
                    .context("The Cargo lockfile does not select itoa")?;
                let (changed, marker, replacements) = stale_buck_inputs(&text, selected)?;
                fs::write(&path, &changed)?;
                write_json(
                    &work.join("lab-stale-generation.json"),
                    &json!({
                        "schema": 1, "file": path, "selected_version": selected, "diagnostic_marker": marker,
                        "replacements": replacements, "original_blake3": blake3::hash(text.as_bytes()).to_hex().to_string(),
                        "stale_blake3": blake3::hash(changed.as_bytes()).to_hex().to_string()
                    }),
                )?;
            }
            Adapter::Bazel => {
                let path = work.join("cargo-bazel-lock.json");
                let mut stale: Value = serde_json::from_slice(&fs::read(&path)?)?;
                let original = stale["checksum"]
                    .as_str()
                    .context("The Crate Universe lockfile checksum is absent")?
                    .to_owned();
                let invalid = "0".repeat(64);
                ensure!(
                    original != invalid,
                    "The Crate Universe lockfile already has the stale control checksum"
                );
                stale["checksum"] = json!(invalid);
                write_json(&path, &stale)?;
                write_json(
                    &work.join("lab-stale-generation.json"),
                    &json!({
                        "schema": 1, "file": path, "field": "checksum", "original": original,
                        "stale": invalid, "diagnostic_marker": "out of date"
                    }),
                )?;
            }
            Adapter::BazelRulesRs => {
                bail!("The rules_rs arm has no stale-generation control");
            }
            _ => unreachable!(),
        }
    }
    arm_timeout_control(request, &work)?;
    preserve_generated(&work, &request.evidence)?;
    write_json(
        &request.evidence.join("effective-settings.json"),
        &json!({
            "compiler": setup.toolchain, "target": request.target, "profile": request.profile, "features": request.features,
            "network": "disabled by host network isolation", "remote_cache": false, "remote_execution": false,
            "state": request.state, "prefetch": cache, "fresh": request.fresh,
            "timeout_control_receipt": request.control.as_deref() == Some("timeout"),
            "module_lockfile_mode": if request.adapter == Adapter::Bazel && request.control.as_deref() == Some("stale-generation") { "update for native stale-digest evaluation" } else { "error" },
            "manifest_override": if request.adapter == Adapter::Buck2 { "Dev dependencies become normal dependencies only in the generated manifest. Reindeer needs this test dependency closure" } else { "none" },
            "daemon": if request.adapter == Adapter::Buck2 { "private in-process Buck daemon" } else { "private Bazel batch process" },
            "sandbox": if cfg!(target_os="linux") { "user and network namespaces" } else { "Darwin Seatbelt network policy" },
            "native_tool_path": native_runtime_path(setup)?,
            "cxx_toolchain": setup.identities.get("buck-bazel-cxx-toolchain"),
            "test_runtime": setup.identities.get("buck-bazel-test-runtime"),
            "test_shell": setup.tools.get("buck-bazel-shell"),
            "c_linker": setup.tools.get("buck-bazel-cc-linker"),
            "buck_test_execution": if request.adapter == Adapter::Buck2 {
                json!({"toolchain": "toolchains//:remote_test_execution", "profiles": {},
                       "default_profile": null, "default_run_as_bundle": false})
            } else { Value::Null },
            "bazel_execution": if bazel_family(request.adapter) {
                json!({
                    "target_action_environment": {"PATH": native_runtime_path(setup)?},
                    "exec_action_environment": {"PATH": native_runtime_path(setup)?},
                    "exec_environment_api": "--host_action_env",
                    "c_driver": setup.tools.get("buck-bazel-cc"),
                    "c_linker": setup.tools.get("buck-bazel-cc-linker"),
                    "shell": setup.tools.get("buck-bazel-shell")
                })
            } else { Value::Null },
            "test_environment": {"PATH": native_runtime_path(setup)?, "USER": "compiler-lab"}
        }),
    )?;
    let targets: Targets = serde_json::from_slice(&fs::read(work.join("lab-targets.json"))?)?;
    ensure!(
        !targets.binary.is_empty() && !targets.test.is_empty() && !targets.build.is_empty(),
        "The generated native target set is empty"
    );
    match request.adapter {
        Adapter::Buck2 => build_buck(session, setup, request, &work, &cache, &targets),
        Adapter::Bazel | Adapter::BazelRulesRs => {
            build_bazel(session, setup, request, &work, &cache, &targets)
        }
        _ => unreachable!(),
    }
}

fn buck_report(path: &Path, targets: &[String]) -> Result<Value> {
    let report: Value = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        report["success"].as_bool() == Some(true),
        "The Buck build report does not declare success"
    );
    ensure!(
        report["trace_id"].as_str().is_some() && report["project_root"].as_str().is_some(),
        "Unsupported Buck build report format"
    );
    let results = report["results"]
        .as_object()
        .context("The Buck report has no results map")?;
    for target in targets {
        let label = format!("root{target}");
        let entry = results
            .get(&label)
            .with_context(|| format!("The Buck report omits target {label}"))?;
        ensure!(
            entry["success"].as_str() == Some("SUCCESS"),
            "The Buck target did not succeed: {label}"
        );
        let configured = entry["configured"]
            .as_object()
            .context("Unsupported Buck configured report")?;
        ensure!(
            !configured.is_empty(),
            "The Buck target has no configuration"
        );
        for configuration in configured.values() {
            ensure!(
                configuration["success"].as_str() == Some("SUCCESS"),
                "The Buck configuration did not succeed"
            );
        }
    }
    Ok(report)
}

fn buck_test_results(value: &Value, passed: &mut Vec<Value>) -> Result<()> {
    match value {
        Value::Object(map) => {
            if let Some(result) = map.get("test_result").or_else(|| map.get("TestResult")) {
                match result["status"].as_str() {
                    Some("PASS") => passed.push(result.clone()),
                    Some("LISTING_SUCCESS") => {}
                    Some(other) => bail!("The Buck test result is not PASS: {other}"),
                    None if result["status"].as_u64() == Some(1) => passed.push(result.clone()),
                    None if result["status"].as_u64() == Some(9) => {}
                    None => bail!("Unsupported Buck test result format"),
                }
            }
            for child in map.values() {
                buck_test_results(child, passed)?;
            }
        }
        Value::Array(values) => {
            for child in values {
                buck_test_results(child, passed)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn build_buck(
    session: &mut Session,
    setup: &Setup,
    request: &BuildRequest,
    work: &Path,
    cache: &Path,
    targets: &Targets,
) -> Result<BuildResult> {
    let mut reports = Vec::new();
    let mut products = Vec::new();
    let mut local_compiler_execution = false;
    let mut passed = Vec::new();
    for (phase, labels) in [("build", &targets.build), ("test", &targets.test)] {
        let report_path = request.evidence.join(format!("{phase}-report.json"));
        let event_path = request.evidence.join(format!("{phase}-events.pb"));
        let mut cmd = buck(setup, request, work, true)?;
        cmd.arg(phase)
            .args(labels)
            .arg("--local-only")
            .arg("--no-remote-cache")
            .arg("--num-threads=2")
            .arg("--build-report")
            .arg(&report_path)
            .arg("--event-log")
            .arg(&event_path);
        if phase == "build" {
            cmd.arg("--show-full-json-output");
        }
        let output = session.run(&format!("buck2-{phase}"), &mut cmd)?;
        if output.status != ProcessStatus::Success {
            let native = fs::read(&report_path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            return failed_request(
                request,
                &output,
                phase,
                json!({"report": native, "events": event_path}),
                cache,
            );
        }
        let report = buck_report(&report_path, labels)?;
        if phase == "build" {
            let outputs: BTreeMap<String, String> =
                serde_json::from_str(&output.stdout).context("Unsupported Buck output map")?;
            for label in &targets.binary {
                let path = outputs
                    .get(&format!("root{label}"))
                    .context("The Buck output map omits a binary target")?;
                let path = PathBuf::from(path);
                ensure!(
                    path.is_file() && path.starts_with(work.join("buck-out")),
                    "The Buck product is outside private output state"
                );
                products.push(path);
            }
        }
        let action_path = request.evidence.join(format!("{phase}-what-ran.tsv"));
        let mut actions = buck(setup, request, work, true)?;
        actions
            .args([
                "log",
                "what-ran",
                "--format=tabulated",
                "--skip-cache-hits",
                "--skip-remote-executions",
            ])
            .arg(&event_path);
        successful(
            &session.run_to_file("buck2-local-actions", &mut actions, &action_path)?,
            "Buck local action log",
        )?;
        for line in BufReader::new(File::open(&action_path)?).lines() {
            let line = line?;
            let fields: Vec<_> = line.splitn(4, '\t').collect();
            if fields.len() == 4 && fields[2] == "local" && fields[3].contains("rustc") {
                local_compiler_execution = true;
            }
        }
        if phase == "test" {
            let events_json = request.evidence.join("test-events.jsonl");
            let mut show = buck(setup, request, work, true)?;
            show.args(["log", "show"]).arg(&event_path);
            successful(
                &session.run_to_file("buck2-test-events", &mut show, &events_json)?,
                "Buck test events",
            )?;
            for value in
                serde_json::Deserializer::from_reader(File::open(events_json)?).into_iter::<Value>()
            {
                buck_test_results(&value?, &mut passed)?;
            }
        }
        reports.push(report);
    }
    ensure!(
        passed.len() >= targets.test.len(),
        "The Buck event log does not prove every requested test target"
    );
    for label in &targets.test {
        let name = label
            .rsplit(':')
            .next()
            .context("The Buck test label is invalid")?;
        ensure!(
            passed
                .iter()
                .any(|result| result.to_string().contains(name)),
            "The Buck event log omits test {label}"
        );
    }
    let cold = request.fresh || request.revision == "cold";
    let outcome = if cold && !local_compiler_execution {
        Outcome::Unverified
    } else {
        Outcome::Pass
    };
    let metrics: Vec<_> = reports
        .iter()
        .filter_map(|report| report.get("build_metrics"))
        .collect();
    Ok(BuildResult { outcome, products, tests_passed: true,
        native_report: json!({"format": "buck2-build-report", "reports": reports, "test_results": passed, "local_compiler_execution": local_compiler_execution}),
        reuse: json!({"granularity": "Buck action graph and on-disk artifacts", "daemon_memory_reused": false, "local_compiler_execution": local_compiler_execution, "native_metrics": metrics}),
        detail: "Pinned Buck Rust targets and test events. The common campaign checks all executable products".into() })
}

fn bep(path: &Path, test_targets: &[String]) -> Result<Value> {
    let mut finished = false;
    let mut summaries = BTreeMap::new();
    let mut count = 0_u64;
    let mut metrics = Value::Null;
    for line in BufReader::new(File::open(path)?).lines() {
        let event: Value = serde_json::from_str(&line?)?;
        ensure!(
            event["id"].is_object(),
            "Unsupported Bazel BEP event format"
        );
        if let Some(result) = event.get("finished") {
            // Protobuf JSON omits the numeric zero in Bazel SUCCESS exit codes.
            let exit = &result["exitCode"];
            let success = match exit.get("code") {
                Some(code) => code.as_i64() == Some(0),
                None => exit["name"].as_str() == Some("SUCCESS"),
            };
            ensure!(
                success
                    && exit
                        .get("name")
                        .is_none_or(|name| name.as_str() == Some("SUCCESS"))
                    && result
                        .get("overallSuccess")
                        .is_none_or(|value| value.as_bool() == Some(true)),
                "The Bazel BEP reports a failed build"
            );
            finished = true;
        }
        if let Some(native) = event.get("buildMetrics") {
            metrics = native.clone();
        }
        if let Some(summary) = event.get("testSummary") {
            let label = event["id"]["testSummary"]["label"]
                .as_str()
                .context("The Bazel test summary has no target label")?;
            ensure!(
                summary["overallStatus"].as_str() == Some("PASSED"),
                "The Bazel test did not pass: {label}"
            );
            let runs = summary["totalRunCount"].as_u64().or_else(|| {
                summary["totalRunCount"]
                    .as_str()
                    .and_then(|s| s.parse().ok())
            });
            ensure!(
                runs.is_some_and(|n| n > 0),
                "The Bazel test summary has no actual test run"
            );
            summaries.insert(label.to_owned(), summary.clone());
        }
        count += 1;
    }
    ensure!(
        finished,
        "The Bazel BEP lacks a successful build-finished event"
    );
    for target in test_targets {
        ensure!(
            summaries.contains_key(target),
            "The Bazel BEP omits test target {target}"
        );
    }
    Ok(
        json!({"format": "bazel-bep-json", "event_count": count, "test_summaries": summaries, "native_metrics": metrics}),
    )
}

fn bazel_local_execution(path: &Path) -> Result<bool> {
    let mut executed = false;
    for entry in serde_json::Deserializer::from_reader(File::open(path)?).into_iter::<Value>() {
        let entry = entry?;
        let entries = match &entry {
            Value::Array(values) => values.as_slice(),
            _ => std::slice::from_ref(&entry),
        };
        for spawn in entries {
            let args = spawn["commandArgs"]
                .as_array()
                .context("Unsupported Bazel execution log format")?;
            let compiler = args
                .iter()
                .filter_map(Value::as_str)
                .any(|s| s.ends_with("/rustc") || s == "rustc");
            let runner = spawn["runner"]
                .as_str()
                .context("The Bazel execution log has no runner")?;
            if compiler
                && matches!(
                    runner,
                    "linux-sandbox"
                        | "darwin-sandbox"
                        | "processwrapper-sandbox"
                        | "local"
                        | "standalone"
                )
                && spawn["cacheHit"].as_bool() != Some(true)
                && spawn["exitCode"].as_i64().unwrap_or(0) == 0
            {
                executed = true;
            }
        }
    }
    Ok(executed)
}

fn build_bazel(
    session: &mut Session,
    setup: &Setup,
    request: &BuildRequest,
    work: &Path,
    cache: &Path,
    targets: &Targets,
) -> Result<BuildResult> {
    let mut reports = Vec::new();
    let mut executed = false;
    let phases: &[(&str, &Vec<String>)] = if request.project == "compiler-lab" {
        &[("build", &targets.build)]
    } else {
        &[("build", &targets.build), ("test", &targets.test)]
    };
    for &(phase, labels) in phases {
        let report_path = request.evidence.join(format!("{phase}.bep.jsonl"));
        let actions_path = request.evidence.join(format!("{phase}.execution.json"));
        let mut cmd = bazel(setup, request, work, true)?;
        cmd.arg(phase)
            .arg("--action_env=LIBRARY_PATH=/nix/store/0ky902fxkz0zkr9b0j6rbxwfb4jpgp8a-libiconv-115.100.1/lib");
        bazel_options(&mut cmd, setup, request, cache, true)?;
        cmd.arg(format!("--build_event_json_file={}", report_path.display()))
            .arg(format!(
                "--execution_log_json_file={}",
                actions_path.display()
            ))
            .arg("--execution_log_sort=false")
            .arg("--test_output=all")
            .arg("--nocache_test_results")
            .args(labels);
        if request.control.as_deref() == Some("timeout") {
            cmd.arg("--sandbox_debug");
        }
        let output = session.run(&format!("bazel-{phase}"), &mut cmd)?;
        if output.status != ProcessStatus::Success {
            return failed_request(
                request,
                &output,
                phase,
                json!({"bep": report_path, "execution_log": actions_path}),
                cache,
            );
        }
        reports.push(bep(
            &report_path,
            if phase == "test" { &targets.test } else { &[] },
        )?);
        executed |= bazel_local_execution(&actions_path)?;
    }
    let mut products = Vec::new();
    for target in &targets.binary {
        let mut query = bazel(setup, request, work, true)?;
        query.arg("cquery");
        bazel_options(&mut query, setup, request, cache, true)?;
        query.arg(target).arg("--output=files");
        let output = session.run("bazel-product-query", &mut query)?;
        successful(&output, "Bazel product query")?;
        for line in output.stdout.lines().filter(|s| !s.is_empty()) {
            let path = work.join(line).canonicalize()?;
            ensure!(
                path.is_file()
                    && (path.starts_with(request.state.join("bazel-output"))
                        || path.starts_with(cache.join("bazel-output"))),
                "The Bazel product is outside private output state"
            );
            products.push(path);
        }
    }
    ensure!(
        !products.is_empty(),
        "Bazel did not return executable products"
    );
    let outcome = if (request.fresh || request.revision == "cold") && !executed {
        Outcome::Unverified
    } else {
        Outcome::Pass
    };
    let metrics: Vec<_> = reports
        .iter()
        .filter_map(|report| report.get("native_metrics"))
        .collect();
    Ok(BuildResult { outcome, products, tests_passed: true,
        native_report: json!({"reports": reports, "local_compiler_execution": executed}),
        reuse: json!({"granularity": "Bazel action cache and output artifacts", "server_memory_reused": false, "local_compiler_execution": executed, "native_metrics": metrics}),
        detail: "Pinned Bazel Rust targets, BEP, and native action logs. The common campaign checks all executable products".into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_manifests_include_nested_target_packages() -> Result<()> {
        let temporary = tempfile::tempdir()?;
        let root = temporary.path();
        let package = Path::new("packages/target/Cargo.toml");
        let manifest = b"[workspace]\nresolver = '2'\n";
        for relative in [package, Path::new("target/generated/Cargo.toml")] {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, manifest)?;
        }
        let mut files = BTreeMap::new();
        collect_manifests(root, root, &mut files)?;
        let digest = blake3::hash(manifest).to_hex().to_string();
        assert_eq!(files, BTreeMap::from([(package.to_owned(), digest)]));
        Ok(())
    }

    fn optional_native_setup() -> Result<Setup> {
        let path = std::env::var_os("COMPILER_LAB_NATIVE_SETUP")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(".tools/build-system/setup.json"));
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }

    fn native_test_request(root: &Path, adapter: Adapter, target: &str) -> BuildRequest {
        BuildRequest {
            adapter,
            source: root.into(),
            state: root.join("state"),
            evidence: root.join("evidence"),
            project: "native-runtime-regression".into(),
            revision: "cold".into(),
            profile: "release".into(),
            features: vec![],
            target: target.into(),
            offline: false,
            fresh: true,
            control: None,
        }
    }

    #[test]
    #[ignore = "Needs completed optional Buck2 setup with its pinned C++ tools"]
    fn declared_cpp_driver_links_and_executes_standard_library_program() -> Result<()> {
        let setup = optional_native_setup()?;
        let temp = tempfile::tempdir()?;
        let request = native_test_request(temp.path(), Adapter::Buck2, &setup.target);
        let source = temp.path().join("driver.cc");
        let product = temp.path().join("driver");
        fs::write(
            &source,
            "#include <iostream>\nint main() { std::cout << \"native-cxx-ready\\n\"; }\n",
        )?;
        let mut compiler = command(&setup, &request, tool(&setup, "buck-bazel-cxx")?, false)?;
        compiler.arg(&source).arg("-o").arg(&product);
        if cfg!(target_os = "linux") {
            compiler.arg("-fuse-ld=lld");
        }
        let output = compiler.output()?;
        ensure!(
            output.status.success(),
            "Declared C++ compile/link failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new(product).output()?;
        ensure!(output.status.success(), "Declared C++ product failed");
        assert_eq!(output.stdout, b"native-cxx-ready\n");
        Ok(())
    }

    #[test]
    #[ignore = "Needs completed optional Buck2 or Bazel setup with its pinned test runtime"]
    fn declared_test_runtime_executes_bash_and_test_runner_utilities() -> Result<()> {
        let setup = optional_native_setup()?;
        let temp = tempfile::tempdir()?;
        let request = native_test_request(temp.path(), Adapter::Bazel, &setup.target);
        let mut runtime = command(
            &setup,
            &request,
            tool(&setup, "buck-bazel-runtime-env")?,
            false,
        )?;
        runtime
            .args([
                "bash",
                "-c",
                r#"
set -euo pipefail
mkdir -p "$1/data"
printf 'native-runtime-ready\n' > "$1/data/value"
sed -E 's/native-runtime/runtime/' "$1/data/value" | grep -qx 'runtime-ready'
find "$1/data" -type f | sort | grep -q '/value$'
test "$(stat -c %s "$1/data/value")" -gt 0
file -b --mime-type "$1/data/value" | grep -q '^text/'
zip -q "$1/output.zip" "$1/data/value"
# The pinned ps cannot read the default TIME column without an entitlement.
ps -p $$ -o pid= >/dev/null
cat "$1/data/value"
"#,
                "runtime-regression",
            ])
            .arg(temp.path());
        let output = runtime.output()?;
        ensure!(
            output.status.success(),
            "Declared test runtime failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"native-runtime-ready\n");
        Ok(())
    }

    #[test]
    #[ignore = "Needs completed optional native setup with the pinned C compiler and linker"]
    fn declared_c_driver_links_with_its_fixed_runtime_path() -> Result<()> {
        let setup = optional_native_setup()?;
        let temp = tempfile::tempdir()?;
        let request = native_test_request(temp.path(), Adapter::Bazel, &setup.target);
        let source = temp.path().join("linker.c");
        let product = temp.path().join("linker");
        fs::write(
            &source,
            "#include <stdio.h>\nint main(void) { puts(\"native-c-linker-ready\"); }\n",
        )?;
        let mut compiler = command(&setup, &request, tool(&setup, "buck-bazel-cc")?, false)?;
        let output = compiler.arg(source).arg("-o").arg(&product).output()?;
        ensure!(
            output.status.success(),
            "Declared C link failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new(product).output()?;
        ensure!(output.status.success(), "Declared C product failed");
        assert_eq!(output.stdout, b"native-c-linker-ready\n");
        Ok(())
    }

    #[test]
    #[ignore = "Needs completed optional Bazel setup and COMPILER_LAB_BAZEL_PREFETCH_CACHE"]
    fn bazel_exec_process_wrapper_links_and_executes_offline() -> Result<()> {
        let setup = optional_native_setup()?;
        let cache = PathBuf::from(
            std::env::var_os("COMPILER_LAB_BAZEL_PREFETCH_CACHE")
                .context("The Bazel prefetch cache path is absent")?,
        );
        let temp = tempfile::tempdir()?;
        let mut request = native_test_request(temp.path(), Adapter::Bazel, &setup.target);
        request.offline = true;
        let work = request.state.join("project");
        copy_tree(&cache.join("project"), &work)?;
        copy_tree(&cache.join("vendor"), &request.state.join("bazel-vendor"))?;
        let package = work.join("lab-bootstrap-regression");
        fs::create_dir_all(&package)?;
        let shell = tool(&setup, "buck-bazel-shell")?.display().to_string();
        let action = format!(
            "$(location @rules_rust//util/process_wrapper:process_wrapper) -- {shell} -c 'printf \"native-exec-linker-ready\\n\"' > $@"
        );
        fs::write(
            package.join("BUILD.bazel"),
            format!(
                "genrule(name = \"ready\", outs = [\"ready.txt\"], tools = [\"@rules_rust//util/process_wrapper:process_wrapper\"], cmd = {})\n",
                serde_json::to_string(&action)?
            ),
        )?;
        let log = temp.path().join("bootstrap.execution.json");
        let mut build = bazel(&setup, &request, &work, true)?;
        build.arg("build");
        bazel_options(&mut build, &setup, &request, &cache, true)?;
        let output = build
            .arg(format!("--execution_log_json_file={}", log.display()))
            .arg("--execution_log_sort=false")
            .arg("//lab-bootstrap-regression:ready")
            .output()?;
        ensure!(
            output.status.success(),
            "Bazel exec bootstrap failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            fs::read(work.join("bazel-bin/lab-bootstrap-regression/ready.txt"))?,
            b"native-exec-linker-ready\n"
        );
        let mut bootstrap_executed = false;
        for entry in serde_json::Deserializer::from_reader(File::open(log)?).into_iter::<Value>() {
            let entry = entry?;
            let entries = match &entry {
                Value::Array(values) => values.as_slice(),
                _ => std::slice::from_ref(&entry),
            };
            for spawn in entries {
                let label = spawn["targetLabel"].as_str().unwrap_or("");
                if !label.ends_with("//util/process_wrapper:process_wrapper")
                    || spawn["mnemonic"] != "Rustc"
                {
                    continue;
                }
                let environment = spawn["environmentVariables"]
                    .as_array()
                    .context("The bootstrap action environment is absent")?;
                let path = environment.iter().find(|entry| entry["name"] == "PATH");
                assert_eq!(
                    path.and_then(|entry| entry["value"].as_str()),
                    Some(native_runtime_path(&setup)?)
                );
                assert_eq!(spawn["cacheHit"], false);
                assert_eq!(spawn["exitCode"], 0);
                assert!(matches!(
                    spawn["runner"].as_str(),
                    Some(
                        "linux-sandbox"
                            | "darwin-sandbox"
                            | "processwrapper-sandbox"
                            | "local"
                            | "standalone"
                    )
                ));
                assert!(
                    spawn["listedOutputs"]
                        .as_array()
                        .context("The bootstrap output list is absent")?
                        .iter()
                        .filter_map(Value::as_str)
                        .any(|path| path.split('/').any(|part| part.ends_with("-exec")))
                );
                bootstrap_executed = true;
            }
        }
        ensure!(
            bootstrap_executed,
            "Bazel did not execute the native bootstrap"
        );
        Ok(())
    }

    #[test]
    #[ignore = "Needs the optional build-system Python inputs"]
    fn buck2_identity_checks_native_hashes_build_ids_and_release_binding() {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("nix/build-system-buck-bazel.py");
        let output = Command::new("python3")
            .args(["-c", r#"
import copy
import importlib.util
from pathlib import Path
import struct
import sys
import tempfile

spec = importlib.util.spec_from_file_location("buck_bazel", sys.argv[1])
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

def rejected(function, *args):
    try:
        function(*args)
    except RuntimeError:
        return
    raise AssertionError("Invalid identity was accepted")

revision = "1" * 40
digest = "2" * 64
native_id = bytes(range(16))
build_id = native_id.hex()
verify = module.buck2_runtime_identity
assert verify(f"buck2 {revision}\n", revision, digest) == ("source-revision", revision)
assert verify(f"buck2 2026-10-14-{revision}\n", revision, digest) == ("source-revision", revision)
assert verify(f"buck2 {digest} <exe-hash>\n", revision, digest) == ("exe-hash", digest)
assert verify(f"buck2 {build_id} <build-id>\n", revision, digest, build_id) == ("build-id", build_id)
for version in [
    f"buck2 {'3' * 40}\n",
    f"buck2 2026-10-14-{'3' * 40}\n",
    f"buck2 {'3' * 64} <exe-hash>\n",
    f"buck2 {'3' * 32} <build-id>\n",
    f"buck2 {digest} <unknown>\n",
    f"other {revision}\n",
    f"buck2 {revision}\nextra",
]:
    rejected(verify, version, revision, digest, build_id)
rejected(verify, f"buck2 {build_id} <build-id>\n", revision, digest)

pin = {"release": "2026-10-15", "revision": revision}
metadata = {
    "tag_name": pin["release"],
    "target_commitish": revision,
    "assets": [{"name": "buck2-host.zst", "digest": "sha256:" + digest}],
}
module.buck2_release_binding(metadata, pin, "buck2-host.zst", digest)
for key, value in [("tag_name", "wrong"), ("target_commitish", "3" * 40)]:
    changed = copy.deepcopy(metadata)
    changed[key] = value
    rejected(module.buck2_release_binding, changed, pin, "buck2-host.zst", digest)
for key, value in [("name", "wrong"), ("digest", "sha256:" + "3" * 64)]:
    changed = copy.deepcopy(metadata)
    changed["assets"][0][key] = value
    rejected(module.buck2_release_binding, changed, pin, "buck2-host.zst", digest)

with tempfile.TemporaryDirectory() as directory:
    path = Path(directory) / "object"
    for endian in ["<", ">"]:
        for wide in [False, True]:
            header_size = 64 if wide else 52
            entry_size = 56 if wide else 32
            header = bytearray(header_size)
            header[:6] = b"\x7fELF" + bytes([2 if wide else 1, 1 if endian == "<" else 2])
            struct.pack_into(endian + ("Q" if wide else "I"), header, 32 if wide else 28, header_size)
            struct.pack_into(endian + "HHHH", header, 54 if wide else 42, entry_size, 1, 0, 0)
            note = struct.pack(endian + "III", 4, len(native_id), 3) + b"GNU\0" + native_id
            entry = bytearray(entry_size)
            struct.pack_into(endian + "I", entry, 0, 4)
            struct.pack_into(endian + ("Q" if wide else "I"), entry, 8 if wide else 4, header_size + entry_size)
            struct.pack_into(endian + ("Q" if wide else "I"), entry, 32 if wide else 16, len(note))
            image = header + entry + note
            path.write_bytes(image)
            assert module.native_build_id(path) == build_id
            path.write_bytes(image[:-1])
            rejected(module.native_build_id, path)
    for magic, endian, header_size in [
        (b"\xce\xfa\xed\xfe", "<", 28),
        (b"\xcf\xfa\xed\xfe", "<", 32),
        (b"\xfe\xed\xfa\xce", ">", 28),
        (b"\xfe\xed\xfa\xcf", ">", 32),
    ]:
        header = bytearray(header_size)
        header[:4] = magic
        struct.pack_into(endian + "II", header, 16, 1, 24)
        image = header + struct.pack(endian + "II", 0x1B, 24) + native_id
        path.write_bytes(image)
        assert module.native_build_id(path) == build_id
        path.write_bytes(image[:-1])
        rejected(module.native_build_id, path)
        struct.pack_into(endian + "II", header, 16, 1, 1024 * 1024 + 1)
        path.write_bytes(header)
        rejected(module.native_build_id, path)
    path.write_bytes(b"unknown")
    rejected(module.native_build_id, path)
"#])
            .arg(script)
            .output()
            .expect("Build-system regression coverage needs Python 3");
        assert!(
            output.status.success(),
            "Buck2 identity regression failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn native_graph_excludes_dormant_metadata_packages() {
        let metadata = json!({
            "packages": [
                {"id": "path+file:///app#app@0.1.0", "name": "app", "version": "0.1.0"},
                {"id": "registry+index#used@1.0.0", "name": "used", "version": "1.0.0"},
                {"id": "registry+index#used@2.0.0", "name": "used", "version": "2.0.0"},
                {"id": "registry+index#dormant@1.0.0", "name": "dormant", "version": "1.0.0"}
            ],
            "workspace_members": ["path+file:///app#app@0.1.0"]
        });
        let selected = native_package_ids(
            &metadata,
            "app v0.1.0 (/app)\nused v1.0.0\n[build-dependencies]\nused v2.0.0\nused v1.0.0 (*)\n",
        )
        .unwrap();
        assert_eq!(selected.len(), 3);
        assert!(selected.contains(&"registry+index#used@1.0.0".into()));
        assert!(selected.contains(&"registry+index#used@2.0.0".into()));
        assert!(!selected.contains(&"registry+index#dormant@1.0.0".into()));
        for tree in ["", "app", "unknown v1.0.0", "used v1.0.0"] {
            assert!(native_package_ids(&metadata, tree).is_err());
        }
        let ambiguous = json!({
            "packages": [
                {"id": "registry+index#used@1.0.0", "name": "used", "version": "1.0.0"},
                {"id": "git+source#used@1.0.0", "name": "used", "version": "1.0.0"}
            ],
            "workspace_members": []
        });
        assert!(native_package_ids(&ambiguous, "used v1.0.0").is_err());
    }

    #[test]
    fn buck_rejects_unknown_test_status() {
        let mut passed = vec![];
        assert!(
            buck_test_results(&json!({"test_result": {"status": "UNKNOWN"}}), &mut passed).is_err()
        );
        assert!(passed.is_empty());
    }

    #[test]
    fn buck_listing_is_not_a_test_pass() {
        let mut passed = vec![];
        buck_test_results(
            &json!({"test_result": {"status": "LISTING_SUCCESS"}}),
            &mut passed,
        )
        .unwrap();
        assert!(passed.is_empty());
    }

    #[test]
    fn malformed_bep_cannot_pass() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("bep.jsonl");
        fs::write(&path, "{\"id\":{}}\n").unwrap();
        assert!(bep(&path, &[]).is_err());
        fs::write(&path, "not json\n").unwrap();
        assert!(bep(&path, &[]).is_err());
    }

    #[test]
    fn bazel_bep_accepts_protobuf_default_success_code() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("bep.jsonl");
        for exit in [
            json!({"name": "SUCCESS"}),
            json!({"name": "SUCCESS", "code": 0}),
            json!({"code": 0}),
        ] {
            fs::write(
                &path,
                serde_json::to_vec(&json!({
                    "id": {"buildFinished": {}},
                    "finished": {"overallSuccess": true, "exitCode": exit}
                }))
                .unwrap(),
            )
            .unwrap();
            assert!(bep(&path, &[]).is_ok());
            assert!(bep(&path, &["//consumer:test".into()]).is_err());
        }
    }

    #[test]
    fn bazel_bep_rejects_failed_and_malformed_exit_codes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("bep.jsonl");
        for finished in [
            json!({}),
            json!({"exitCode": {}}),
            json!({"exitCode": {"name": "BUILD_FAILURE"}}),
            json!({"exitCode": {"name": "BUILD_FAILURE", "code": 1}}),
            json!({"exitCode": {"name": "BUILD_FAILURE", "code": 0}}),
            json!({"exitCode": {"name": "SUCCESS", "code": 1}}),
            json!({"exitCode": {"name": "SUCCESS", "code": "0"}}),
            json!({"exitCode": {"name": "SUCCESS", "code": null}}),
            json!({"overallSuccess": false, "exitCode": {"name": "SUCCESS"}}),
        ] {
            fs::write(
                &path,
                serde_json::to_vec(&json!({"id": {"buildFinished": {}}, "finished": finished}))
                    .unwrap(),
            )
            .unwrap();
            assert!(bep(&path, &[]).is_err(), "{finished}");
        }
    }

    #[test]
    fn bazel_cache_hits_do_not_prove_compilation() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("actions.json");
        write_json(&path, &json!({"commandArgs": ["/pinned/bin/rustc"], "runner": "remote cache hit", "cacheHit": true, "exitCode": 0})).unwrap();
        assert!(!bazel_local_execution(&path).unwrap());
    }

    #[test]
    fn bazel_bep_requires_every_test_target() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("bep.jsonl");
        fs::write(
            &path,
            "{\"id\":{\"buildFinished\":{}},\"finished\":{\"exitCode\":{\"code\":0}}}\n",
        )
        .unwrap();
        assert!(bep(&path, &["//consumer:test".into()]).is_err());
    }

    #[test]
    fn failure_classification_preserves_native_timeouts() {
        let mut output = ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: ProcessStatus::Timeout,
            exit_code: None,
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: String::new(),
            stderr: String::new(),
            elapsed_ms: 2000,
        };
        assert_eq!(
            failed(&output, "build", json!({})).outcome,
            Outcome::Timeout
        );
        output.status = ProcessStatus::Failure;
        output.exit_code = Some(1);
        assert_eq!(failed(&output, "build", json!({})).outcome, Outcome::Fail);
    }

    #[test]
    fn buck_report_cannot_omit_requested_targets() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("report.json");
        write_json(&path, &json!({"success": true, "trace_id": "native", "project_root": "/private", "results": {}})).unwrap();
        assert!(buck_report(&path, &["//:product".into()]).is_err());
    }

    #[test]
    fn graph_keys_invalidate_lockfiles_features_and_compilers() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::write(
            source.join("Cargo.toml"),
            "[package]\nname = \"graph\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(source.join("Cargo.lock"), "first lock").unwrap();
        let mut setup = Setup {
            schema: 1,
            root: temp.path().into(),
            sources: BTreeMap::new(),
            tools: BTreeMap::new(),
            identities: BTreeMap::from([("buck-bazel-rustc".into(), "compiler A".into())]),
            cargo_home: temp.path().join("cargo"),
            toolchain: temp.path().join("compiler"),
            target: "host".into(),
        };
        let mut request = BuildRequest {
            adapter: Adapter::Buck2,
            source: source.clone(),
            state: temp.path().join("state"),
            evidence: temp.path().join("evidence"),
            project: "corpus".into(),
            revision: "cold".into(),
            profile: "release".into(),
            features: vec![],
            target: "host".into(),
            offline: true,
            fresh: true,
            control: None,
        };
        let first = cache_root(&setup, &request).unwrap();
        fs::write(source.join("application.rs"), "source edit").unwrap();
        assert_eq!(first, cache_root(&setup, &request).unwrap());
        fs::write(source.join("Cargo.lock"), "second lock").unwrap();
        assert_ne!(first, cache_root(&setup, &request).unwrap());
        fs::write(source.join("Cargo.lock"), "first lock").unwrap();
        request.features.push("extra".into());
        assert_ne!(first, cache_root(&setup, &request).unwrap());
        request.features.clear();
        setup
            .identities
            .insert("buck-bazel-rustc".into(), "compiler B".into());
        assert_ne!(first, cache_root(&setup, &request).unwrap());
    }

    #[test]
    fn stale_buck_control_changes_the_selected_dependency_sources() {
        let original =
            "alias(actual = \":itoa-1.0.15\")\nsrcs = [\"vendor/itoa-1.0.15/src/lib.rs\"]\n";
        let (changed, marker, count) = stale_buck_inputs(original, "1.0.15").unwrap();
        assert_eq!(count, 2);
        assert_eq!(marker, "itoa-1.0.14-stale-input");
        assert!(changed.contains("vendor/itoa-1.0.14-stale-input/src/lib.rs"));
        assert!(!changed.contains("itoa-1.0.15"));
        assert!(stale_buck_inputs(original, "1.0.14").is_err());
        assert!(stale_buck_inputs("alias(actual = \":itoa-1.0.15\")", "1.0.15").is_err());
    }

    #[test]
    fn broad_failures_do_not_match_negative_controls() {
        for control in [
            "compile-failure",
            "invalid-dependency",
            "stale-generation",
            "timeout",
        ] {
            assert!(
                !control_match(
                    control,
                    "build",
                    &ProcessStatus::Failure,
                    "unrelated command failure",
                    Some("itoa-1.0.14-stale-input"),
                    false
                )
                .2
            );
        }
        assert!(
            !control_match(
                "compile-failure",
                "generation",
                &ProcessStatus::Failure,
                COMPILE_CONTROL_MARKER,
                None,
                false
            )
            .2
        );
        assert!(
            !control_match(
                "timeout",
                "generation",
                &ProcessStatus::Timeout,
                TIMEOUT_CONTROL_MARKER,
                None,
                false
            )
            .2
        );
        assert!(
            !control_match(
                "timeout",
                "build",
                &ProcessStatus::Timeout,
                "build-script compiler command",
                None,
                false
            )
            .2
        );
    }

    #[test]
    fn native_negative_causes_need_their_intended_phase() {
        assert!(
            control_match(
                "compile-failure",
                "build",
                &ProcessStatus::Failure,
                COMPILE_CONTROL_MARKER,
                None,
                false
            )
            .2
        );
        assert!(
            control_match(
                "invalid-dependency",
                "locked-input-check",
                &ProcessStatus::Failure,
                "checksum for itoa changed between lock files",
                None,
                false
            )
            .2
        );
        assert!(
            control_match(
                "stale-generation",
                "build",
                &ProcessStatus::Failure,
                "missing vendor/itoa-1.0.14-stale-input/src/lib.rs",
                Some("itoa-1.0.14-stale-input"),
                false
            )
            .2
        );
        assert!(control_match("timeout", "build", &ProcessStatus::Timeout, "", None, true).2);
    }

    #[test]
    fn native_timeout_receipts_do_not_reuse_other_invocations() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("compiler-lab-timeout-entered");
        fs::write(&path, format!("{TIMEOUT_CONTROL_MARKER}\nprevious-token\n")).unwrap();
        assert!(
            timeout_receipt(temp.path(), "current-token")
                .unwrap()
                .is_none()
        );
        fs::write(&path, format!("{TIMEOUT_CONTROL_MARKER}\ncurrent-token\n")).unwrap();
        assert_eq!(
            timeout_receipt(temp.path(), "current-token").unwrap(),
            Some(path)
        );
    }
}
