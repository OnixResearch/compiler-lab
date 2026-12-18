use super::super::{Outcome, Session};
use super::model::{Adapter, BuildRequest, BuildResult, Setup};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

const PINS: &str = include_str!("mantle-pins.json");

fn result(outcome: Outcome, detail: impl Into<String>, native_report: Value) -> BuildResult {
    BuildResult {
        outcome,
        products: Vec::new(),
        tests_passed: false,
        native_report,
        reuse: json!({"granularity": "whole-workspace-derivation"}),
        detail: detail.into(),
    }
}

fn tool<'a>(setup: &'a Setup, name: &str) -> Result<&'a Path> {
    let path = setup
        .tools
        .get(name)
        .with_context(|| format!("Mantle setup lacks {name}"))?;
    ensure!(
        path.is_absolute() && path.exists(),
        "Mantle prerequisite is absent: {}",
        path.display()
    );
    Ok(path)
}

fn python(setup: &Setup) -> Result<Command> {
    let mut command = Command::new(tool(setup, "mantle-python")?);
    command.arg(tool(setup, "mantle-driver")?);
    Ok(command)
}

fn lock_hash(source: &Path) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(fs::read(source.join("Cargo.lock"))?)
    ))
}

fn executable_hash(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn graph_hash(source: &Path) -> Result<String> {
    let lock = fs::read_to_string(source.join("Cargo.lock"))?;
    let graph = lock
        .lines()
        .filter(|line| !line.starts_with("checksum = "))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(blake3::hash(graph.as_bytes()).to_hex().to_string())
}

fn vendor_path(setup: &Setup, request: &BuildRequest) -> Result<PathBuf> {
    let vendors = setup.root.join("mantle/vendor");
    let path = vendors.join(lock_hash(&request.source)?);
    if path.join(".lab-cargo-config.toml").is_file() {
        return Ok(path);
    }
    // A bad checksum changes the lock identity, not the acquired package graph.
    // Cargo must reject that checksum against the real vendor checksum files.
    if request.control.as_deref() == Some("invalid-dependency") {
        let graph = graph_hash(&request.source)?;
        for entry in fs::read_dir(&vendors)? {
            let candidate = entry?.path();
            if candidate.join(".lab-graph").is_file()
                && fs::read_to_string(candidate.join(".lab-graph"))? == graph
            {
                return Ok(candidate);
            }
        }
    }
    anyhow::bail!(
        "Mantle needs explicit prefetch for lock {}",
        lock_hash(&request.source)?
    )
}

pub fn prefetch(session: &mut Session, setup: &Setup, request: &BuildRequest) -> Result<()> {
    ensure!(
        request.adapter == Adapter::Mantle,
        "Wrong adapter for Mantle"
    );
    ensure!(
        !request.offline,
        "Mantle prefetch needs the acquisition stage"
    );
    let vendor = setup
        .root
        .join("mantle/vendor")
        .join(lock_hash(&request.source)?);
    fs::create_dir_all(&vendor)?;
    if vendor.join(".lab-cargo-config.toml").is_file() {
        return Ok(());
    }
    let mut command = Command::new(setup.toolchain.join("bin/cargo"));
    command
        .current_dir(&request.source)
        .env("CARGO_HOME", &setup.cargo_home)
        .env("RUSTC", setup.toolchain.join("bin/rustc"))
        .env("CARGO_TARGET_DIR", request.state.join("prefetch-target"))
        .args([
            "vendor",
            "--locked",
            "--versioned-dirs",
            "--respect-source-config",
        ])
        .arg(&vendor);
    let output = session.run("mantle-prefetch-vendor", &mut command)?;
    ensure!(
        output.status == ProcessStatus::Success,
        "Mantle vendor acquisition failed: {}",
        output.stderr
    );
    let config = output.stdout.replace(
        vendor.to_str().context("Mantle vendor path is not UTF-8")?,
        "/build/vendor",
    );
    ensure!(
        config.contains("[source."),
        "Cargo vendor returned no source configuration"
    );
    fs::write(vendor.join(".lab-cargo-config.toml"), config)?;
    fs::write(vendor.join(".lab-graph"), graph_hash(&request.source)?)?;
    fs::write(
        vendor.join(".lab-lock"),
        fs::read(request.source.join("Cargo.lock"))?,
    )?;
    Ok(())
}

fn ncl(value: &str) -> Result<String> {
    ensure!(
        !value.contains("%{"),
        "Mantle generated text contains Nickel interpolation"
    );
    Ok(serde_json::to_string(value)?)
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn store_root(path: &Path) -> Result<PathBuf> {
    let path = path.to_str().context("Mantle tool path is not UTF-8")?;
    let name = path
        .strip_prefix("/nix/store/")
        .context("Mantle declared tools must use pinned Nix store roots")?
        .split('/')
        .next()
        .context("Mantle tool store root is absent")?;
    ensure!(
        name.len() > 33 && name.as_bytes()[32] == b'-',
        "Invalid Mantle tool store root"
    );
    Ok(Path::new("/nix/store").join(name))
}

fn isolated(setup: &Setup, request: &BuildRequest, program: &Path) -> Result<Command> {
    let mut command = Command::new(tool(setup, "mantle-bwrap")?);
    command
        .args([
            "--die-with-parent",
            "--unshare-pid",
            "--unshare-user",
            "--unshare-net",
            "--ro-bind",
            "/",
            "/",
        ])
        .arg("--bind")
        .arg(&request.state)
        .arg(&request.state)
        .arg("--bind")
        .arg(&request.evidence)
        .arg(&request.evidence)
        .args(["--proc", "/proc", "--dev", "/dev", "--"])
        .arg(program);
    command
        .env_clear()
        .env("HOME", request.state.join("home"))
        .env("TMPDIR", request.state.join("tmp"))
        .env("CRUNCH_NO_FUSE", "1")
        .env("SNIX_BUILD_SANDBOX_SHELL", tool(setup, "mantle-busybox")?)
        .env(
            "PATH",
            std::env::join_paths([
                tool(setup, "mantle-bwrap")?
                    .parent()
                    .context("Mantle bwrap has no parent")?,
                tool(setup, "mantle-fusermount3")?
                    .parent()
                    .context("Mantle FUSE helper has no parent")?,
                tool(setup, "mantle-nickel")?
                    .parent()
                    .context("Mantle Nickel has no parent")?,
                tool(setup, "mantle-nix")?
                    .parent()
                    .context("Mantle Nix has no parent")?,
                tool(setup, "mantle-shell")?
                    .parent()
                    .context("Mantle shell has no parent")?,
                &tool(setup, "mantle-coreutils")?.join("bin"),
            ])?,
        )
        .current_dir(&request.evidence);
    Ok(command)
}

fn base(setup: &Setup, request: &BuildRequest) -> Result<Command> {
    let mut command = isolated(setup, request, tool(setup, "mantle")?)?;
    command
        .arg("--store")
        .arg(request.state.join("outputs"))
        .args(["--store-prefix", "/nix/store", "--store-backend", "snix"])
        .arg("--state-dir")
        .arg(request.state.join("native"));
    Ok(command)
}

fn admit_report(
    session: &mut Session,
    setup: &Setup,
    request: &BuildRequest,
    source: &Path,
    report: &Path,
    schema: &str,
    profile: &Value,
) -> Result<()> {
    fs::write(
        request
            .evidence
            .join(format!("{schema}-admission-profile.json")),
        serde_json::to_vec_pretty(&json!({
            "profile": profile,
            "report": report,
            "report_sha256": format!("{:x}", Sha256::digest(fs::read(report)?)),
        }))?,
    )?;
    let mut schema_command = python(setup)?;
    schema_command
        .arg("schema-admit")
        .arg(source)
        .arg(schema)
        .arg(report)
        .arg(tool(setup, "mantle-contract-profile")?);
    let schema_checked = session.run(&format!("mantle-schema-{schema}"), &mut schema_command)?;
    let schema_evidence = request
        .evidence
        .join(format!("{schema}-schema-admission.json"));
    fs::write(&schema_evidence, &schema_checked.stdout)?;
    ensure!(
        schema_checked.status == ProcessStatus::Success,
        "The corrected Mantle {schema} JSON Schema rejected the native report: {}",
        schema_checked.stderr
    );
    let expression = request.evidence.join(format!("{schema}-admission.ncl"));
    let contract_relative = format!("schemas/machine-contracts/{schema}.contract.ncl");
    let contract = source.join(&contract_relative);
    let contract_hash = profile["corrected"]["sha256"]
        .get(contract_relative.as_str())
        .context("The corrected Mantle contract hash is absent")?;
    fs::write(
        &expression,
        format!(
            "let Report = import {} in (import {}) | Report\n",
            ncl(contract.to_str().context("Invalid report contract path")?)?,
            ncl(report.to_str().context("Invalid report path")?)?
        ),
    )?;
    let mut command = isolated(setup, request, tool(setup, "mantle-nickel")?)?;
    command
        .args(["export", "--format", "json"])
        .arg(&expression);
    let checked = session.run(&format!("mantle-contract-{schema}"), &mut command)?;
    fs::write(
        request
            .evidence
            .join(format!("{schema}-contract-admission.json")),
        serde_json::to_vec_pretty(&json!({
            "schema_admission": schema_evidence, "nickel": checked,
            "contract": contract, "contract_sha256": contract_hash,
        }))?,
    )?;
    ensure!(
        checked.status == ProcessStatus::Success,
        "The corrected Mantle {schema} contract rejected the native report: {}",
        checked.stderr
    );
    Ok(())
}

fn process_result(output: &ProcessOutput, phase: &str) -> BuildResult {
    result(
        Outcome::from_process(output),
        format!("Mantle {phase}: {}", output.stderr),
        json!({"phase": phase, "process": output}),
    )
}

fn control_evidence(
    request: &BuildRequest,
    phase: &str,
    outcome: Outcome,
    native_failure: bool,
    observations: &[(PathBuf, String)],
) -> Value {
    let Some(control) = request.control.as_deref() else {
        return Value::Null;
    };
    let (expected_phase, cause) = match control {
        "compile-failure" => ("realization", "compile-error"),
        "invalid-dependency" => ("realization", "dependency-checksum"),
        "stale-generation" => ("evaluation", "stale-input-identity"),
        "timeout" => ("realization", "build-script-timeout"),
        _ => return Value::Null,
    };
    let eligible = phase == expected_phase
        && match control {
            "stale-generation" => outcome == Outcome::Fail,
            "timeout" => outcome == Outcome::Timeout && native_failure,
            _ => outcome == Outcome::Fail && native_failure,
        };
    let mut evidence = Vec::new();
    if eligible {
        for (path, text) in observations {
            let diagnostic = match control {
                "compile-failure" => text.lines().find(|line| {
                    line.contains("error: compiler-lab controlled compilation failure")
                }),
                "invalid-dependency" => text.lines().find(|line| {
                    (line.contains("checksum for `itoa v")
                        && line.contains("changed between lock files"))
                        || line.contains("failed to verify the checksum of `itoa v")
                }),
                "stale-generation" => text
                    .lines()
                    .find(|line| line.contains("stale-generation: source identity differs")),
                "timeout" => {
                    let entered = text
                        .lines()
                        .find(|line| line.contains("compiler-lab:timeout-control-entered"));
                    let deadline = text
                        .lines()
                        .find(|line| line.contains("compiler-lab:mantle-build-deadline-exit=124"));
                    if let (Some(entered), Some(deadline)) = (entered, deadline) {
                        evidence.push(json!({"path": path, "excerpt": entered}));
                        Some(deadline)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(excerpt) = diagnostic {
                evidence.push(json!({"path": path, "excerpt": excerpt}));
                break;
            }
        }
    }
    json!({"schema": 1, "control": control, "phase": phase, "cause": cause,
        "matched": !evidence.is_empty(), "evidence": evidence})
}

fn native_failure_observations(
    request: &BuildRequest,
    native: &Value,
) -> Result<(bool, Vec<(PathBuf, String)>)> {
    let failures = native["failed"]
        .as_array()
        .context("Mantle failure report lacks native causes")?;
    let native_failure = failures.len() == 1
        && failures[0]["phase"] == "build"
        && matches!(
            failures[0]["error_class"].as_str(),
            Some("sandbox" | "builder")
        )
        && (request.control.as_deref() != Some("timeout")
            || failures[0]["message"].as_str().is_some_and(|message| {
                message.contains("exit status: 124") || message.contains("exit code: 124")
            }));
    let mut observations = Vec::new();
    for entry in fs::read_dir(&request.evidence)? {
        let entry = entry?;
        if entry.file_type()?.is_file()
            && entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("native-failure-"))
        {
            let path = entry.path();
            let text = fs::read_to_string(&path)?;
            observations.push((path, text));
        }
    }
    observations.sort_by(|left, right| left.0.cmp(&right.0));
    Ok((native_failure, observations))
}

fn write_recipe(
    session: &mut Session,
    setup: &Setup,
    request: &BuildRequest,
    vendor: &Path,
) -> Result<(PathBuf, String)> {
    let archive = request.evidence.join("source.tar");
    let mut command = python(setup)?;
    command
        .arg("archive")
        .arg(&request.source)
        .arg(vendor)
        .arg(&archive);
    let output = session.run("mantle-source-archive", &mut command)?;
    ensure!(
        output.status == ProcessStatus::Success,
        "Mantle source archive failed: {}",
        output.stderr
    );
    let source_hash = output.stdout.trim();
    ensure!(
        source_hash.len() == 64 && source_hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid source archive identity"
    );
    let mut roots = BTreeSet::new();
    roots.insert(store_root(&setup.toolchain)?);
    for name in [
        "mantle-shell",
        "mantle-busybox",
        "mantle-coreutils",
        "mantle-git",
        "mantle-tar",
        "mantle-linker",
        "mantle-ld",
    ] {
        roots.insert(store_root(tool(setup, name)?)?);
    }
    let mut closure = Command::new(tool(setup, "mantle-nix-store")?);
    closure.args(["--query", "--requisites"]).args(&roots);
    let output = session.run("mantle-declared-tool-closure", &mut closure)?;
    ensure!(
        output.status == ProcessStatus::Success,
        "Mantle declared tool closure is absent: {}",
        output.stderr
    );
    let inputs = output
        .stdout
        .lines()
        .map(|line| {
            ensure!(
                Path::new(line).exists(),
                "A declared Mantle compiler input is absent: {line}"
            );
            ensure!(
                store_root(Path::new(line))? == Path::new(line),
                "Invalid declared compiler root"
            );
            ncl(line)
        })
        .collect::<Result<BTreeSet<_>>>()?;
    ensure!(!inputs.is_empty(), "Mantle compiler closure is empty");
    fs::write(
        request.evidence.join("declared-inputs.json"),
        serde_json::to_vec_pretty(&inputs)?,
    )?;
    let cargo = setup.toolchain.join("bin/cargo");
    let rustc = setup.toolchain.join("bin/rustc");
    let binary = match request.project.as_str() {
        "corpus" => "corpus-consumer",
        "compiler-lab" => "compiler-lab",
        _ => anyhow::bail!("Unsupported Mantle project"),
    };
    ensure!(
        matches!(request.profile.as_str(), "dev" | "debug" | "release"),
        "Unsupported Mantle profile"
    );
    ensure!(
        request.features.iter().all(|feature| feature
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_/ .".contains(&b))
            && !feature.contains(' ')),
        "Invalid Mantle feature selection"
    );
    let profile_flag = if request.profile == "release" {
        " --profile release"
    } else {
        " --profile dev"
    };
    let profile_dir = if request.profile == "release" {
        "release"
    } else {
        "debug"
    };
    let feature_flags = if request.features.is_empty() {
        String::new()
    } else {
        format!(" --features {}", quote(&request.features.join(",")))
    };
    let common = format!(
        "--locked --offline --target {}{profile_flag}{feature_flags} --config /build/vendor/.lab-cargo-config.toml",
        quote(&request.target)
    );
    let tar = quote(
        tool(setup, "mantle-tar")?
            .to_str()
            .context("Invalid tar path")?,
    );
    let cargo_build = format!(
        "{} build -vv {common} --workspace --bin {binary}",
        quote(cargo.to_str().context("Invalid Cargo path")?)
    );
    let cargo_build = if request.control.as_deref() == Some("timeout") {
        let timeout = tool(setup, "mantle-coreutils")?.join("bin/timeout");
        format!(
            r#"set +e
{} --signal=TERM --kill-after=1s 10s {cargo_build} > /build/native-control-build.log 2>&1
build_status=$?
set -e
cat /build/native-control-build.log
if [ "$build_status" -eq 124 ]; then
  printf '%s\n' 'compiler-lab:mantle-build-deadline-exit=124' >&2
fi
if [ "$build_status" -ne 0 ]; then
  exit "$build_status"
fi"#,
            quote(timeout.to_str().context("Invalid coreutils timeout path")?)
        )
    } else {
        cargo_build
    };
    let script = format!(
        r#"set -eu
mkdir -p /build/home /build/cargo-home /build/target
cd /build
for archive in /nix/store/*-lab-source-{source_hash}.tar; do
  test -f "$archive"
  {tar} -xf "$archive"
done
chmod -R u+w /build/source /build/vendor
cd /build/source
{cargo_build}
{cargo} test -vv {common} --workspace > "$tests" 2>&1
cp /build/target/{target}/{profile_dir}/{binary} "$out"
"#,
        cargo = quote(cargo.to_str().context("Invalid Cargo path")?),
        target = request.target
    );
    let path = std::env::join_paths([
        setup.toolchain.join("bin"),
        tool(setup, "mantle-coreutils")?.join("bin"),
        tool(setup, "mantle-git")?
            .parent()
            .context("Missing declared Git parent")?
            .to_owned(),
        tool(setup, "mantle-linker")?
            .parent()
            .context("Missing linker parent")?
            .to_owned(),
        tool(setup, "mantle-ld")?
            .parent()
            .context("Missing declared ld parent")?
            .to_owned(),
        tool(setup, "mantle-shell")?
            .parent()
            .context("Missing shell parent")?
            .to_owned(),
    ])?;
    let env = json!({
        "PATH": path.to_str().context("Invalid build PATH")?, "HOME": "/build/home",
        "CARGO_HOME": "/build/cargo-home", "CARGO_TARGET_DIR": "/build/target", "CARGO_NET_OFFLINE": "true", "CARGO_TERM_COLOR": "never",
        "RUSTC": rustc, "RUSTDOC": setup.toolchain.join("bin/rustdoc"),
        "RUSTFLAGS": format!("-C linker={}", tool(setup, "mantle-linker")?.display()),
        "CC": tool(setup, "mantle-linker")?, "SOURCE_DATE_EPOCH": "1", "TZ": "UTC",
    });
    fs::write(
        request.evidence.join("effective-builder-settings.json"),
        serde_json::to_vec_pretty(&json!({
            "environment": env,
            "ld": tool(setup, "mantle-ld")?,
            "declared_store_roots": roots,
        }))?,
    )?;
    let env_text = env
        .as_object()
        .context("Invalid Mantle environment")?
        .iter()
        .map(|(key, value)| {
            Ok(format!(
                "{} = {}",
                ncl(key)?,
                ncl(value.as_str().context("Invalid Mantle environment value")?)?
            ))
        })
        .collect::<Result<Vec<_>>>()?
        .join(",\n");
    let recipe = format!(
        r#"let mantle = import "lib.ncl" in
let source = mantle.fetchurl {{
  name = "lab-source-{source_hash}.tar",
  url = {url},
  hash = "{source_hash}",
}} in
{{
  name = "compiler-lab-validation",
  system = 'x86_64-linux,
  builder = {shell},
  args = ["-c", {script}],
  outputs = ["out", "tests"],
  inputs = [source, {inputs}],
  env = {{ {env_text} }},
  addressing_mode = 'input-addressed,
  sandbox = 'native,
}} | mantle.Derivation
"#,
        url = ncl(&format!("file://{}", archive.display()))?,
        shell = ncl(tool(setup, "mantle-shell")?
            .to_str()
            .context("Invalid shell path")?)?,
        script = ncl(&script)?,
        inputs = inputs.into_iter().collect::<Vec<_>>().join(", ")
    );
    let path = request.evidence.join("build.ncl");
    if request.control.as_deref() == Some("stale-generation") {
        let previous_state = if request.fresh {
            request
                .state
                .parent()
                .context("Mantle state has no parent")?
                .join("retained")
        } else {
            request.state.clone()
        };
        let previous = previous_state.join("last-build.ncl");
        let old_hash = fs::read_to_string(previous_state.join("last-source-sha256"))
            .context("Mantle stale control needs a previous generated recipe")?;
        ensure!(
            previous.is_file() && old_hash != source_hash,
            "Mantle stale control needs changed source bytes"
        );
        fs::copy(previous, request.evidence.join("stale-build.ncl"))?;
        fs::write(
            request.evidence.join("stale-input-identities.json"),
            serde_json::to_vec_pretty(&json!({
                "previous_source_sha256": old_hash, "requested_source_sha256": source_hash,
                "previous_recipe": request.evidence.join("stale-build.ncl"),
            }))?,
        )?;
        fs::write(
            &path,
            format!(
                "let old = import \"stale-build.ncl\" in\nif {} == {} then old else std.fail_with \"stale-generation: source identity differs\"\n",
                ncl(&old_hash)?,
                ncl(source_hash)?
            ),
        )?;
    } else {
        fs::write(&path, &recipe)?;
        fs::write(request.state.join("last-build.ncl"), &recipe)?;
        fs::write(request.state.join("last-source-sha256"), source_hash)?;
    }
    Ok((path, source_hash.to_owned()))
}

fn initialize_owned_state(request: &BuildRequest) -> Result<()> {
    for directory in [
        &request.evidence,
        &request.state,
        &request.state.join("home"),
        &request.state.join("tmp"),
        &request.state.join("outputs"),
        &request.state.join("native"),
    ] {
        fs::create_dir_all(directory)?;
    }
    Ok(())
}

pub fn build(session: &mut Session, setup: &Setup, request: &BuildRequest) -> Result<BuildResult> {
    ensure!(
        request.adapter == Adapter::Mantle,
        "Wrong adapter for Mantle"
    );
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Ok(result(
            Outcome::Unsupported,
            "Mantle realization needs x86_64 Linux, bubblewrap, and user namespaces. Darwin realization is unavailable.",
            json!({"pins": serde_json::from_str::<Value>(PINS)?}),
        ));
    }
    if request.target != "x86_64-unknown-linux-gnu" || request.target != setup.target {
        return Ok(result(
            Outcome::Unsupported,
            "The pinned Mantle interchange emitter supports the native x86_64 Linux target only",
            Value::Null,
        ));
    }
    if request.control.as_deref().is_some_and(|control| {
        !matches!(
            control,
            "compile-failure" | "invalid-dependency" | "stale-generation" | "timeout"
        )
    }) {
        return Ok(result(
            Outcome::Unsupported,
            "Unsupported Mantle negative control",
            Value::Null,
        ));
    }
    ensure!(
        request.offline,
        "Mantle correctness builds need offline mode"
    );
    initialize_owned_state(request)?;
    let source = match setup.sources.get("mantle") {
        Some(path) if path.join("lib/lib.ncl").is_file() => path,
        _ => {
            return Ok(result(
                Outcome::Unavailable,
                "Mantle needs its pinned upstream source",
                Value::Null,
            ));
        }
    };
    let contract_source = match setup.sources.get("mantle-contract-profile") {
        Some(path) if path.is_absolute() && path.is_dir() && path != source => path,
        _ => {
            return Ok(result(
                Outcome::Unavailable,
                "Mantle needs its explicit corrected report contract source",
                Value::Null,
            ));
        }
    };
    for name in [
        "mantle",
        "mantle-python",
        "mantle-driver",
        "mantle-nickel",
        "mantle-bwrap",
        "mantle-fusermount3",
        "mantle-busybox",
        "mantle-shell",
        "mantle-coreutils",
        "mantle-git",
        "mantle-tar",
        "mantle-linker",
        "mantle-ld",
        "mantle-contract-profile",
        "mantle-nix",
        "mantle-nix-store",
    ] {
        if let Err(error) = tool(setup, name) {
            return Ok(result(Outcome::Unavailable, error.to_string(), Value::Null));
        }
    }
    if !setup.toolchain.join("bin/rustc").is_file() || !setup.toolchain.join("bin/cargo").is_file()
    {
        return Ok(result(
            Outcome::Unavailable,
            "Mantle needs its declared compiler and Cargo executables",
            Value::Null,
        ));
    }
    let profile_path = tool(setup, "mantle-contract-profile")?;
    let profile_bytes = fs::read(profile_path)?;
    let profile_hash = format!("{:x}", Sha256::digest(&profile_bytes));
    ensure!(
        setup
            .identities
            .get("mantle-report-contract-profile-sha256")
            == Some(&profile_hash),
        "The Mantle corrected report profile identity differs from setup"
    );
    let declared_profile: Value = serde_json::from_slice(&profile_bytes)?;
    let pins: Value = serde_json::from_str(PINS)?;
    ensure!(
        declared_profile["id"] == pins["report_contract_profile"]["id"]
            && declared_profile["profile_path"].as_str() == profile_path.to_str(),
        "The Mantle report profile declaration differs"
    );
    let mut runtime_paths: BTreeMap<&str, &Path> = setup
        .tools
        .iter()
        .filter(|(name, _)| {
            (name.as_str() == "mantle" || name.starts_with("mantle-"))
                && name.as_str() != "mantle-contract-profile"
        })
        .map(|(name, path)| (name.as_str(), path.as_path()))
        .collect();
    let compiler_paths =
        ["rustc", "cargo", "rustdoc"].map(|name| setup.toolchain.join("bin").join(name));
    for (name, path) in ["compiler-rustc", "compiler-cargo", "compiler-rustdoc"]
        .into_iter()
        .zip(&compiler_paths)
    {
        runtime_paths.insert(name, path);
    }
    let recorded_tools = declared_profile["runtime_tools"]
        .as_object()
        .context("The Mantle report profile lacks runtime tool identities")?;
    ensure!(
        recorded_tools.len() == runtime_paths.len(),
        "The Mantle runtime tool set differs"
    );
    for (name, path) in &runtime_paths {
        let identity = recorded_tools
            .get(*name)
            .with_context(|| format!("The Mantle profile lacks runtime tool {name}"))?;
        ensure!(
            path.to_str() == identity["path"].as_str(),
            "The Mantle raw runtime invocation path differs: {name}"
        );
        if let Some(expected) = identity["sha256"].as_str() {
            ensure!(
                path.is_file() && executable_hash(path)? == expected,
                "The Mantle runtime executable digest differs: {name}"
            );
        } else {
            ensure!(
                path.is_dir() && identity["nar_hash"].is_string(),
                "The Mantle runtime directory identity is absent: {name}"
            );
        }
    }
    let mut profile_check = python(setup)?;
    profile_check
        .arg("check-profile")
        .arg(source)
        .arg(contract_source)
        .arg(profile_path)
        .arg(serde_json::to_string(&runtime_paths)?)
        .arg(&request.evidence);
    let profile_checked =
        session.run("mantle-contract-profile-prerequisite", &mut profile_check)?;
    if profile_checked.status != ProcessStatus::Success {
        return Ok(result(
            Outcome::Unavailable,
            format!(
                "Mantle corrected contract profile prerequisite failed: {}",
                profile_checked.stderr
            ),
            json!({"phase": "contract-profile-prerequisite", "process": profile_checked}),
        ));
    }
    let contract_profile = declared_profile;
    fs::write(
        request.evidence.join("effective-settings.json"),
        serde_json::to_vec_pretty(&json!({
            "pins": pins, "compiler": setup.toolchain,
            "target": request.target, "profile": request.profile, "features": request.features, "default_features": true,
            "source": request.source, "vendor_store": setup.root.join("mantle/vendor"),
            "state": request.state.join("native"), "output_store": request.state.join("outputs"),
            "logical_store_prefix": "/nix/store", "store_backend": "snix",
            "network": "outer bubblewrap network namespace plus inner native sandbox",
            "substitution": false, "hermeticity": "practical with an explicit complete local tool closure",
            "workspace_reuse": "whole derivation only", "tool_identities": setup.identities,
            "recipe_source": source, "report_contract_source": contract_source,
            "report_contract_profile": contract_profile,
            "builder_tools": {
                "cc": tool(setup, "mantle-linker")?,
                "ld": tool(setup, "mantle-ld")?,
            },
        }))?,
    )?;
    let mut prerequisites = base(setup, request)?;
    prerequisites.args(["--json", "doctor", "--profile", "build"]);
    let prerequisites = session.run("mantle-prerequisites", &mut prerequisites)?;
    fs::write(request.evidence.join("doctor.json"), &prerequisites.stdout)?;
    if prerequisites.status != ProcessStatus::Success {
        return Ok(result(
            Outcome::Unavailable,
            format!(
                "Mantle prerequisite check failed. stdout: {} stderr: {}",
                prerequisites.stdout, prerequisites.stderr
            ),
            json!({"phase": "prerequisites", "process": prerequisites, "report_contract_profile": contract_profile}),
        ));
    }
    admit_report(
        session,
        setup,
        request,
        contract_source,
        &request.evidence.join("doctor.json"),
        "doctor-report",
        &contract_profile,
    )?;
    let vendor = match vendor_path(setup, request) {
        Ok(path) => path,
        Err(error) => {
            return Ok(result(
                Outcome::Unavailable,
                error.to_string(),
                json!({"report_contract_profile": contract_profile}),
            ));
        }
    };
    let (recipe, source_hash) = write_recipe(session, setup, request, &vendor)?;
    let imports = source.join("lib");
    let mut evaluate = base(setup, request)?;
    evaluate.arg("eval").arg(&recipe).arg("-I").arg(&imports);
    let evaluated = session.run("mantle-evaluation", &mut evaluate)?;
    fs::write(request.evidence.join("evaluation.json"), &evaluated.stdout)?;
    let evaluation_stderr = request.evidence.join("evaluation.stderr");
    fs::write(&evaluation_stderr, &evaluated.stderr)?;
    if evaluated.status != ProcessStatus::Success {
        let mut failed = process_result(&evaluated, "evaluation");
        failed.native_report["control_evidence"] = control_evidence(
            request,
            "evaluation",
            failed.outcome,
            false,
            &[(evaluation_stderr, evaluated.stderr)],
        );
        failed.native_report["report_contract_profile"] = contract_profile;
        return Ok(failed);
    }
    let mut plan = base(setup, request)?;
    plan.args(["--json", "build", "--plan", "--no-substitute"])
        .arg(&recipe)
        .arg("-I")
        .arg(&imports);
    let planned = session.run("mantle-planning", &mut plan)?;
    fs::write(request.evidence.join("plan.json"), &planned.stdout)?;
    if planned.status != ProcessStatus::Success {
        let mut failed = process_result(&planned, "planning");
        failed.native_report["report_contract_profile"] = contract_profile;
        return Ok(failed);
    }
    admit_report(
        session,
        setup,
        request,
        contract_source,
        &request.evidence.join("plan.json"),
        "build-plan-report",
        &contract_profile,
    )?;
    let interchange = request.evidence.join("interchange");
    let mut realize = base(setup, request)?;
    realize
        .args(["--json", "build", "--no-substitute", "--jobs", "1"])
        .arg(&recipe)
        .arg("-I")
        .arg(&imports)
        .arg("--interchange-dir")
        .arg(&interchange);
    let realized = session.run("mantle-realization", &mut realize)?;
    let report = request.evidence.join("crunch-build-report-v1.json");
    fs::write(&report, &realized.stdout)?;
    if matches!(
        realized.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit
    ) {
        let mut stopped = process_result(&realized, "realization");
        stopped.native_report["control_evidence"] =
            control_evidence(request, "realization", stopped.outcome, false, &[]);
        stopped.native_report["report_contract_profile"] = contract_profile;
        return Ok(stopped);
    }
    admit_report(
        session,
        setup,
        request,
        contract_source,
        &report,
        "build-json-report",
        &contract_profile,
    )?;
    let mut admit = python(setup)?;
    admit
        .arg("admit")
        .arg(contract_source)
        .arg(profile_path)
        .arg(&report)
        .arg(&interchange)
        .arg(&recipe)
        .arg(request.state.join("native"))
        .arg(request.state.join("outputs"))
        .arg(if realized.status == ProcessStatus::Success {
            "success"
        } else {
            "failed"
        });
    let admitted = session.run("mantle-native-report-admission", &mut admit)?;
    ensure!(
        admitted.status == ProcessStatus::Success,
        "Mantle native report failed admission: {}",
        admitted.stderr
    );
    fs::write(
        request.evidence.join("native-admission.json"),
        &admitted.stdout,
    )?;
    let admitted: Value = serde_json::from_str(&admitted.stdout)?;
    let native: Value = serde_json::from_str(&realized.stdout)?;
    if realized.status != ProcessStatus::Success {
        let (native_failure, observations) = native_failure_observations(request, &native)?;
        let candidate = if request.control.as_deref() == Some("timeout") {
            Outcome::Timeout
        } else {
            Outcome::Fail
        };
        let mut control = control_evidence(
            request,
            "realization",
            candidate,
            native_failure,
            &observations,
        );
        if candidate == Outcome::Timeout && control["matched"] == true {
            let message = native["failed"][0]["message"]
                .as_str()
                .context("Mantle timeout lacks its native exit cause")?;
            let exit = if message.contains("exit status: 124") {
                "exit status: 124"
            } else {
                "exit code: 124"
            };
            control["evidence"]
                .as_array_mut()
                .context("Mantle control evidence is not an array")?
                .push(json!({"path": report, "excerpt": exit}));
        }
        let outcome = if candidate == Outcome::Timeout && control["matched"] == true {
            Outcome::Timeout
        } else {
            Outcome::Fail
        };
        return Ok(result(
            outcome,
            realized.stderr,
            json!({
                "report": native, "interchange": admitted["interchange"], "control_evidence": control,
                "report_contract_profile": contract_profile,
            }),
        ));
    }
    let products = admitted["products"]
        .as_array()
        .context("Mantle admission lacks products")?
        .iter()
        .map(|path| {
            path.as_str()
                .map(PathBuf::from)
                .context("Invalid Mantle product path")
        })
        .collect::<Result<Vec<_>>>()?;
    let execution = admitted["compiler_execution"] == true;
    let cached = admitted["reuse"]["root_cached"] == true;
    let execution_required = request.fresh || request.revision == "cold" || !cached;
    let outcome = if execution_required && !execution {
        Outcome::Unverified
    } else {
        Outcome::Pass
    };
    Ok(BuildResult { outcome, products, tests_passed: admitted["tests_passed"] == true,
        native_report: json!({"report": native, "interchange": admitted["interchange"], "compiler_execution": execution, "source_sha256": source_hash, "report_contract_profile": contract_profile}),
        reuse: admitted["reuse"].clone(),
        detail: "Mantle owns evaluation, planning, sandbox realization, and whole-workspace cache admission. The common campaign must check product semantics.".into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_output_store_exists_before_native_planning_and_survives_reuse() {
        let temp = tempfile::tempdir().unwrap();
        let mut request = control_request("compile-failure");
        request.state = temp.path().join("state");
        request.evidence = temp.path().join("evidence");
        assert!(!request.state.exists());
        initialize_owned_state(&request).unwrap();
        assert!(request.state.join("outputs").is_dir());
        assert!(request.state.join("native").is_dir());
        let retained = request.state.join("outputs/retained-product");
        fs::write(&retained, "retained").unwrap();
        initialize_owned_state(&request).unwrap();
        assert_eq!(fs::read_to_string(retained).unwrap(), "retained");
        let blocked = request.state.join("blocked");
        fs::write(&blocked, "not a directory").unwrap();
        request.state = blocked;
        assert!(initialize_owned_state(&request).is_err());
    }

    #[test]
    fn compiler_inputs_must_use_declared_store_roots() {
        assert!(store_root(Path::new("/usr/bin/rustc")).is_err());
        assert_eq!(
            store_root(Path::new(
                "/nix/store/00000000000000000000000000000000-rust/bin/rustc"
            ))
            .unwrap(),
            PathBuf::from("/nix/store/00000000000000000000000000000000-rust")
        );
    }

    #[test]
    fn generated_nickel_rejects_interpolation() {
        assert!(ncl("%{untrusted}").is_err());
        assert_eq!(quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn native_failures_and_timeouts_remain_distinct() {
        let mut output = ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: ProcessStatus::Failure,
            exit_code: Some(1),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: String::new(),
            stderr: "native compilation failure".into(),
            elapsed_ms: 1,
        };
        assert_eq!(
            process_result(&output, "realization").outcome,
            Outcome::Fail
        );
        output.status = ProcessStatus::Timeout;
        output.exit_code = None;
        assert_eq!(
            process_result(&output, "realization").outcome,
            Outcome::Timeout
        );
    }

    fn control_request(control: &str) -> BuildRequest {
        BuildRequest {
            adapter: Adapter::Mantle,
            source: PathBuf::new(),
            state: PathBuf::new(),
            evidence: PathBuf::new(),
            project: "corpus".into(),
            revision: control.into(),
            profile: "dev".into(),
            features: Vec::new(),
            target: "x86_64-unknown-linux-gnu".into(),
            offline: true,
            fresh: false,
            control: Some(control.into()),
        }
    }

    #[test]
    fn compilation_control_needs_its_native_phase_and_diagnostic() {
        let request = control_request("compile-failure");
        let observations = [(
            PathBuf::from("native.log"),
            "error: compiler-lab controlled compilation failure".into(),
        )];
        assert_eq!(
            control_evidence(&request, "realization", Outcome::Fail, true, &observations)["matched"],
            true
        );
        assert_eq!(
            control_evidence(&request, "planning", Outcome::Fail, true, &observations)["matched"],
            false
        );
        assert_eq!(
            control_evidence(&request, "realization", Outcome::Fail, false, &observations)["matched"],
            false
        );
        let unrelated = [(
            PathBuf::from("native.log"),
            "error: compiler executable is missing".into(),
        )];
        assert_eq!(
            control_evidence(&request, "realization", Outcome::Fail, true, &unrelated)["matched"],
            false
        );
    }

    #[test]
    fn dependency_control_needs_the_selected_package_checksum_error() {
        let request = control_request("invalid-dependency");
        let observations = [(
            PathBuf::from("native.log"),
            "error: checksum for `itoa v1.0.14` changed between lock files".into(),
        )];
        let evidence =
            control_evidence(&request, "realization", Outcome::Fail, true, &observations);
        assert_eq!(evidence["matched"], true);
        assert_eq!(evidence["cause"], "dependency-checksum");
        let unrelated = [(
            PathBuf::from("native.log"),
            "error: failed to download itoa".into(),
        )];
        assert_eq!(
            control_evidence(&request, "realization", Outcome::Fail, true, &unrelated)["matched"],
            false
        );
    }

    #[test]
    fn stale_control_needs_native_evaluation_rejection() {
        let request = control_request("stale-generation");
        let observations = [(
            PathBuf::from("evaluation.stderr"),
            "stale-generation: source identity differs".into(),
        )];
        assert_eq!(
            control_evidence(&request, "evaluation", Outcome::Fail, false, &observations)["matched"],
            true
        );
        assert_eq!(
            control_evidence(&request, "realization", Outcome::Fail, true, &observations)["matched"],
            false
        );
    }

    #[test]
    fn timeout_control_needs_both_entry_and_deadline_evidence() {
        let request = control_request("timeout");
        let entry = [(
            PathBuf::from("native.log"),
            "compiler-lab:timeout-control-entered".into(),
        )];
        let deadline = [(
            PathBuf::from("native.log"),
            "compiler-lab:mantle-build-deadline-exit=124".into(),
        )];
        let both = [(
            PathBuf::from("native.log"),
            "compiler-lab:timeout-control-entered\ncompiler-lab:mantle-build-deadline-exit=124"
                .into(),
        )];
        assert_eq!(
            control_evidence(&request, "realization", Outcome::Timeout, true, &entry)["matched"],
            false
        );
        assert_eq!(
            control_evidence(&request, "realization", Outcome::Timeout, true, &deadline)["matched"],
            false
        );
        assert_eq!(
            control_evidence(&request, "realization", Outcome::Timeout, false, &both)["matched"],
            false
        );
        let evidence = control_evidence(&request, "realization", Outcome::Timeout, true, &both);
        assert_eq!(evidence["matched"], true);
        assert_eq!(evidence["evidence"].as_array().unwrap().len(), 2);
    }
}
