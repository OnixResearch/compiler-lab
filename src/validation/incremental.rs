//! Measure repeated small-edit incremental Rust rebuilds across frontend job counts.
//!
//! Each arm owns a fresh project and target directory.
//! A cold build creates the incremental cache. Comment edits force rebuilds.
//! A no-edit control must not recompile.

use super::{CommonOptions, Outcome, Session, Toolchain};
use crate::case::generate;
use crate::process::ProcessStatus;
use crate::rust_backend::{RustBackend, RustRunner, RustRun};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SCHEMA: u32 = 1;
const PROFILE: &str = "rust-incremental-v1";
const BINARY: &str = "incremental-case";
const TRUST: &str = concat!(
    "A pinned nightly rebuilt one generated crate after comment-only edits. ",
    "The timings cover Cargo and rustc for that crate. ",
    "They are not a whole-workspace or general incremental speedup claim."
);

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Select the frontend job counts to compare.
    #[arg(long, value_delimiter = ',', default_value = "1,2,4,8")]
    pub frontend_jobs: Vec<u32>,
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..=10))]
    pub edits: u32,
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u32).range(3..=256))]
    pub size: u32,
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=2))]
    pub optimization: u8,
    /// Prepare a path dependency once and reuse it across the edit builds.
    #[arg(long)]
    pub prepared_dependency: bool,
}

#[derive(Debug, Clone, Serialize)]
struct UnitTiming {
    name: String,
    duration_ms: u64,
    peak_memory_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
struct BuildSample {
    label: String,
    elapsed_ms: u64,
    status: ProcessStatus,
    recompiled: bool,
    dependency_compiled: bool,
    output_match: bool,
    flag_observed: bool,
    source_blake3: String,
    cpu_user_ms: u64,
    cpu_sys_ms: u64,
    cpu_ratio: f64,
    peak_group_rss_bytes: Option<u64>,
    units: Option<Vec<UnitTiming>>,
}

#[derive(Debug, Clone, Serialize)]
struct ArmRecord {
    frontend_jobs: u32,
    prepared_dependency: bool,
    cold: BuildSample,
    edits: Vec<BuildSample>,
    no_edit: BuildSample,
    median_edit_ms: u64,
    flag_observed: bool,
    passed: bool,
    detail: String,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    outcome: Outcome,
    passed: bool,
    trust: &'static str,
    detail: String,
    toolchain: Option<Toolchain>,
    case: Option<CaseRecord>,
    arms: Vec<ArmRecord>,
}

#[derive(Debug, Clone, Serialize)]
struct CaseRecord {
    seed: u64,
    size: u32,
    optimization: u8,
    source_blake3: String,
}

pub fn run(options: Options) -> Result<bool> {
    validate(&options)?;
    let mut session = options.common.session()?;
    let report = match fresh(&mut session, &options) {
        Ok(report) => report,
        Err(error) => Report {
            schema: SCHEMA,
            profile: PROFILE,
            outcome: Outcome::from_error(&error),
            passed: false,
            trust: TRUST,
            detail: super::sentence(format!("The incremental check failed: {error:#}")),
            toolchain: None,
            case: None,
            arms: Vec::new(),
        },
    };
    session.finish(&report, report.passed)
}

fn validate(options: &Options) -> Result<()> {
    ensure!(
        !options.frontend_jobs.is_empty(),
        "The frontend job list is empty"
    );
    ensure!(
        options
            .frontend_jobs
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            == options.frontend_jobs.len(),
        "Frontend job counts must not repeat"
    );
    ensure!(
        options
            .frontend_jobs
            .iter()
            .all(|jobs| (1..=64).contains(jobs)),
        "Frontend job counts must be 1 through 64"
    );
    ensure!(
        options.common.toolchain.starts_with("nightly"),
        "Incremental frontend jobs need a nightly toolchain"
    );
    ensure!(
        matches!(options.optimization, 0 | 2),
        "The optimization level must be 0 or 2"
    );
    Ok(())
}

fn fresh(session: &mut Session, options: &Options) -> Result<Report> {
    let toolchain = Toolchain::resolve(session, &options.common.toolchain)?;
    let case = generate(options.seed, options.size as usize);
    let source_text = if options.prepared_dependency {
        prepared_source(&case.to_rust())
    } else {
        case.to_rust()
    };
    let case_record = CaseRecord {
        seed: options.seed,
        size: options.size,
        optimization: options.optimization,
        source_blake3: blake3::hash(source_text.as_bytes()).to_hex().to_string(),
    };
    let mut arms = Vec::new();
    for jobs in &options.frontend_jobs {
        arms.push(run_arm(
            session,
            options,
            &toolchain,
            &source_text,
            *jobs,
        )?);
    }
    let passed = arms.iter().all(|arm| arm.passed);
    let outcome = if passed {
        Outcome::Pass
    } else if arms
        .iter()
        .any(|arm| arm.has_status(ProcessStatus::Timeout))
    {
        Outcome::Timeout
    } else if arms
        .iter()
        .any(|arm| arm.has_status(ProcessStatus::StorageLimit))
    {
        Outcome::StorageLimit
    } else {
        Outcome::Fail
    };
    let detail = if passed {
        "Every frontend arm rebuilt after each edit, kept the output, and left the no-edit control fresh.".to_owned()
    } else {
        arms.iter()
            .find(|arm| !arm.passed)
            .map(|arm| arm.detail.clone())
            .unwrap_or_else(|| "The incremental comparison is incomplete.".to_owned())
    };
    session.write(
        "identity.json",
        &serde_json::json!({
            "schema": SCHEMA,
            "profile": PROFILE,
            "toolchain": toolchain,
            "case": case_record,
            "frontend_jobs": options.frontend_jobs,
            "edits": options.edits,
            "prepared_dependency": options.prepared_dependency,
        }),
    )?;
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        outcome,
        passed,
        trust: TRUST,
        detail,
        toolchain: Some(toolchain),
        case: Some(case_record),
        arms,
    })
}

