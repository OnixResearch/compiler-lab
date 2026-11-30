//! Pinned Nix build libraries with explicit acquisition and native evidence.
//! Native event files bypass bounded pipe capture. Naersk retains verbose build-script text
//! separately from Cargo artifact JSON. crate2nix test runners receive Git as a test input.
//! crate2nix fixture paths use the immutable source across separate test derivations.

use super::super::{Outcome, Session};
use super::model::{Adapter, BuildRequest, BuildResult, Setup};
use crate::process::ProcessStatus;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug)]
struct NativeFailure(&'static str, crate::process::ProcessOutput);

impl std::fmt::Display for NativeFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Native Nix {} stage failed: {}", self.0, self.1.stderr)
    }
}

impl std::error::Error for NativeFailure {}

fn hash_path(setup: &Setup, request: &BuildRequest) -> Result<PathBuf> {
    let root = setup.root.join("nix-cargo-hashes");
    fs::create_dir_all(&root)?;
    Ok(root.join(format!("{}.json", graph_identity(&request.source)?)))
}

fn tool<'a>(setup: &'a Setup, name: &str) -> Result<&'a Path> {
    setup
        .tools
        .get(name)
        .map(PathBuf::as_path)
        .with_context(|| format!("Nix setup lacks tool {name}"))
}

fn source<'a>(setup: &'a Setup, name: &str) -> Result<&'a Path> {
    setup
        .sources
        .get(name)
        .map(PathBuf::as_path)
        .with_context(|| format!("Nix setup lacks pinned source {name}"))
}

fn command(setup: &Setup, request: &BuildRequest, offline: bool) -> Result<Command> {
    let mut cmd = Command::new(tool(setup, "nix")?);
    cmd.args(["--extra-experimental-features", "nix-command flakes"])
        .args(["--store", "daemon"])
        .args(["--option", "sandbox", "true"])
        .args(["--option", "builders", ""])
        .args(["--option", "max-jobs", "1"])
        .args(["--option", "keep-build-log", "true"])
        .args(["--option", "fallback", "false"])
        .env("NIX_PATH", "")
        .env("NIX_USER_CONF_FILES", "/dev/null")
        .env("XDG_CACHE_HOME", request.state.join("cache"));
    if offline {
        cmd.arg("--offline")
            .args(["--option", "substituters", ""])
            .args(["--option", "connect-timeout", "1"]);
    }
    Ok(cmd)
}

fn store_policy(session: &mut Session, setup: &Setup, request: &BuildRequest) -> Result<()> {
    let mut cmd = command(setup, request, request.offline)?;
    cmd.args(["store", "info", "--json"]);
    let output = session.run("nix-store-policy", &mut cmd)?;
    if output.status != ProcessStatus::Success {
        return Err(NativeFailure("prerequisite", output).into());
    }
    let native: Value =
        serde_json::from_str(&output.stdout).context("Malformed Nix store identity")?;
    save(&request.evidence.join("store-policy.json"), &native)?;
    ensure!(
        native["trusted"] == json!(1) || native["trusted"] == json!(true),
        "Nix validation needs a trusted local daemon connection to enforce sandbox and cache settings"
    );
    Ok(())
}

fn save(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn graph_identity(root: &Path) -> Result<String> {
    fn visit(root: &Path, path: &Path, hashes: &mut BTreeMap<PathBuf, String>) -> Result<()> {
        let root_entries = path == root;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            if entry.file_type()?.is_dir() {
                if matches!(name.to_str(), Some(".git" | ".tools"))
                    || root_entries && name == "result"
                    || name == "target" && (root_entries || crate::storage::has_cache_tag(&path))
                {
                    continue;
                }
                visit(root, &path, hashes)?;
            } else if name == "Cargo.toml" || name == "Cargo.lock" {
                hashes.insert(
                    path.strip_prefix(root)?.to_owned(),
                    blake3::hash(&fs::read(&path)?).to_hex().to_string(),
                );
            }
        }
        Ok(())
    }
    let mut hashes = BTreeMap::new();
    visit(root, root, &mut hashes)?;
    Ok(blake3::hash(&serde_json::to_vec(&hashes)?)
        .to_hex()
        .to_string())
}

