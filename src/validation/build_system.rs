//! Optional build-system checks. These checks do not prove compiler correctness.

mod buck_bazel;
#[cfg(test)]
mod cancellation;
mod control;
mod corpus;
mod mantle;
mod model;
mod nix;
mod reports;

use super::{CommonOptions, Outcome, Session, hash_file};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use model::{Adapter, BuildRequest, BuildResult, Product, Setup, Stage};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    Prefetch,
    Validate,
}

#[derive(Debug, Clone, clap::Args, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Select one or more optional real builders.
    #[arg(long, value_enum, required = true, value_delimiter = ',')]
    pub adapter: Vec<Adapter>,
    #[arg(long, value_enum, default_value = "validate")]
    pub phase: Phase,
    #[arg(long, default_value = ".tools/build-system/setup.json")]
    pub setup: PathBuf,
    /// Snapshot this compiler-lab source tree before any build.
    #[arg(long, default_value = ".")]
    pub source: PathBuf,
    #[arg(long, default_value = "release", value_parser = ["dev", "release"])]
    pub profile: String,
}

#[derive(Serialize)]
struct AdapterReport {
    adapter: Adapter,
    stages: Vec<Stage>,
    outcome: Outcome,
    detail: String,
}

impl AdapterReport {
    fn from_stages(adapter: Adapter, stages: Vec<Stage>, phase: Phase) -> Self {
        let (outcome, detail) = match stages
            .iter()
            .min_by_key(|stage| outcome_rank(stage.outcome))
        {
            None => (
                Outcome::Unverified,
                format!("No stage ran for {}.", adapter.name()),
            ),
            Some(stage) if stage.outcome == Outcome::Pass => (
                Outcome::Pass,
                match phase {
                    Phase::Prefetch => "Dependency acquisition only. No validation verdict.".into(),
                    Phase::Validate => String::new(),
                },
            ),
            Some(stage) => {
                let cause = match (stage.detail.as_str(), &stage.upstream) {
                    ("", Some(native)) if !native.detail.is_empty() => native.detail.as_str(),
                    ("", _) => stage.outcome.label(),
                    (detail, _) => detail,
                };
                let request = &stage.request;
                let mode = if request.fresh { "fresh" } else { "retained" };
                let detail = super::sentence(format!(
                    "{} {}/{} ({mode}): {cause}",
                    adapter.name(),
                    request.project,
                    request.revision
                ));
                (stage.outcome, detail)
            }
        };
        Self {
            adapter,
            stages,
            outcome,
            detail,
        }
    }
}

pub fn run(mut options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("request.json", &options)?;
    let mut adapters = Vec::new();
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        let selected = options.adapter.len();
        options
            .adapter
            .retain(|adapter| *adapter != Adapter::Mantle);
        if options.adapter.len() != selected {
            adapters.push(AdapterReport {
                adapter: Adapter::Mantle,
                stages: Vec::new(),
                outcome: Outcome::Unavailable,
                detail: super::sentence(
                    "The pinned Mantle interchange needs x86_64 Linux, bubblewrap, and enabled user namespaces"
                        .into(),
                ),
            });
        }
    }
    let result = if options.adapter.is_empty() {
        Ok(())
    } else {
        campaign(&options, &mut session, &mut adapters)
    };
    let error_detail;
    let (outcome, detail) = match &result {
        Ok(()) => adapter_verdict(&adapters),
        Err(error) => {
            error_detail = super::sentence(format!("{error:#}"));
            (reports::error_outcome(error), Some(error_detail.as_str()))
        }
    };
    let passed = result.is_ok() && outcome == Outcome::Pass;
    session.finish(&serde_json::json!({
        "schema": 1, "kind": "build-system", "phase": options.phase,
        "outcome": outcome,
        "adapters": adapters,
        "detail": detail,
        "reference": "Direct Cargo with the same compiler, source, lockfile, target, profile, and feature selection",
        "trust_boundary": "Native reports describe upstream observations. The lab checks products separately. These checks do not prove compiler correctness, global reproducibility, or sandbox completeness.",
        "acquisition": "Prefetch permits downloads. Validation forbids downloads and remote substitution. Prefetch success is not a validation verdict.",
    }), passed)
}