fn run_arm(
    session: &Session,
    options: &Options,
    toolchain: &Toolchain,
    source_text: &str,
    jobs: u32,
) -> Result<ArmRecord> {
    let root = session.root.join(format!("frontend-{jobs}"));
    let project = root.join("project");
    let manifest = write_project(
        &project,
        source_text,
        options.optimization,
        &toolchain.name,
        options.prepared_dependency,
    )?;
    let mut runner = RustRunner::new(
        &root,
        &toolchain.name,
        Duration::from_millis(options.common.timeout_ms),
    )?;
    runner.set_storage_budget(session.budget.clone());
    runner.set_sample_group_rss(true);
    runner.set_frontend_jobs(Some(jobs));
    runner.set_incremental(true);
    runner.set_timings(true);
    let source = project.join("src/main.rs");
    let target = root
        .join("rust-workspaces")
        .join(format!("project-rustc-o{}", options.optimization))
        .join("target");
    let usage = child_cpu_ms();
    let cold = runner.run_project(
        &manifest,
        BINARY,
        RustBackend::Rustc,
        options.optimization,
        &[],
    )?;
    let cold_sample = sample("cold", &cold, &source, None, jobs, &target, usage)?;
    let expected = cold
        .execution
        .as_ref()
        .map(|process| process.stdout.clone())
        .unwrap_or_default();
    let mut edits = Vec::new();
    for edit in 1..=options.edits {
        let hash = append_edit(&source, edit)?;
        let usage = child_cpu_ms();
        let run = runner.run_project(
            &manifest,
            BINARY,
            RustBackend::Rustc,
            options.optimization,
            &[],
        )?;
        let mut sample = sample(
            &format!("edit-{edit}"),
            &run,
            &source,
            Some(&expected),
            jobs,
            &target,
            usage,
        )?;
        sample.source_blake3 = hash;
        edits.push(sample);
    }
    let usage = child_cpu_ms();
    let no_edit = runner.run_project(
        &manifest,
        BINARY,
        RustBackend::Rustc,
        options.optimization,
        &[],
    )?;
    let no_edit = sample(
        "no-edit",
        &no_edit,
        &source,
        Some(&expected),
        jobs,
        &target,
        usage,
    )?;
    let flag_observed = cold_sample.flag_observed
        || edits.iter().any(|sample| sample.flag_observed)
        || no_edit.flag_observed;
    let median_edit_ms = median(&edits.iter().map(|sample| sample.elapsed_ms).collect::<Vec<_>>());
    let cold_ok = cold_sample.status == ProcessStatus::Success
        && cold_sample.recompiled
        && cold_sample
            .units
            .as_ref()
            .is_some_and(|units| !units.is_empty());
    let edits_ok = edits.iter().all(|sample| {
        sample.status == ProcessStatus::Success
            && sample.recompiled
            && sample.output_match
            && sample
                .units
                .as_ref()
                .is_some_and(|units| !units.is_empty())
    });
    let no_edit_ok =
        no_edit.status == ProcessStatus::Success && !no_edit.recompiled && no_edit.output_match;
    let dependency_ok = !options.prepared_dependency
        || (cold_sample.dependency_compiled
            && edits.iter().all(|sample| !sample.dependency_compiled)
            && !no_edit.dependency_compiled);
    let passed = cold_ok && edits_ok && no_edit_ok && flag_observed && dependency_ok;
    let detail = if !cold_ok {
        "The cold build did not recompile with per-unit timings.".to_owned()
    } else if !edits_ok {
        "An edit build failed, skipped the rebuild, or lost its per-unit timings.".to_owned()
    } else if !no_edit_ok {
        "The no-edit control changed the output or recompiled.".to_owned()
    } else if !dependency_ok {
        "The prepared dependency was not built once or was rebuilt after an edit.".to_owned()
    } else if !flag_observed {
        format!("The build output does not name the --jobs-frontend={jobs} flag.")
    } else {
        String::new()
    };
    Ok(ArmRecord {
        frontend_jobs: jobs,
        prepared_dependency: options.prepared_dependency,
        cold: cold_sample,
        edits,
        no_edit,
        median_edit_ms,
        flag_observed,
        passed,
        detail,
    })
}