fn generate(
    session: &mut Session,
    setup: &Setup,
    request: &BuildRequest,
    offline: bool,
) -> Result<()> {
    let directory = request.state.join("generated");
    fs::create_dir_all(&directory)?;
    let identity = graph_identity(&request.source)?;
    let stamp = directory.join("graph.json");
    let mut cmd = Command::new(tool(setup, "crate2nix")?);
    cmd.current_dir(&request.source)
        .args(["generate", "--cargo-toml"])
        .arg(request.source.join("Cargo.toml"))
        .arg("--output")
        .arg(directory.join("Cargo.nix"))
        .arg("--nixpkgs-path")
        .arg(source(setup, "nixpkgs")?)
        .env("CARGO_HOME", &setup.cargo_home)
        .env("CARGO_NET_OFFLINE", if offline { "true" } else { "false" })
        .env("CARGO_NET_LOCKED", "true")
        .env("RUSTC", setup.toolchain.join("bin/rustc"))
        .env(
            "PATH",
            format!(
                "{}:{}",
                setup.toolchain.join("bin").display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        );
    let lock = fs::read(request.source.join("Cargo.lock"))?;
    let output = session.run("crate2nix-generate", &mut cmd)?;
    if output.status != ProcessStatus::Success {
        return Err(NativeFailure("generation", output).into());
    }
    ensure!(
        fs::read(request.source.join("Cargo.lock"))? == lock,
        "crate2nix changed the pinned lockfile"
    );
    save(
        &stamp,
        &json!({"graph": identity, "generator": setup.identities.get("crate2nix-executable")}),
    )?;
    for name in [
        "Cargo.nix",
        "crate-hashes.json",
        "registry-hashes.json",
        "crate2nix-sources.nix",
    ] {
        let path = directory.join(name);
        if path.is_file() {
            fs::copy(path, request.evidence.join(name))?;
        }
    }
    fs::copy(stamp, request.evidence.join("generation.json"))?;
    Ok(())
}

fn expression(setup: &Setup, request: &BuildRequest) -> Result<PathBuf> {
    ensure!(
        matches!(request.profile.as_str(), "dev" | "debug" | "release"),
        "Nix supports dev and release profiles only"
    );
    ensure!(
        request.target == setup.target,
        "Nix cross-target execution is unsupported in this campaign"
    );
    ensure!(
        tool(setup, "nix-toolchain")? == setup.toolchain.as_path(),
        "Nix compiler differs from the common compiler"
    );
    let pins: Value = serde_json::from_str(include_str!("nix-pins.json"))?;
    let sources = setup
        .sources
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect::<BTreeMap<_, _>>();
    let hash_path = hash_path(setup, request)?;
    let cargo_hash = if hash_path.exists() {
        serde_json::from_slice::<String>(&fs::read(hash_path)?)?
    } else {
        "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_owned()
    };
    let config = json!({"sources": sources, "source": request.source, "compiler": setup.toolchain,
        "salt": blake3::hash(request.state.as_os_str().as_encoded_bytes()).to_hex().to_string(),
        "target": request.target, "release": request.profile == "release", "features": request.features,
        "project": request.project, "adapter": request.adapter.name(), "cargoHash": cargo_hash,
        "generated": request.state.join("generated/Cargo.nix"), "cargoHome": setup.cargo_home, "pins": pins});
    save(&request.evidence.join("nix-settings.json"), &config)?;
    let config_path = serde_json::to_string(&request.evidence.join("nix-settings.json"))?;
    let text = NIX_EXPRESSION.replace("@CONFIG@", &config_path);
    let path = request.evidence.join("build.nix");
    fs::write(&path, text)?;
    Ok(path)
}

fn normalize_graph(value: Value) -> Result<Value> {
    let report = value
        .as_object()
        .context("Unsupported Nix derivation report")?;
    let entries = if let Some(derivations) = report.get("derivations") {
        ensure!(
            report.len() == 2 && report.get("version").and_then(Value::as_u64) == Some(4),
            "Unsupported Nix derivation report envelope"
        );
        derivations
            .as_object()
            .context("Malformed Nix derivation report envelope")?
    } else {
        report
    };
    ensure!(!entries.is_empty(), "Empty Nix derivation report");
    let store_path = |path: &str| -> Result<String> {
        ensure!(!path.contains(".."), "Invalid Nix store path");
        if path.starts_with("/nix/store/") {
            Ok(path.to_owned())
        } else {
            ensure!(!path.contains('/'), "Unsupported Nix store path");
            Ok(format!("/nix/store/{path}"))
        }
    };
    let mut normalized = serde_json::Map::new();
    for (path, native) in entries {
        let mut drv = native.clone();
        let version = drv.get("version").and_then(Value::as_u64);
        ensure!(
            drv.get("version").is_none_or(|value| value.is_u64()),
            "Malformed Nix derivation format version"
        );
        ensure!(
            matches!(version, None | Some(1..=4)),
            "Unsupported Nix derivation format version"
        );
        if version == Some(4) {
            drv["inputDrvs"] = drv["inputs"]["drvs"].clone();
        }
        ensure!(
            path.ends_with(".drv")
                && drv["outputs"].is_object()
                && drv["inputDrvs"].is_object()
                && drv["env"].is_object(),
            "Unsupported Nix derivation record: {path}"
        );
        let inputs = drv["inputDrvs"]
            .as_object()
            .context("Invalid Nix inputs")?
            .iter()
            .map(|(key, val)| Ok((store_path(key)?, val.clone())))
            .collect::<Result<serde_json::Map<_, _>>>()?;
        drv["inputDrvs"] = Value::Object(inputs);
        let env = drv["env"].clone();
        for (name, output) in drv["outputs"]
            .as_object_mut()
            .context("Invalid Nix outputs")?
        {
            let path = output
                .get("path")
                .and_then(Value::as_str)
                .or_else(|| env[name].as_str())
                .context("Nix output lacks a resolved store path")?;
            let path = store_path(path)?;
            output["path"] = json!(path);
        }
        normalized.insert(store_path(path)?, drv);
    }
    Ok(Value::Object(normalized))
}

fn graph(
    session: &mut Session,
    setup: &Setup,
    request: &BuildRequest,
    expr: &Path,
    offline: bool,
) -> Result<Value> {
    let path = request.evidence.join("derivations.json");
    let mut cmd = command(setup, request, offline)?;
    cmd.args(["derivation", "show", "--recursive", "--file"])
        .arg(expr)
        .arg("products");
    let output = session.run_to_file("nix-derivations", &mut cmd, &path)?;
    if output.status != ProcessStatus::Success {
        return Err(NativeFailure("evaluation", output).into());
    }
    let native: Value = serde_json::from_slice(&fs::read(path)?)?;
    let value = normalize_graph(native)?;
    save(
        &request.evidence.join("derivations-normalized.json"),
        &value,
    )?;
    Ok(value)
}

fn tainted(graph: &Value) -> BTreeSet<String> {
    let entries = graph.as_object().expect("validated graph");
    let mut result = entries
        .iter()
        .filter(|(_, v)| {
            v["env"]["LAB_CAMPAIGN"].is_string() || v["structuredAttrs"]["LAB_CAMPAIGN"].is_string()
        })
        .map(|(k, _)| k.clone())
        .collect::<BTreeSet<_>>();
    loop {
        let added = entries
            .iter()
            .filter(|(k, v)| {
                !result.contains(*k)
                    && v["inputDrvs"]
                        .as_object()
                        .expect("validated graph")
                        .keys()
                        .any(|p| result.contains(p))
            })
            .map(|(k, _)| k.clone())
            .collect::<Vec<_>>();
        if added.is_empty() {
            break;
        }
        result.extend(added);
    }
    result
}

fn acquisition_inputs(
    graph: &Value,
    project: &BTreeSet<String>,
) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let mut inputs = BTreeMap::<String, BTreeSet<String>>::new();
    for path in project {
        for (dependency, outputs) in graph[path]["inputDrvs"]
            .as_object()
            .context("Invalid Nix inputs")?
        {
            if project.contains(dependency) {
                continue;
            }
            let names = outputs
                .as_array()
                .or_else(|| outputs["outputs"].as_array())
                .context("Unsupported dynamic Nix derivation input")?;
            for name in names {
                inputs
                    .entry(dependency.clone())
                    .or_default()
                    .insert(name.as_str().context("Invalid Nix output name")?.to_owned());
            }
        }
    }
    Ok(inputs)
}