/// A setup path must be absolute, and the refusal names it.
fn require_absolute(label: &str, path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute(),
        "The setup {label} path is not absolute at {}",
        path.display()
    );
    Ok(())
}

/// Keep the outcome and detail from the same adapter. The first equal rank wins.
fn adapter_verdict(adapters: &[AdapterReport]) -> (Outcome, Option<&str>) {
    match adapters
        .iter()
        .min_by_key(|report| outcome_rank(report.outcome))
    {
        Some(report) => (
            report.outcome,
            (report.outcome != Outcome::Pass).then_some(report.detail.as_str()),
        ),
        None => (Outcome::Fail, None),
    }
}

fn campaign(
    options: &Options,
    session: &mut Session,
    output: &mut Vec<AdapterReport>,
) -> Result<()> {
    ensure!(
        options
            .adapter
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .len()
            == options.adapter.len(),
        "Adapter selections must be unique"
    );
    let bytes = fs::read(&options.setup).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            crate::process::AbsentPrerequisite {
                subject: "The build-system setup".to_owned(),
                path: options.setup.display().to_string(),
                advice: "Run python3 nix/setup-build-system.py to create it".to_owned(),
            }
            .into()
        } else {
            anyhow::Error::new(error).context(format!(
                "The build-system setup is unreadable at {}",
                options.setup.display()
            ))
        }
    })?;
    let setup: Setup = serde_json::from_slice(&bytes).with_context(|| {
        format!(
            "The build-system setup does not decode at {}",
            options.setup.display()
        )
    })?;
    ensure!(
        setup.schema == 1,
        "The build-system setup at {} has schema {}, not 1",
        options.setup.display(),
        setup.schema
    );
    for (label, path) in [
        ("root", &setup.root),
        ("toolchain", &setup.toolchain),
        ("cargo_home", &setup.cargo_home),
    ] {
        require_absolute(label, path)?;
    }
    session.write("setup.json", &setup)?;
    let rustc = setup.toolchain.join("bin/rustc");
    let cargo = setup.toolchain.join("bin/cargo");
    for (label, tool, arguments) in [
        ("compiler-under-test", &rustc, vec!["-vV"]),
        ("cargo-under-test", &cargo, vec!["-V"]),
    ] {
        let process = reports::run_checked(session, label, Command::new(tool).args(arguments))
            .with_context(|| format!("Read the declared tool version at {}", tool.display()))?;
        if label == "compiler-under-test" {
            let release = process
                .stdout
                .lines()
                .find_map(|line| line.strip_prefix("release: "))
                .unwrap_or("absent");
            ensure!(
                release == options.common.toolchain.as_str(),
                "The compiler release is {release}, not the requested {}",
                options.common.toolchain
            );
            let host = process
                .stdout
                .lines()
                .find_map(|line| line.strip_prefix("host: "))
                .unwrap_or("absent");
            ensure!(
                host == setup.target,
                "The compiler host is {host}, not the setup target {}",
                setup.target
            );
        }
        session.write(
            &format!("identities/{label}.json"),
            &serde_json::json!({"path": tool, "blake3": hash_file(tool)?, "version": process}),
        )?;
    }
    let source = fs::canonicalize(&options.source).with_context(|| {
        format!(
            "The build-system source is absent at {}",
            options.source.display()
        )
    })?;
    let lab = session.root.join("snapshots/compiler-lab");
    let setup_root = setup.root.canonicalize().with_context(|| {
        format!(
            "The selected setup root is absent at {}",
            setup.root.display()
        )
    })?;
    corpus::copy_source(
        &source,
        &lab,
        &[session.root.as_path(), setup_root.as_path()],
    )?;
    for needed in ["Cargo.lock", "nix/package.nix"] {
        ensure!(
            lab.join(needed).is_file(),
            "The source at {} is not the compiler-lab workspace, which needs {needed}",
            options.source.display()
        );
    }
    corpus::preserve_identity(session, &lab, "compiler-lab")?;
    let revisions = corpus::revisions();
    let mut snapshots = BTreeMap::new();
    for revision in &revisions {
        let path = session.root.join("snapshots/corpus").join(revision.name);
        corpus::materialize(&path, revision)?;
        corpus::preserve_identity(session, &path, revision.name)?;
        corpus::preserve_revision(session, &path, revision)?;
        snapshots.insert(revision.name, path);
    }
    if options.phase == Phase::Prefetch {
        for name in ["cold", "lock-change"] {
            cargo_fetch(session, &setup, &snapshots[name])?;
        }
        cargo_fetch(session, &setup, &lab)?;
        for adapter in &options.adapter {
            let mut stages = Vec::new();
            let inputs = revisions
                .iter()
                .filter(|revision| {
                    revision.control.is_none()
                        || matches!(revision.control, Some("compile-failure" | "timeout"))
                })
                .map(|revision| ("corpus", revision.name, &snapshots[revision.name]))
                .chain(std::iter::once(("compiler-lab", "self-probe", &lab)));
            for (project, revision, path) in inputs {
                let request = request(
                    session, options, &setup, *adapter, project, revision, path, false, false, None,
                )?;
                let result = prefetch(session, &setup, &request);
                let outcome = result
                    .as_ref()
                    .err()
                    .map(reports::error_outcome)
                    .unwrap_or(Outcome::Pass);
                stages.push(Stage {
                    request,
                    upstream: None,
                    products: Vec::new(),
                    outcome,
                    expected_negative: false,
                    detail: result
                        .err()
                        .map(|error| format!("{error:#}"))
                        .unwrap_or_else(|| {
                            "Pinned inputs are available for the offline stage".into()
                        }),
                });
            }
            output.push(AdapterReport::from_stages(*adapter, stages, options.phase));
        }
        return Ok(());
    }
    let mut reference = BTreeMap::new();
    for revision in revisions
        .iter()
        .filter(|revision| revision.control.is_none())
    {
        let features = if revision.feature {
            vec!["extra".to_owned()]
        } else {
            Vec::new()
        };
        let product = direct_reference(
            session,
            &options.profile,
            &setup,
            &snapshots[revision.name],
            "corpus",
            revision.name,
            &features,
        )?;
        let observed = reports::execute_product(
            session,
            &product,
            &format!("{}\n", revision.value),
            "cargo-reference-product",
        )?;
        ensure!(
            observed.checked,
            "The direct Cargo corpus reference differs from explicit expected results"
        );
        reference.insert(revision.name.to_owned(), observed);
    }
    session.write("reference/corpus-products.json", &reference)?;
    direct_controls(session, options, &setup, &snapshots)?;
    let reference_lab = direct_reference(
        session,
        &options.profile,
        &setup,
        &lab,
        "compiler-lab",
        "self-probe",
        &[],
    )?;
    let reference_probe = self_probe(session, &setup, &reference_lab, "reference-self-probe")?;
    session.write("reference/self-probe-semantics.json", &reference_probe.1)?;
    for adapter in &options.adapter {
        let mut stages = Vec::new();
        for revision in &revisions {
            for fresh in [false, true] {
                if revision.name == "warm" && fresh {
                    continue;
                }
                let request = request(
                    session,
                    options,
                    &setup,
                    *adapter,
                    "corpus",
                    revision.name,
                    &snapshots[revision.name],
                    true,
                    fresh,
                    revision.control,
                )?;
                if revision.control == Some("stale-generation") {
                    let mut primer = request.clone();
                    primer.source = snapshots["feature-selection"].clone();
                    primer.revision = "stale-generation-primer".into();
                    primer.features = vec!["extra".into()];
                    primer.control = None;
                    primer.evidence = request.evidence.join("primer");
                    fs::create_dir_all(&primer.evidence)?;
                    super::write_json(&primer.evidence.join("request.json"), &primer)?;
                    stages.push(evaluate(session, &setup, primer, Some(144), None)?);
                }
                stages.push(evaluate(
                    session,
                    &setup,
                    request,
                    Some(revision.value),
                    None,
                )?);
            }
        }
        for fresh in [false, true] {
            let request = request(
                session,
                options,
                &setup,
                *adapter,
                "compiler-lab",
                "self-probe",
                &lab,
                true,
                fresh,
                None,
            )?;
            stages.push(evaluate(
                session,
                &setup,
                request,
                None,
                Some(&reference_probe.1),
            )?);
        }
        let report = AdapterReport::from_stages(*adapter, stages, options.phase);
        session.write(&format!("adapters/{}/result.json", adapter.name()), &report)?;
        output.push(report);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn request(
    session: &Session,
    options: &Options,
    setup: &Setup,
    adapter: Adapter,
    project: &str,
    revision: &str,
    source: &Path,
    offline: bool,
    fresh: bool,
    control: Option<&str>,
) -> Result<BuildRequest> {
    let mode = if fresh { "fresh" } else { "retained" };
    let state = session
        .root
        .join("state")
        .join(adapter.name())
        .join(project)
        .join(if fresh { revision } else { "retained" });
    let evidence = session
        .root
        .join("adapters")
        .join(adapter.name())
        .join(project)
        .join(revision)
        .join(mode);
    fs::create_dir_all(&state)?;
    fs::create_dir_all(&evidence)?;
    let request = BuildRequest {
        adapter,
        source: source.to_owned(),
        state,
        evidence,
        project: project.into(),
        revision: revision.into(),
        profile: options.profile.clone(),
        features: if revision == "feature-selection" {
            vec!["extra".into()]
        } else {
            vec![]
        },
        target: setup.target.clone(),
        offline,
        fresh,
        control: control.map(str::to_owned),
    };
    super::write_json(&request.evidence.join("request.json"), &request)?;
    Ok(request)
}

fn prefetch(session: &mut Session, setup: &Setup, request: &BuildRequest) -> Result<()> {
    let identity = source_identity(&request.source, request.adapter)?;
    if matches!(
        request.adapter,
        Adapter::Buck2 | Adapter::Bazel | Adapter::BazelRulesRs
    ) {
        let mut fetch = cargo_command(setup, &request.source);
        fetch
            .arg("fetch")
            .arg("--locked")
            .arg("--target")
            .arg(&setup.target);
        reports::run_checked(session, "direct-cargo-fetch", &mut fetch).with_context(|| {
            format!(
                "Prefetch the Cargo reference for {}/{}",
                request.project, request.revision
            )
        })?;
    }
    let result = match request.adapter {
        Adapter::Mantle => mantle::prefetch(session, setup, request),
        Adapter::Buck2 | Adapter::Bazel | Adapter::BazelRulesRs => {
            buck_bazel::prefetch(session, setup, request)
        }
        _ => nix::prefetch(session, setup, request),
    };
    ensure!(
        source_identity(&request.source, request.adapter)? == identity,
        "The builder changed the common source snapshot"
    );
    result
}

fn build(session: &mut Session, setup: &Setup, request: &BuildRequest) -> Result<BuildResult> {
    let identity = source_identity(&request.source, request.adapter)?;
    let result = match request.adapter {
        Adapter::Mantle => mantle::build(session, setup, request),
        Adapter::Buck2 | Adapter::Bazel | Adapter::BazelRulesRs => {
            buck_bazel::build(session, setup, request)
        }
        _ => nix::build(session, setup, request),
    };
    ensure!(
        source_identity(&request.source, request.adapter)? == identity,
        "The builder changed the common source snapshot"
    );
    result
}

fn source_identity(source: &Path, adapter: Adapter) -> Result<String> {
    if matches!(adapter, Adapter::Bazel | Adapter::BazelRulesRs) {
        corpus::tree_identity_excluding(
            source,
            &[
                Path::new("Cargo.toml"),
                Path::new("Cargo.lock"),
                Path::new("target"),
                Path::new("MODULE.bazel.lock"),
            ],
        )
    } else {
        corpus::tree_identity(source)
    }
}

fn evaluate(
    session: &mut Session,
    setup: &Setup,
    request: BuildRequest,
    expected: Option<u32>,
    probe: Option<&Value>,
) -> Result<Stage> {
    let mut stage = Stage {
        request,
        upstream: None,
        products: Vec::new(),
        outcome: Outcome::Unverified,
        expected_negative: false,
        detail: String::new(),
    };
    let result = build(session, setup, &stage.request);
    match result {
        Err(error) => {
            stage.outcome = reports::error_outcome(&error);
            stage.detail = super::sentence(format!("{error:#}"));
        }
        Ok(upstream) => {
            stage.outcome = upstream.outcome;
            if let Some(control) = stage.request.control.as_deref() {
                stage.expected_negative = true;
                match control::admit(&stage.request, &upstream) {
                    Ok(()) => {
                        stage.outcome = Outcome::Pass;
                        stage.detail = super::sentence(format!(
                            "The intended native phase and cause establish negative control {control}"
                        ));
                    }
                    Err(error) => {
                        stage.outcome = if matches!(
                            upstream.outcome,
                            Outcome::Unavailable
                                | Outcome::Unsupported
                                | Outcome::StorageLimit
                                | Outcome::HarnessError
                                | Outcome::Unverified
                        ) {
                            upstream.outcome
                        } else {
                            Outcome::Fail
                        };
                        stage.detail = super::sentence(format!(
                            "Negative control {control} was not established: {error:#}"
                        ));
                    }
                }
            } else if upstream.outcome == Outcome::Pass {
                let checked = (|| -> Result<()> {
                    ensure!(
                        upstream.tests_passed,
                        "The builder did not establish test success"
                    );
                    ensure!(
                        !upstream.products.is_empty(),
                        "The builder must identify its application executables"
                    );
                    for (index, product) in upstream.products.iter().enumerate() {
                        let identity = hash_file(product)?;
                        if let Some(expected) = expected {
                            stage.products.push(reports::execute_product(
                                session,
                                product,
                                &format!("{expected}\n"),
                                "adapter-product",
                            )?);
                            ensure!(
                                stage.products.iter().all(|product| product.checked),
                                "The builder product differs from Cargo and explicit expected output"
                            );
                        } else {
                            let (checked, semantics) = self_probe(
                                session,
                                setup,
                                product,
                                &format!(
                                    "{}-{}-{index}-self-probe",
                                    stage.request.adapter.name(),
                                    if stage.request.fresh {
                                        "fresh"
                                    } else {
                                        "retained"
                                    }
                                ),
                            )?;
                            ensure!(
                                Some(&semantics) == probe,
                                "The builder self-probe differs from the Cargo reference"
                            );
                            stage.products.push(checked);
                        }
                        ensure!(
                            hash_file(product)? == identity,
                            "The executable changed during product checks"
                        );
                    }
                    Ok(())
                })();
                if let Err(error) = checked {
                    stage.outcome = match reports::error_outcome(&error) {
                        Outcome::HarnessError => Outcome::Fail,
                        outcome => outcome,
                    };
                    stage.detail = super::sentence(format!("{error:#}"));
                }
            }
            stage.upstream = Some(upstream);
        }
    }
    super::write_json(&stage.request.evidence.join("result.json"), &stage)?;
    Ok(stage)
}

fn cargo_command(setup: &Setup, source: &Path) -> Command {
    let mut command = Command::new(setup.toolchain.join("bin/cargo"));
    super::clean_environment(&mut command);
    command
        .current_dir(source)
        .env("RUSTC", setup.toolchain.join("bin/rustc"))
        .env("RUSTDOC", setup.toolchain.join("bin/rustdoc"))
        .env("CARGO_HOME", &setup.cargo_home)
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TERM_COLOR", "never");
    command
}

fn cargo_fetch(session: &mut Session, setup: &Setup, source: &Path) -> Result<()> {
    reports::run_checked(
        session,
        "prefetch-cargo-dependencies",
        cargo_command(setup, source)
            .env("CARGO_NET_OFFLINE", "false")
            .args(["fetch", "--locked"]),
    )
    .with_context(|| format!("Fetch pinned dependencies for {}", source.display()))?;
    Ok(())
}

fn direct_controls(
    session: &mut Session,
    options: &Options,
    setup: &Setup,
    snapshots: &BTreeMap<&str, PathBuf>,
) -> Result<()> {
    let stale = direct_reference(
        session,
        &options.profile,
        setup,
        &snapshots["stale-generation"],
        "corpus",
        "stale-generation",
        &[],
    )?;
    ensure!(
        reports::execute_product(session, &stale, "44\n", "valid-source-for-stale-generation")?
            .checked,
        "The stale-generation control source is invalid"
    );
    for control in ["compile-failure", "invalid-dependency", "timeout"] {
        let mut command = cargo_command(setup, &snapshots[control]);
        command
            .args([
                "build",
                "-vv",
                "--offline",
                "--locked",
                "--workspace",
                "--target",
                &setup.target,
                "--profile",
                &options.profile,
            ])
            .env(
                "CARGO_TARGET_DIR",
                session
                    .root
                    .join("reference-targets/controls")
                    .join(control),
            );
        let timeout = session.timeout;
        if control == "timeout" {
            session.timeout = Duration::from_millis(180_000);
        }
        let result = session.run(&format!("direct-cargo-{control}"), &mut command);
        session.timeout = timeout;
        let process = result?;
        let outcome = Outcome::from_process(&process);
        let marker = snapshots[control].join("consumer/timeout-control-entered");
        let marker_present = control == "timeout"
            && fs::read_to_string(&marker).is_ok_and(|text| text.contains(control::TIMEOUT_MARKER));
        let admission = control::admit_direct(
            control,
            outcome,
            &process.stdout,
            &process.stderr,
            marker_present,
        );
        let record = format!("reference/controls/{control}.json");
        session.write(
            &record,
            &serde_json::json!({
                "control": control, "outcome": outcome, "process": process,
                "expected_negative": true, "marker": marker, "marker_present": marker_present,
                "matched": admission.is_ok(),
            }),
        )?;
        admission.with_context(|| format!("Direct control record {record}"))?;
    }
    Ok(())
}

fn direct_reference(
    session: &mut Session,
    profile: &str,
    setup: &Setup,
    source: &Path,
    project: &str,
    revision: &str,
    features: &[String],
) -> Result<PathBuf> {
    let target = session
        .root
        .join("reference-targets")
        .join(project)
        .join(revision);
    let arguments = [
        "--offline",
        "--locked",
        "--workspace",
        "--target",
        &setup.target,
        "--profile",
        profile,
    ];
    let mut build = cargo_command(setup, source);
    build
        .arg("build")
        .args(arguments)
        .arg("--message-format=json-render-diagnostics")
        .env("CARGO_TARGET_DIR", &target);
    if !features.is_empty() {
        build.arg("--features").arg(features.join(","));
    }
    let result = reports::run_checked(session, "direct-cargo-build", &mut build)
        .with_context(|| format!("Build the Cargo reference for {project}/{revision}"))?;
    let product = reports::cargo_product(
        &result.stdout,
        if project == "corpus" {
            "corpus-consumer"
        } else {
            "compiler-lab"
        },
    )?;
    if project == "corpus" {
        let mut tests = cargo_command(setup, source);
        tests
            .arg("test")
            .args(arguments)
            .arg("--all-targets")
            .env("CARGO_TARGET_DIR", &target);
        if !features.is_empty() {
            tests.arg("--features").arg(features.join(","));
        }
        tests.args(["--", "--test-threads=1", "--format=pretty", "--color=never"]);
        let result = reports::run_checked(session, "direct-cargo-test", &mut tests)
            .with_context(|| format!("Test the Cargo reference for {project}/{revision}"))?;
        corpus::check_test_results(&result.stdout)
            .with_context(|| format!("Check the Cargo test results for {project}/{revision}"))?;
    }
    Ok(product)
}

fn self_probe(
    session: &mut Session,
    setup: &Setup,
    executable: &Path,
    label: &str,
) -> Result<(Product, Value)> {
    let identity = hash_file(executable)?;
    let work = session.root.join("self-probes").join(label);
    let mut command = Command::new(executable);
    command
        .args([
            "self-probe",
            "--cases",
            "1",
            "--seed",
            "3",
            "--size",
            "8",
            "--toolchain",
            "compiler-lab-build",
        ])
        .arg("--timeout-ms")
        .arg(session.timeout.as_millis().to_string())
        .arg("--work")
        .arg(&work)
        .env("RUSTUP_HOME", setup.root.join("rustup-home"))
        .env("CARGO_HOME", &setup.cargo_home)
        .env("CARGO_NET_OFFLINE", "true");
    let result = reports::run_checked(session, label, &mut command).with_context(|| {
        format!(
            "Run the built compiler-lab self-probe at {}",
            executable.display()
        )
    })?;
    let semantics = reports::probe_semantics(result.stdout.as_bytes())?;
    ensure!(
        hash_file(executable)? == identity,
        "The executable changed during the self-probe"
    );
    Ok((
        Product {
            path: executable.to_owned(),
            blake3: identity,
            stdout: result.stdout,
            stderr: result.stderr,
            exit_code: result.exit_code,
            checked: true,
        },
        semantics,
    ))
}

/// Lower ranks take precedence in both the stage and adapter summaries.
fn outcome_rank(outcome: Outcome) -> u8 {
    match outcome {
        Outcome::HarnessError => 0,
        Outcome::StorageLimit => 1,
        Outcome::Timeout => 2,
        Outcome::Fail => 3,
        Outcome::Unavailable => 4,
        Outcome::Unverified => 5,
        Outcome::Unsupported => 6,
        Outcome::Pass => 7,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A relative setup path is refused with its name and value.
    #[test]
    fn a_relative_setup_path_names_itself() {
        let error = require_absolute("toolchain", Path::new("relative/toolchain")).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The setup toolchain path is not absolute at relative/toolchain"
        );
        assert!(require_absolute("toolchain", Path::new("/opt/toolchain")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn reference_build_failure_keeps_the_native_cause_and_record() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = temp.path().join("corpus");
        corpus::copy_source(
            &root.join("src/validation/corpus_fixtures/workspace"),
            &source,
            &[],
        )?;
        fs::copy(
            root.join("rust-toolchain.toml"),
            source.join("rust-toolchain.toml"),
        )?;
        fs::write(
            source.join("consumer/src/main.rs"),
            "fn main() { let _: u8 = true; }\n",
        )?;

        let toolchain = temp.path().join("toolchain");
        let bin = toolchain.join("bin");
        fs::create_dir_all(&bin)?;
        for name in ["cargo", "rustc", "rustdoc"] {
            std::os::unix::fs::symlink(super::super::find_tool(name)?, bin.join(name))?;
        }
        let setup = Setup {
            schema: 1,
            root: temp.path().into(),
            sources: BTreeMap::new(),
            tools: BTreeMap::new(),
            identities: BTreeMap::new(),
            cargo_home: temp.path().join("cargo-home"),
            toolchain,
            target: target_lexicon::HOST.to_string(),
        };
        let mut session = CommonOptions {
            out: temp.path().join("report"),
            toolchain: crate::PINNED_RUST.into(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()?;
        let error = direct_reference(
            &mut session,
            "dev",
            &setup,
            &source,
            "corpus",
            "type-error",
            &[],
        )
        .unwrap_err();
        assert_eq!(reports::error_outcome(&error), Outcome::Fail);
        let record = session
            .archive("direct-cargo-build")
            .unwrap()
            .join("process.json");
        let native: crate::process::ProcessOutput = serde_json::from_slice(&fs::read(&record)?)?;
        assert!(native.stderr.contains("E0308"), "{}", native.stderr);
        let detail = format!("{error:#}");
        let code = native
            .exit_code
            .context("Cargo did not return an exit code")?;
        assert_ne!(code, 0);
        assert!(
            detail.contains(&format!("exit code {code}")) && detail.contains("E0308"),
            "{detail}"
        );
        assert!(detail.contains("corpus/type-error"), "{detail}");
        assert!(
            detail.contains(record.strip_prefix(&session.root)?.to_str().unwrap()),
            "{detail}"
        );
        Ok(())
    }

    #[test]
    fn the_adapter_with_the_reported_outcome_supplies_the_cause() {
        let adapters = [
            AdapterReport {
                adapter: Adapter::Mantle,
                stages: Vec::new(),
                outcome: Outcome::Unavailable,
                detail: "Mantle needs x86_64 Linux.".into(),
            },
            AdapterReport {
                adapter: Adapter::Crane,
                stages: Vec::new(),
                outcome: Outcome::Fail,
                detail: "The Crane build failed.".into(),
            },
            AdapterReport {
                adapter: Adapter::Nixpkgs,
                stages: Vec::new(),
                outcome: Outcome::Fail,
                detail: "The Nixpkgs build failed.".into(),
            },
        ];
        assert_eq!(
            adapter_verdict(&adapters),
            (Outcome::Fail, Some(adapters[1].detail.as_str()))
        );
        assert_eq!(adapter_verdict(&[]), (Outcome::Fail, None));
    }

    #[test]
    fn a_control_and_later_stages_do_not_mask_the_first_native_failure() {
        let stage = |revision: &str, outcome, cause: &str| Stage {
            request: BuildRequest {
                adapter: Adapter::Crane,
                project: "corpus".into(),
                revision: revision.into(),
                source: PathBuf::new(),
                state: PathBuf::new(),
                evidence: PathBuf::new(),
                features: Vec::new(),
                target: target_lexicon::HOST.to_string(),
                profile: "dev".into(),
                offline: true,
                fresh: false,
                control: None,
            },
            upstream: Some(BuildResult {
                outcome,
                products: Vec::new(),
                tests_passed: false,
                native_report: Value::Null,
                reuse: Value::Null,
                detail: cause.into(),
            }),
            products: Vec::new(),
            outcome,
            expected_negative: false,
            detail: String::new(),
        };
        let mut control = stage("timeout", Outcome::Timeout, "The deadline expired");
        control.request.control = Some("timeout".into());
        control.expected_negative = true;
        control.outcome = Outcome::Pass;
        let cause = "Native Nix realization did not succeed";
        let mut first = stage("source-edit", Outcome::Fail, cause);
        first.request.fresh = true;
        let stages = vec![
            control,
            first,
            stage("lock-change", Outcome::Fail, "The dependency build failed"),
            stage("self-probe", Outcome::Unavailable, "No tool was available"),
        ];
        let report = AdapterReport::from_stages(Adapter::Crane, stages, Phase::Validate);
        assert_eq!(report.outcome, Outcome::Fail);
        for field in ["crane", "corpus/source-edit", "fresh", cause] {
            assert!(report.detail.contains(field), "{}", report.detail);
        }
    }
}