impl ArmRecord {
    fn has_status(&self, status: ProcessStatus) -> bool {
        self.cold.status == status
            || self.edits.iter().any(|sample| sample.status == status)
            || self.no_edit.status == status
    }
}

fn sample(
    label: &str,
    run: &RustRun,
    source: &Path,
    expected: Option<&str>,
    jobs: u32,
    target: &Path,
    usage: (u64, u64),
) -> Result<BuildSample> {
    let recompiled = run.build.stderr.contains("Compiling incremental-case");
    let dependency_compiled = run.build.stderr.contains("Compiling helper");
    let flag_observed = run
        .build
        .stderr
        .contains(&format!("--jobs-frontend={jobs}"));
    let execution = run.execution.as_ref();
    let output_match = match (expected, execution) {
        (Some(expected), Some(process)) => {
            process.status == ProcessStatus::Success && process.stdout == expected
        }
        (None, Some(process)) => process.status == ProcessStatus::Success,
        _ => false,
    };
    let bytes = fs::read(source).with_context(|| format!("Read the source at {}", source.display()))?;
    let after = child_cpu_ms();
    let cpu_user_ms = after.0.saturating_sub(usage.0);
    let cpu_sys_ms = after.1.saturating_sub(usage.1);
    Ok(BuildSample {
        label: label.to_owned(),
        elapsed_ms: run.build.elapsed_ms,
        status: run.build.status.clone(),
        recompiled,
        dependency_compiled,
        output_match,
        flag_observed,
        source_blake3: blake3::hash(&bytes).to_hex().to_string(),
        cpu_user_ms,
        cpu_sys_ms,
        cpu_ratio: cpu_ratio(cpu_user_ms, cpu_sys_ms, run.build.elapsed_ms),
        peak_group_rss_bytes: run.build.peak_group_rss_bytes,
        units: unit_timings(target),
    })
}

fn child_cpu_ms() -> (u64, u64) {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    let result = unsafe { libc::getrusage(libc::RUSAGE_CHILDREN, &mut usage) };
    if result != 0 {
        return (0, 0);
    }
    let user = usage.ru_utime.tv_sec as u64 * 1000 + usage.ru_utime.tv_usec as u64 / 1000;
    let system = usage.ru_stime.tv_sec as u64 * 1000 + usage.ru_stime.tv_usec as u64 / 1000;
    (user, system)
}

fn cpu_ratio(user_ms: u64, sys_ms: u64, elapsed_ms: u64) -> f64 {
    if elapsed_ms == 0 {
        0.0
    } else {
        (user_ms + sys_ms) as f64 / elapsed_ms as f64
    }
}

#[derive(Debug, serde::Deserialize)]
struct UnitData {
    name: String,
    duration: f64,
    #[serde(default)]
    peak_memory: Option<u64>,
}

/// Read the newest Cargo timing HTML and its embedded unit array.
fn unit_timings(target: &Path) -> Option<Vec<UnitTiming>> {
    let directory = target.join("cargo-timings");
    let mut files: Vec<PathBuf> = fs::read_dir(directory)
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with("cargo-timing-") && name.ends_with(".html")
                })
        })
        .collect();
    files.sort();
    let text = fs::read_to_string(files.last()?).ok()?;
    let start = text.find("const UNIT_DATA = ")? + "const UNIT_DATA = ".len();
    let rest = &text[start..];
    let end = rest.find("\n];")?;
    let units: Vec<UnitData> = serde_json::from_str(&rest[..end + 2]).ok()?;
    Some(
        units
            .into_iter()
            .map(|unit| UnitTiming {
                name: unit.name,
                duration_ms: (unit.duration * 1000.0).round() as u64,
                peak_memory_bytes: unit.peak_memory,
            })
            .collect(),
    )
}

fn median(values: &[u64]) -> u64 {
    let mut values = values.to_vec();
    values.sort_unstable();
    match values.len() {
        0 => 0,
        len if len % 2 == 0 => {
            let left = values[len / 2 - 1];
            let right = values[len / 2];
            left.saturating_add(right) / 2
        }
        len => values[len / 2],
    }
}