pub fn prefetch(session: &mut Session, setup: &Setup, request: &BuildRequest) -> Result<()> {
    fs::create_dir_all(&request.state)?;
    fs::create_dir_all(&request.evidence)?;
    store_policy(session, setup, request)?;
    if matches!(request.adapter, Adapter::Crate2nix) {
        generate(session, setup, request, false)?;
    }
    let mut expr = expression(setup, request)?;
    if matches!(request.adapter, Adapter::Nixpkgs) {
        let mut cmd = command(setup, request, false)?;
        cmd.args(["build", "--no-link", "--file"])
            .arg(&expr)
            .arg("hashDeps");
        let output = session.run("nix-cargo-hash-acquire", &mut cmd)?;
        if output.status != ProcessStatus::Success {
            ensure!(
                output.status == ProcessStatus::Failure,
                "cargoHash acquisition did not finish"
            );
            let hashes = output
                .stderr
                .lines()
                .filter_map(|line| line.trim().strip_prefix("got:"))
                .map(str::trim)
                .filter(|line| line.starts_with("sha256-"))
                .collect::<Vec<_>>();
            ensure!(
                hashes.len() == 1,
                "Nix did not return one cargoHash mismatch: {}",
                output.stderr
            );
            save(&hash_path(setup, request)?, &hashes[0])?;
            expr = expression(setup, request)?;
        }
    }
    let graph = graph(session, setup, request, &expr, false)?;
    let project = tainted(&graph);
    ensure!(!project.is_empty(), "Nix graph lacks campaign derivations");
    // Project derivations remain absent. Nix realizes only source and bootstrap inputs here.
    let inputs = acquisition_inputs(&graph, &project)?;
    let installables = inputs
        .iter()
        .map(|(path, names)| {
            format!(
                "{path}^{}",
                names.iter().cloned().collect::<Vec<_>>().join(",")
            )
        })
        .collect::<Vec<_>>();
    for (index, group) in installables.chunks(64).enumerate() {
        let mut cmd = command(setup, request, false)?;
        cmd.args(["build", "--json", "--out-link"])
            .arg(request.evidence.join(format!("prefetch-{index}")));
        cmd.args(group);
        let output = session.run("nix-prefetch-inputs", &mut cmd)?;
        ensure!(
            output.status == ProcessStatus::Success,
            "Nix input acquisition failed: {}",
            output.stderr
        );
    }
    save(
        &request.evidence.join("prefetch.json"),
        &json!({"schema":1, "inputs":inputs,
        "excluded_project_derivations":project, "store":"daemon", "substitution":true}),
    )?;
    Ok(())
}

fn control_line(control: &str, line: &str) -> bool {
    match control {
        "compile-failure" => line.contains("compiler-lab controlled compilation failure"),
        "invalid-dependency" => line.contains("Locked source checksum differs:"),
        "stale-generation" => {
            line.contains("compiler-lab:stale-input-identity")
                || line.contains("Cargo.lock is not the same in ")
                || (line.contains("itoa")
                    && (line.contains("failed to select a version")
                        || line.contains("no matching package named")
                        || line.contains("candidate versions found which didn't match")))
        }
        "timeout" => line.contains("compiler-lab:timeout-control-entered"),
        _ => false,
    }
}

fn control_evidence(
    request: &BuildRequest,
    phase: &str,
    process: &crate::process::ProcessOutput,
    paths: &[PathBuf],
) -> Result<Value> {
    let Some(control) = request.control.as_deref() else {
        return Ok(Value::Null);
    };
    let (cause, phase_matches) = match control {
        "compile-failure" => ("compile-error", phase == "realization"),
        "invalid-dependency" => ("dependency-checksum", phase == "dependency-validation"),
        "stale-generation" => (
            "stale-input-identity",
            matches!(phase, "evaluation" | "realization"),
        ),
        "timeout" => ("build-script-timeout", phase == "realization"),
        _ => ("unsupported-control", false),
    };
    let status_matches = if control == "timeout" {
        process.status == ProcessStatus::Timeout
    } else {
        process.status == ProcessStatus::Failure
    };
    let mut evidence = Vec::new();
    if phase_matches && status_matches {
        for path in paths {
            let text = fs::read_to_string(path)?;
            for line in text
                .lines()
                .filter(|line| control_line(control, line))
                .take(3)
            {
                evidence.push(json!({"path":path,"excerpt":line}));
            }
        }
    }
    Ok(
        json!({"schema":1,"control":control,"phase":phase,"cause":cause,
        "matched":!evidence.is_empty(),"evidence":evidence}),
    )
}

pub fn build(session: &mut Session, setup: &Setup, request: &BuildRequest) -> Result<BuildResult> {
    match build_inner(session, setup, request) {
        Ok(result) => Ok(result),
        Err(error) => {
            if let Some(failure) = error.downcast_ref::<NativeFailure>() {
                let stderr = request
                    .evidence
                    .join(format!("native-{}.stderr", failure.0));
                let stdout = request
                    .evidence
                    .join(format!("native-{}.stdout", failure.0));
                fs::write(&stderr, &failure.1.stderr)?;
                fs::write(&stdout, &failure.1.stdout)?;
                let control = control_evidence(request, failure.0, &failure.1, &[stderr, stdout])?;
                return Ok(BuildResult {
                    outcome: Outcome::from_process(&failure.1),
                    products: vec![],
                    tests_passed: false,
                    native_report: json!({"schema":1, "process":failure.1, "control_evidence":control}),
                    reuse: json!({}),
                    detail: error.to_string(),
                });
            }
            Err(error)
        }
    }
}