fn append_edit(source: &Path, edit: u32) -> Result<String> {
    let mut text = fs::read_to_string(source)
        .with_context(|| format!("Read the source at {}", source.display()))?;
    text.push_str(&format!("\n// incremental edit {edit}\n"));
    fs::write(source, &text)?;
    Ok(blake3::hash(text.as_bytes()).to_hex().to_string())
}

fn prepared_source(source: &str) -> String {
    format!(
        "{source}\n#[unsafe(no_mangle)]\npub extern \"C\" fn case_marker() -> u64 {{ helper::marker() }}\n"
    )
}

fn write_project(
    project: &Path,
    source: &str,
    optimization: u8,
    toolchain: &str,
    prepared: bool,
) -> Result<PathBuf> {
    fs::create_dir_all(project.join("src"))?;
    let dependency = if prepared {
        "\n[dependencies]\nhelper = { path = \"../helper\" }\n"
    } else {
        ""
    };
    fs::write(
        project.join("Cargo.toml"),
        format!(
            "[package]\nname = \"incremental-case\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n{dependency}\n[workspace]\n\n[profile.dev]\nopt-level = {optimization}\ndebug = 0\nincremental = true\ncodegen-units = 1\noverflow-checks = false\n"
        ),
    )?;
    let lock = if prepared {
        "version = 4\n\n[[package]]\nname = \"helper\"\nversion = \"0.0.0\"\n\n[[package]]\nname = \"incremental-case\"\nversion = \"0.0.0\"\ndependencies = [\n \"helper\",\n]\n"
    } else {
        "version = 4\n\n[[package]]\nname = \"incremental-case\"\nversion = \"0.0.0\"\n"
    };
    fs::write(project.join("Cargo.lock"), lock)?;
    fs::write(project.join("src/main.rs"), source)?;
    fs::write(
        project.join("rust-toolchain.toml"),
        format!("[toolchain]\nchannel = \"{toolchain}\"\n"),
    )?;
    if prepared {
        let helper = project
            .parent()
            .context("The project directory has no parent")?
            .join("helper");
        fs::create_dir_all(helper.join("src"))?;
        fs::write(
            helper.join("Cargo.toml"),
            "[package]\nname = \"helper\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n",
        )?;
        fs::write(helper.join("src/lib.rs"), "pub fn marker() -> u64 { 42 }\n")?;
    }
    Ok(project.join("Cargo.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cpu_ratio_sums_user_and_system_time() {
        assert_eq!(cpu_ratio(60, 40, 100), 1.0);
        assert_eq!(cpu_ratio(0, 0, 0), 0.0);
    }

    #[test]
    fn the_median_uses_the_middle_sample() {
        assert_eq!(median(&[5]), 5);
        assert_eq!(median(&[9, 1, 5]), 5);
        assert_eq!(median(&[1, 2, 8, 9]), 5);
    }

    #[test]
    fn a_prepared_source_calls_the_helper() {
        let source = prepared_source("fn main() {}");
        assert!(source.contains("helper::marker"));
    }

    #[test]
    fn cargo_unit_data_decodes() {
        let target = std::env::temp_dir().join(format!(
            "incremental-timings-{}-{}",
            std::process::id(),
            "cargo_unit_data_decodes"
        ));
        let directory = target.join("cargo-timings");
        let _ = fs::remove_dir_all(&target);
        fs::create_dir_all(&directory).expect("The timing directory exists");
        fs::write(
            directory.join("cargo-timing-1.html"),
            "<script>\nconst UNIT_DATA = [\n  {\"name\":\"helper\",\"duration\":0.17,\"peak_memory\":42}\n];\n</script>\n",
        )
        .expect("The timing report writes");
        let units = unit_timings(&target).expect("The unit data decodes");
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].name, "helper");
        assert_eq!(units[0].duration_ms, 170);
        assert_eq!(units[0].peak_memory_bytes, Some(42));
        fs::remove_dir_all(&target).ok();
    }

    #[test]
    fn an_edit_changes_the_source_hash() {
        let path = std::env::temp_dir().join(format!(
            "incremental-edit-{}.rs",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        fs::write(&path, "fn main() {}\n").expect("The source writes");
        let before = blake3::hash(&fs::read(&path).expect("The source reads"))
            .to_hex()
            .to_string();
        let after = append_edit(&path, 1).expect("The edit writes");
        assert_ne!(before, after);
        assert!(fs::read_to_string(&path)
            .expect("The source reads")
            .contains("incremental edit 1"));
        fs::remove_file(&path).ok();
    }
}