fn build_inner(
    session: &mut Session,
    setup: &Setup,
    request: &BuildRequest,
) -> Result<BuildResult> {
    ensure!(request.offline, "Nix validation needs an offline request");
    fs::create_dir_all(&request.state)?;
    fs::create_dir_all(&request.evidence)?;
    store_policy(session, setup, request)?;
    if request.control.as_deref() == Some("stale-generation") {
        let previous: Value = serde_json::from_slice(
            &fs::read(request.state.join("last-recipe.json"))
                .context("Stale-generation control needs a retained native recipe")?,
        )?;
        let old_source = Path::new(
            previous["source"]
                .as_str()
                .context("Retained recipe lacks source")?,
        );
        let old_expression = Path::new(
            previous["expression"]
                .as_str()
                .context("Retained recipe lacks expression")?,
        );
        ensure!(
            fs::read(old_source.join("Cargo.lock"))?
                != fs::read(request.source.join("Cargo.lock"))?,
            "Stale-generation control did not change Cargo.lock"
        );
        fs::copy(old_expression, request.evidence.join("stale-build.nix"))?;
        if matches!(request.adapter, Adapter::Crate2nix) {
            fs::copy(
                request.state.join("generated/Cargo.nix"),
                request.evidence.join("Cargo.nix"),
            )?;
        }
        let stale = request.evidence.join("stale-check.nix");
        let text = format!(
            "(import (builtins.toPath {})).staleProducts (builtins.toPath {})",
            serde_json::to_string(old_expression)?,
            serde_json::to_string(&request.source)?
        );
        fs::write(&stale, text)?;
        let mut cmd = command(setup, request, true)?;
        cmd.args([
            "build",
            "--no-link",
            "--log-format",
            "internal-json",
            "--print-build-logs",
            "--file",
        ])
        .arg(&stale);
        let events = request.evidence.join("native-stale-events.jsonl");
        let output = super::reports::run_with_stderr_file(
            session,
            "nix-stale-recipe-rejection",
            tool(setup, "nix-shell")?,
            &cmd,
            &events,
        )?;
        let phase = if matches!(request.adapter, Adapter::Crate2nix) {
            "evaluation"
        } else {
            "realization"
        };
        let control = control_evidence(
            request,
            phase,
            &output,
            &[request.evidence.join("native-stale-events.jsonl")],
        )?;
        return Ok(BuildResult {
            outcome: if output.status == ProcessStatus::Success {
                Outcome::Unverified
            } else {
                Outcome::from_process(&output)
            },
            products: vec![],
            tests_passed: false,
            native_report: json!({"schema":1,"previous":previous,"process":output,"stale_recipe":stale,
                "events":events,"control_evidence":control}),
            reuse: json!({}),
            detail: "Native Nix checked the retained recipe against the changed lockfile".into(),
        });
    }
    let expr = expression(setup, request)?;
    let mut check = command(setup, request, true)?;
    check
        .args(["eval", "--raw", "--file"])
        .arg(&expr)
        .arg("lockCheck");
    let checked = session.run("nix-lock-source-check", &mut check)?;
    if checked.status != ProcessStatus::Success {
        return Err(NativeFailure("dependency-validation", checked).into());
    }
    if matches!(request.adapter, Adapter::Crate2nix) {
        generate(session, setup, request, true)?;
    }
    let graph = graph(session, setup, request, &expr, true)?;
    let project = tainted(&graph);
    ensure!(
        !project.is_empty(),
        "Nix graph lacks native project derivations"
    );
    let inputs = acquisition_inputs(&graph, &project)?;
    for (derivation, names) in &inputs {
        for name in names {
            let path = graph[derivation]["outputs"][name]["path"]
                .as_str()
                .context("Unsupported Nix output path")?;
            ensure!(
                Path::new(path).exists(),
                "Offline Nix input is absent. Run prefetch first: {path}"
            );
        }
    }
    let before = project
        .iter()
        .map(|path| {
            let outputs = graph[path]["outputs"].as_object().expect("validated graph");
            (
                path.clone(),
                outputs
                    .values()
                    .all(|v| v["path"].as_str().is_some_and(|p| Path::new(p).exists())),
            )
        })
        .collect::<BTreeMap<_, _>>();
    save(&request.evidence.join("store-before.json"), &before)?;
    let mut cmd = command(setup, request, true)?;
    cmd.args([
        "build",
        "--json",
        "--log-format",
        "internal-json",
        "--print-build-logs",
        "--out-link",
    ])
    .arg(request.evidence.join("result"))
    .arg("--file")
    .arg(&expr)
    .arg("products");
    let events = request.evidence.join("native-build-events.jsonl");
    let output = super::reports::run_with_stderr_file(
        session,
        "nix-build",
        tool(setup, "nix-shell")?,
        &cmd,
        &events,
    )?;
    let mut executed = Vec::new();
    let mut logs = Vec::new();
    let mut native_events = Vec::new();
    let mut event_errors = Vec::new();
    for line in BufReader::new(fs::File::open(&events)?).lines() {
        let line = line?;
        let Some(line) = line.strip_prefix("@nix ") else {
            continue;
        };
        match native_event(line) {
            Ok(event) => native_events.push(event),
            Err(error) => event_errors.push(json!({"line":line,"error":error.to_string()})),
        }
    }
    save(
        &request.evidence.join("native-events.json"),
        &json!({"events":native_events,"errors":event_errors}),
    )?;
    for path in &project {
        let log_path = request.evidence.join(format!(
            "{}.log",
            Path::new(path)
                .file_name()
                .context("Invalid derivation name")?
                .to_string_lossy()
        ));
        let mut cmd = command(setup, request, true)?;
        cmd.args(["log", "--option", "log-lines", "0"]).arg(path);
        let log = session.run_to_file("nix-native-log", &mut cmd, &log_path)?;
        if log.status == ProcessStatus::Success {
            let text = fs::read_to_string(&log_path)?;
            if !before[path] && compiler_completed(&text) {
                executed.push(path.clone());
            }
            logs.push(log_path);
        }
    }
    let mut control_paths = logs.clone();
    control_paths.push(request.evidence.join("native-build-events.jsonl"));
    let control = control_evidence(request, "realization", &output, &control_paths)?;
    if output.status != ProcessStatus::Success {
        return Ok(BuildResult {
            outcome: Outcome::from_process(&output),
            products: vec![],
            tests_passed: false,
            native_report: json!({"schema":1,"process":output,"derivations":graph,"logs":logs,
                "events":events,"compiler_executed":executed,"control_evidence":control}),
            reuse: json!({"before":before}),
            detail: "Native Nix realization did not succeed".into(),
        });
    }
    ensure!(
        event_errors.is_empty(),
        "Malformed or unsupported native Nix events"
    );
    let native: Value = serde_json::from_str(&output.stdout).context("Malformed Nix build JSON")?;
    let results = native.as_array().context("Unsupported Nix build JSON")?;
    ensure!(!results.is_empty(), "Nix returned no build outputs");
    let mut products = Vec::new();
    for item in results {
        ensure!(
            item["drvPath"]
                .as_str()
                .is_some_and(|p| p.ends_with(".drv")),
            "Nix build result lacks drvPath"
        );
        let out = item["outputs"]["out"]
            .as_str()
            .context("Nix build result lacks out")?;
        let binary = Path::new(out)
            .join("bin")
            .join(if request.project == "corpus" {
                "corpus-consumer"
            } else {
                "compiler-lab"
            });
        if binary.is_file() {
            products.push(binary);
        }
    }
    ensure!(
        !products.is_empty(),
        "Nix did not produce the requested executable"
    );
    let cold = before.values().all(|present| !present);
    let verified = !cold || !executed.is_empty();
    if verified {
        save(
            &request.state.join("last-recipe.json"),
            &json!({
                "expression":expr, "source":request.source, "graph":graph_identity(&request.source)?
            }),
        )?;
    }
    let reused = before
        .iter()
        .filter(|(_, present)| **present)
        .map(|(path, _)| path)
        .collect::<Vec<_>>();
    Ok(BuildResult {
        outcome: if verified {
            Outcome::Pass
        } else {
            Outcome::Unverified
        },
        products,
        tests_passed: verified,
        native_report: json!({"schema":1,"build":native,"logs":logs,"events":events,
            "compiler_executed":executed,"derivations":request.evidence.join("derivations.json"),
            "policy":{"store":"daemon","owned_gc_roots":request.evidence.join("result"),"sandbox":true,
                "substituters":[],"builders":[],"offline":true}}),
        reuse: json!({"granularity":if matches!(request.adapter,Adapter::Crate2nix) {"crate derivation"} else {"dependency and application derivations"},
            "present_before":reused,"compiler_executed":executed,"cold":cold,"timing_is_not_reuse_evidence":true}),
        detail: if verified {
            "Native derivations and test stages succeeded"
        } else {
            "Cold build lacks native compiler execution evidence"
        }
        .into(),
    })
}

fn native_event(line: &str) -> Result<Value> {
    let event: Value = serde_json::from_str(line)?;
    ensure!(event["action"].is_string(), "Native Nix event lacks action");
    Ok(event)
}

fn compiler_completed(text: &str) -> bool {
    text.lines().any(|line| {
        line.starts_with("LAB_RUSTC_DONE 0 ") && line.contains(".rs") && !line.contains(" --print ")
    })
}

const NIX_EXPRESSION: &str = r#"
let
  c = builtins.fromJSON (builtins.readFile (builtins.toPath @CONFIG@));
  pkgs = import (builtins.toPath c.sources.nixpkgs) { config = {}; };
  lib = pkgs.lib;
  compiler = import (builtins.toPath c.sources.nixpkgs) {
    overlays = [ (import (builtins.toPath c.sources.rust-overlay)) ]; config = {};
  };
  original = compiler.rust-bin.stable.${c.pins.rust}.minimal.override { targets = [ c.target ]; };
  shim = pkgs.writeShellScript "lab-rustc" ''
    printf 'LAB_RUSTC_EXEC %s\n' "$*" >&2
    set +e
    ${original}/bin/rustc "$@"
    status=$?
    printf 'LAB_RUSTC_DONE %s %s\n' "$status" "$*" >&2
    exit "$status"
  '';
  toolchain = pkgs.symlinkJoin {
    name = "lab-explicit-rust-${c.pins.rust}";
    version = c.pins.rust;
    meta = original.meta;
    passthru = {
      inherit (original) availableComponents targetPlatforms tier1TargetPlatforms badTargetPlatforms;
    };
    paths = [ original ];
    postBuild = ''rm "$out/bin/rustc"; ln -s ${shim} "$out/bin/rustc"'';
  };
  src = builtins.path { path = builtins.toPath c.source; name = "lab-source"; };
  flags = "-vv --locked --offline --workspace --target ${lib.escapeShellArg c.target}"
    + lib.optionalString (c.features != []) " --features ${lib.escapeShellArg (lib.concatStringsSep "," c.features)}";
  patchCompilerLab = lib.optionalString (c.project == "compiler-lab") ''
    substituteInPlace src/process.rs \
      --replace-fail 'Command::new("/bin/sh")' 'Command::new("${pkgs.runtimeShell}")'
  '';
  common = {
    inherit src;
    pname = if c.project == "corpus" then "corpus-consumer" else "compiler-lab";
    version = "0.1.0";
    LAB_CAMPAIGN = c.salt;
    doCheck = true;
    CARGO_NET_OFFLINE = "true";
    nativeBuildInputs = [ pkgs.git ];
  };
  crane = (import (builtins.toPath c.sources.crane) { inherit pkgs; }).overrideToolchain toolchain;
  craneArgs = common // { cargoExtraArgs = flags; CARGO_PROFILE = if c.release then "release" else "dev"; };
  cargoArtifacts = crane.buildDepsOnly craneArgs;
  cranePackage = crane.buildPackage (craneArgs // {
    inherit cargoArtifacts;
    postPatch = patchCompilerLab;
  });
  naersk = pkgs.callPackage (builtins.toPath c.sources.naersk) { cargo = toolchain; rustc = toolchain; };
  naerskPackage = naersk.buildPackage (common // {
    root = src;
    release = c.release;
    singleStep = false;
    overrideMain = _: { postPatch = patchCompilerLab; };
    # Cargo -vv emits build-script text beside JSON. Retain both streams in the native log.
    preBuild = ''set -o pipefail'';
    cargoBuild = _: ''cargo $cargo_options build $cargo_build_options | tee "$cargo_build_output_json" >&2'';
    postBuild = ''
      mv "$cargo_build_output_json" "$cargo_build_output_json.raw"
      jq -Rc 'if test("^\\[[^]]+ [^]]+\\] ") then empty else fromjson end' \
        "$cargo_build_output_json.raw" > "$cargo_build_output_json"
    '';
    cargoBuildOptions = old: old ++ [ flags ];
    cargoTestOptions = old: old ++ [ flags ];
  });
  platform = pkgs.makeRustPlatform { cargo = toolchain; rustc = toolchain; };
  nixArgs = common // {
    postPatch = patchCompilerLab;
    buildType = if c.release then "release" else "debug";
    buildFeatures = c.features;
    checkFeatures = c.features;
    cargoBuildFlags = [ "--workspace" "-vv" ];
    cargoTestFlags = [ "--workspace" "-vv" ];
  };
  lockPackage = if c.project == "compiler-lab" then
    (pkgs.callPackage (builtins.toPath c.source + "/nix/package.nix") { inherit toolchain; }).overrideAttrs (old: nixArgs // {
      pname = old.pname; version = old.version;
      postPatch = old.postPatch or "";
      nativeBuildInputs = old.nativeBuildInputs;
      cargoBuildType = nixArgs.buildType;
      cargoCheckType = nixArgs.buildType;
      cargoBuildFeatures = c.features;
      cargoCheckFeatures = c.features;
    })
    else platform.buildRustPackage (nixArgs // { cargoLock.lockFile = src + "/Cargo.lock"; });
  hashPackage = platform.buildRustPackage (nixArgs // { cargoHash = c.cargoHash; });
  generated = import (builtins.toPath c.generated) {
    inherit pkgs;
    release = c.release;
    rootFeatures = [ "default" ] ++ c.features;
    buildRustCrateForPkgs = p: args:
      ((p.buildRustCrate.override { rustc = toolchain; cargo = toolchain; }) (args // {
        LAB_CAMPAIGN = c.salt;
        postPatch = lib.optionalString (args.crateName == "compiler-lab") patchCompilerLab;
        postConfigure = (args.postConfigure or "") + lib.optionalString (args.crateName == "compiler-lab") ''
          export CARGO_MANIFEST_DIR=${lib.escapeShellArg (toString src)}
        '';
      }));
    defaultCrateOverrides = pkgs.defaultCrateOverrides;
  };
  crateProducts = if c.project == "corpus" then [
    (generated.workspaceMembers.corpus-consumer.build.override { runTests = true; })
    (generated.workspaceMembers.corpus-answer.build.override { runTests = true; features = [ "default" ]; })
  ] else [ (generated.rootCrate.build.override { runTests = true; testInputs = [ pkgs.git ]; }) ];
in assert pkgs.stdenv.hostPlatform.rust.rustcTarget == c.target;
assert toString original == c.compiler;
rec {
  products = if c.adapter == "crane" then [ cranePackage ]
    else if c.adapter == "naersk" then [ naerskPackage ]
    else if c.adapter == "crate2nix" then crateProducts
    else if c.adapter == "nixpkgs" then [ lockPackage hashPackage ]
    else throw "Unsupported Nix adapter";
  hashDeps = hashPackage.cargoDeps;
  staleProducts = requested:
    if c.adapter == "crate2nix" then
      assert lib.assertMsg
        (builtins.readFile (src + "/Cargo.lock") == builtins.readFile (requested + "/Cargo.lock"))
        "compiler-lab:stale-input-identity Cargo.lock differs from retained Cargo.nix";
      crateProducts
    else builtins.map (drv: drv.overrideAttrs (_: {
      src = builtins.path { path = requested; name = "lab-source"; };
    })) products;
  lockCheck = let
    cache = builtins.toPath (c.cargoHome + "/registry/cache");
    registries = builtins.attrNames (builtins.readDir cache);
    packages = (builtins.fromTOML (builtins.readFile (src + "/Cargo.lock"))).package;
    valid = package:
      if !(package ? checksum) then true else
      let
        file = "${package.name}-${package.version}.crate";
        candidates = builtins.map (registry: cache + "/${registry}/${file}") registries;
        available = builtins.filter builtins.pathExists candidates;
      in assert lib.assertMsg (available != []) "Missing prefetched Cargo source archive: ${file}";
        lib.assertMsg (builtins.any (archive: builtins.hashFile "sha256" archive == package.checksum) available)
          "Locked source checksum differs: ${file}";
  in assert builtins.all valid packages; "lock-inputs-verified";
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_event_capture_keeps_strict_json_validation() {
        assert!(
            native_event(r#"{"action":"result","fields":["compiler output"],"id":1,"type":101}"#)
                .is_ok()
        );
        assert!(native_event(r#"{"action":"result","fields":["truncated"#).is_err());
        assert!(native_event(r#"{"fields":[],"id":1}"#).is_err());
        assert!(native_event("not JSON").is_err());
    }

    #[test]
    fn snapshot_package_edit_changes_the_nix_graph_key() -> Result<()> {
        let temporary = tempfile::tempdir()?;
        let root = temporary.path();
        let package = root.join("packages/target");
        fs::create_dir_all(&package)?;
        let manifest = package.join("Cargo.toml");
        fs::write(&manifest, "[workspace]\nresolver = '2'\n")?;
        let first = graph_identity(root)?;
        let output = root.join("target/generated");
        fs::create_dir_all(&output)?;
        fs::copy(&manifest, output.join("Cargo.toml"))?;
        assert_eq!(graph_identity(root)?, first);
        fs::write(manifest, "[workspace]\nresolver = '3'\n")?;
        assert_ne!(graph_identity(root)?, first);
        Ok(())
    }

    #[test]
    fn rejects_unknown_native_formats() {
        assert!(normalize_graph(json!({"example.drv":{"version":99}})).is_err());
        assert!(normalize_graph(json!([])).is_err());
        assert!(normalize_graph(json!({})).is_err());
        assert!(normalize_graph(json!({"version":99,"derivations":{}})).is_err());
        assert!(normalize_graph(json!({"version":4,"derivations":[]})).is_err());
        assert!(normalize_graph(json!({"version":4,"derivations":{},"extra":true})).is_err());
    }

    #[test]
    fn normalizes_version_four_without_losing_native_hashes() {
        let graph = normalize_graph(json!({
            "example.drv": {
                "version":4,
                "inputs":{"drvs":{},"srcs":[]},
                "outputs":{"out":{"method":"nar","hash":"sha256-pinned"}},
                "env":{"out":"/nix/store/example"}
            }
        }))
        .unwrap();
        assert_eq!(
            graph["/nix/store/example.drv"]["outputs"]["out"]["path"],
            "/nix/store/example"
        );
        assert_eq!(
            graph["/nix/store/example.drv"]["outputs"]["out"]["hash"],
            "sha256-pinned"
        );
    }

    #[test]
    fn normalizes_version_four_report_envelope() {
        let graph = normalize_graph(json!({
            "version":4,
            "derivations":{
                "example.drv":{
                    "version":4,
                    "inputs":{"drvs":{"dependency.drv":{"outputs":["out"],"dynamicOutputs":{}}},"srcs":[]},
                    "outputs":{"out":{"method":"nar","hash":"sha256-pinned"}},
                    "env":{"out":"/nix/store/example"}
                }
            }
        })).unwrap();
        let derivation = &graph["/nix/store/example.drv"];
        assert_eq!(derivation["outputs"]["out"]["path"], "/nix/store/example");
        assert_eq!(derivation["outputs"]["out"]["hash"], "sha256-pinned");
        assert_eq!(
            derivation["inputDrvs"]["/nix/store/dependency.drv"]["outputs"],
            json!(["out"])
        );
    }

    #[test]
    fn acquisition_does_not_compile_project_nodes() {
        let graph = json!({
            "bootstrap":{"env":{},"inputDrvs":{}},
            "deps":{"env":{"LAB_CAMPAIGN":"owned"},"inputDrvs":{"bootstrap":["out"]}},
            "app":{"env":{},"inputDrvs":{"deps":["out"]}}
        });
        let project = tainted(&graph);
        assert_eq!(project, BTreeSet::from(["deps".into(), "app".into()]));
        assert_eq!(
            acquisition_inputs(&graph, &project).unwrap(),
            BTreeMap::from([("bootstrap".into(), BTreeSet::from(["out".into()]))])
        );
    }

    #[test]
    fn negative_controls_need_their_specific_native_diagnostic() {
        assert!(!control_line(
            "compile-failure",
            "builder failed with exit code 1"
        ));
        assert!(control_line(
            "compile-failure",
            "error: compiler-lab controlled compilation failure"
        ));
        assert!(!control_line(
            "invalid-dependency",
            "Missing prefetched Cargo source archive: itoa-1.0.14.crate"
        ));
        assert!(control_line(
            "invalid-dependency",
            "Locked source checksum differs: itoa-1.0.14.crate"
        ));
        assert!(!control_line(
            "stale-generation",
            "ERROR: Missing Cargo.lock from src"
        ));
        assert!(control_line(
            "stale-generation",
            "Cargo.lock is not the same in /nix/store/vendor"
        ));
        assert!(!control_line(
            "timeout",
            "LAB_RUSTC_DONE 0 consumer/build.rs"
        ));
        assert!(control_line(
            "timeout",
            "[corpus-consumer] compiler-lab:timeout-control-entered"
        ));
    }

    #[test]
    fn compiler_versions_and_failed_invocations_do_not_prove_execution() {
        assert!(!compiler_completed("LAB_RUSTC_DONE 0 -vV"));
        assert!(!compiler_completed("LAB_RUSTC_DONE 1 src/main.rs"));
        assert!(!compiler_completed("LAB_RUSTC_EXEC src/main.rs"));
        assert!(compiler_completed(
            "LAB_RUSTC_DONE 0 --crate-name app src/main.rs"
        ));
    }
}
