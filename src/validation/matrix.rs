//! Run selected validation checks for several Rust backends.

use super::conformance::Fixture;
use super::{Backend, CommonOptions, CompilerOptions, Outcome, Session};
use anyhow::{Result, ensure};
use clap::{Args, ValueEnum};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Check {
    Revisions,
    Mir,
    Conformance,
    Corpus,
}

impl Check {
    fn name(self) -> &'static str {
        match self {
            Self::Revisions => "revisions",
            Self::Mir => "mir",
            Self::Conformance => "conformance",
            Self::Corpus => "corpus",
        }
    }
}

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Select the Rust backends. The default is rustc.
    #[arg(long, value_enum)]
    pub backend: Vec<Backend>,
    /// Select the checks. The default selects every check.
    #[arg(long, value_enum)]
    pub check: Vec<Check>,
    /// Select fixed conformance fixtures. The default selects aggregates, enums, and generics.
    #[arg(long, value_enum)]
    pub fixture: Vec<Fixture>,
    #[arg(long)]
    pub gcc_backend: Option<PathBuf>,
    #[arg(long)]
    pub gcc_sysroot: Option<PathBuf>,
    #[arg(long)]
    pub gcc_library: Option<PathBuf>,
}

#[derive(Serialize)]
struct CheckRecord {
    name: &'static str,
    outcome: Outcome,
    passed: bool,
    elapsed_ms: u128,
    report: PathBuf,
    error: Option<String>,
}

#[derive(Serialize)]
struct BackendRecord {
    backend: Backend,
    passed: bool,
    checks: Vec<CheckRecord>,
}

pub fn run(options: Options) -> Result<bool> {
    let backends = selected_backends(&options.backend)?;
    let checks = selected_checks(&options.check)?;
    if backends.contains(&Backend::CgGcc)
        && (options.gcc_backend.is_none()
            || options.gcc_sysroot.is_none()
            || options.gcc_library.is_none())
    {
        ensure!(
            false,
            "The cg-gcc backend needs --gcc-backend, --gcc-sysroot, and --gcc-library"
        );
    }
    let fixtures = if options.fixture.is_empty() {
        vec![Fixture::Aggregates, Fixture::Enums, Fixture::Generics]
    } else {
        options.fixture.clone()
    };
    let session = options.common.session()?;
    let request = serde_json::json!({
        "out": options.common.out,
        "toolchain": options.common.toolchain,
        "timeout_ms": options.common.timeout_ms,
        "max_storage_mib": options.common.max_storage_mib,
        "min_free_mib": options.common.min_free_mib,
        "backends": backends,
        "checks": checks.clone(),
        "fixtures": fixtures,
        "gcc_backend": options.gcc_backend,
        "gcc_sysroot": options.gcc_sysroot,
        "gcc_library": options.gcc_library,
    });
    session.write("request.json", &request)?;
    let mut records = Vec::new();
    for backend in backends {
        let directory = session.root.join(backend_name(backend));
        fs::create_dir(&directory)?;
        let compiler = CompilerOptions {
            backend,
            gcc_backend: options.gcc_backend.clone(),
            gcc_sysroot: options.gcc_sysroot.clone(),
            gcc_library: options.gcc_library.clone(),
        };
        let mut checks_record = Vec::new();
        for check in checks.clone() {
            let report = directory.join(check.name());
            let started = Instant::now();
            let result = execute_check(check, &options, &compiler, &fixtures, report.clone());
            let (outcome, passed, error) = match result {
                Ok(passed) => (
                    if passed {
                        Outcome::Pass
                    } else {
                        child_outcome(&report).unwrap_or(Outcome::Fail)
                    },
                    passed,
                    None,
                ),
                Err(error) => (
                    child_outcome(&report).unwrap_or_else(|| Outcome::from_error(&error)),
                    false,
                    Some(format!("{error:#}")),
                ),
            };
            checks_record.push(CheckRecord {
                name: check.name(),
                outcome,
                passed,
                elapsed_ms: started.elapsed().as_millis(),
                report: relative_report(&session, &report),
                error,
            });
        }
        let passed = checks_record.iter().all(|check| check.passed);
        session.write(
            &format!("{}/summary.json", backend_name(backend)),
            &serde_json::json!({"backend": backend, "passed": passed, "checks": checks_record}),
        )?;
        records.push(BackendRecord {
            backend,
            passed,
            checks: checks_record,
        });
    }
    let passed = records.iter().all(|record| record.passed);
    let failing = failing_checks(&records);
    let detail = if !passed && !failing.is_empty() {
        let mut detail = failed_checks_detail(&failing);
        if let Some(cause) = first_child_cause(&session.root, &records) {
            detail.push_str(". ");
            detail.push_str(&cause);
        }
        Some(super::sentence(detail))
    } else if passed {
        pass_detail(&records)
    } else {
        None
    };
    session.finish(
        &serde_json::json!({
            "schema": 1,
            "module": "matrix",
            "request": request,
            "outcome": matrix_outcome(passed, &records),
            "passed": passed,
            "detail": detail,
            "backends": records,
            "scope": "Each check keeps its own report. Shared success needs every selected check.",
        }),
        passed,
    )
}

/// The matrix outcome follows the passing flag and the first refused check.
fn matrix_outcome(passed: bool, records: &[BackendRecord]) -> Outcome {
    if passed {
        return Outcome::Pass;
    }
    records
        .iter()
        .flat_map(|record| record.checks.iter())
        .map(|check| check.outcome)
        .find(|outcome| *outcome != Outcome::Pass)
        .unwrap_or(Outcome::Fail)
}

/// The first failing check that names its own cause.
fn first_child_cause(root: &Path, records: &[BackendRecord]) -> Option<String> {
    records
        .iter()
        .flat_map(|record| record.checks.iter())
        .filter(|check| !check.passed)
        .find_map(|check| {
            let from_report = fs::read(root.join(&check.report).join("report.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .and_then(|value| {
                    ["detail", "error"]
                        .into_iter()
                        .filter_map(|key| value.get(key))
                        .find_map(|item| match item {
                            serde_json::Value::String(text) if !text.is_empty() => {
                                Some(text.clone())
                            }
                            serde_json::Value::Array(items) => items
                                .first()
                                .and_then(|first| first.as_str())
                                .map(str::to_owned),
                            _ => None,
                        })
                });
            from_report.or_else(|| check.error.clone())
        })
}

/// A matrix pass names its check and backend counts.
fn pass_detail(records: &[BackendRecord]) -> Option<String> {
    let checks: Vec<&str> = records
        .iter()
        .flat_map(|record| record.checks.iter().map(|check| check.name))
        .collect();
    if checks.is_empty() {
        return None;
    }
    let backends: Vec<&str> = records
        .iter()
        .map(|record| backend_name(record.backend))
        .collect();
    let sentence = if checks.len() == 1 && backends.len() == 1 {
        format!(
            "The {} check passed on the {} backend",
            checks[0], backends[0]
        )
    } else {
        let noun = if backends.len() == 1 {
            "backend"
        } else {
            "backends"
        };
        format!(
            "Every one of the {} checks passed on the {} {noun}",
            checks.len(),
            super::tools::name_list(&backends)
        )
    };
    Some(super::sentence(sentence))
}

/// A matrix pass names its counts, and a zero selection names none.
#[test]
fn a_matrix_pass_names_its_counts() {
    assert_eq!(pass_detail(&[]), None);
    let one = pass_detail(&[BackendRecord {
        backend: Backend::Rustc,
        passed: true,
        checks: vec![CheckRecord {
            name: "conformance",
            outcome: Outcome::Pass,
            passed: true,
            elapsed_ms: 1,
            report: PathBuf::new(),
            error: None,
        }],
    }])
    .expect("One check names itself");
    assert_eq!(one, "The conformance check passed on the rustc backend.");
    let two = pass_detail(&[
        BackendRecord {
            backend: Backend::Rustc,
            passed: true,
            checks: vec![CheckRecord {
                name: "conformance",
                outcome: Outcome::Pass,
                passed: true,
                elapsed_ms: 1,
                report: PathBuf::new(),
                error: None,
            }],
        },
        BackendRecord {
            backend: Backend::CgClif,
            passed: true,
            checks: vec![CheckRecord {
                name: "revisions",
                outcome: Outcome::Pass,
                passed: true,
                elapsed_ms: 1,
                report: PathBuf::new(),
                error: None,
            }],
        },
    ])
    .expect("Two checks name two backends");
    assert_eq!(
        two,
        "Every one of the 2 checks passed on the rustc and cg-clif backends."
    );
}

/// The checks that did not pass, as "backend/check" names.
fn failing_checks(records: &[BackendRecord]) -> Vec<String> {
    records
        .iter()
        .flat_map(|record| {
            record
                .checks
                .iter()
                .filter(|check| !check.passed)
                .map(|check| {
                    format!(
                        "{}/{} ({})",
                        backend_name(record.backend),
                        check.name,
                        check.outcome.label()
                    )
                })
        })
        .collect()
}

/// A failed matrix detail matches its count.
fn failed_checks_detail(failing: &[String]) -> String {
    if failing.len() == 1 {
        return format!("The failing check is {}", failing[0]);
    }
    format!("The failing checks are {}", failing.join(", "))
}

/// A failed matrix detail matches its count.
#[test]
fn a_failed_matrix_detail_matches_its_count() {
    assert_eq!(
        failed_checks_detail(&["rustc/mir (fail)".to_owned()]),
        "The failing check is rustc/mir (fail)"
    );
    assert_eq!(
        failed_checks_detail(&[
            "rustc/mir (fail)".to_owned(),
            "cg-clif/mir (unavailable)".to_owned()
        ]),
        "The failing checks are rustc/mir (fail), cg-clif/mir (unavailable)"
    );
}

/// The joined detail names its single cause in the plural case too.
#[test]
fn a_joined_detail_names_the_first_failing_check() {
    let failing = vec![
        "rustc/mir (fail)".to_owned(),
        "cg-clif/mir (unavailable)".to_owned(),
    ];
    let mut detail = failed_checks_detail(&failing);
    detail.push_str(". The first cause is later");
    assert_eq!(
        crate::validation::sentence(detail),
        "The failing checks are rustc/mir (fail), cg-clif/mir (unavailable). The first cause is later."
    );
}

/// A child cause reaches the matrix detail, and a missing report keeps none.
#[test]
fn a_child_cause_reaches_the_matrix_detail() {
    let root = std::env::temp_dir().join(format!("matrix-cause-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("cg-clif/mir")).unwrap();
    std::fs::write(
        root.join("cg-clif/mir/report.json"),
        r#"{"detail":"unavailable tool cg-clif: the backend directory is absent"}"#,
    )
    .unwrap();
    let records = vec![BackendRecord {
        backend: Backend::CgClif,
        passed: false,
        checks: vec![CheckRecord {
            name: "mir",
            outcome: Outcome::Unavailable,
            passed: false,
            elapsed_ms: 1,
            report: PathBuf::from("cg-clif/mir"),
            error: None,
        }],
    }];
    assert_eq!(
        first_child_cause(&root, &records).as_deref(),
        Some("unavailable tool cg-clif: the backend directory is absent")
    );
    let _ = std::fs::remove_dir_all(&root);
    let absent_root = std::env::temp_dir().join(format!("matrix-absent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&absent_root);
    let records = vec![BackendRecord {
        backend: Backend::CgClif,
        passed: false,
        checks: vec![CheckRecord {
            name: "conformance",
            outcome: Outcome::Unavailable,
            passed: false,
            elapsed_ms: 1,
            report: PathBuf::from("cg-clif/conformance"),
            error: Some("unavailable tool cg-clif: the backend directory is absent".to_owned()),
        }],
    }];
    assert_eq!(
        first_child_cause(&absent_root, &records).as_deref(),
        Some("unavailable tool cg-clif: the backend directory is absent")
    );
}

fn selected_backends(requested: &[Backend]) -> Result<Vec<Backend>> {
    let selected = if requested.is_empty() {
        vec![Backend::Rustc]
    } else {
        requested.to_vec()
    };
    for (index, backend) in selected.iter().enumerate() {
        ensure!(
            !selected[..index].contains(backend),
            "The backend selection contains a duplicate"
        );
    }
    Ok(selected)
}

fn selected_checks(requested: &[Check]) -> Result<Vec<Check>> {
    let selected = if requested.is_empty() {
        vec![
            Check::Revisions,
            Check::Mir,
            Check::Conformance,
            Check::Corpus,
        ]
    } else {
        requested.to_vec()
    };
    for (index, check) in selected.iter().enumerate() {
        ensure!(
            !selected[..index].contains(check),
            "The check selection contains a duplicate"
        );
    }
    Ok(selected)
}

fn backend_name(backend: Backend) -> &'static str {
    match backend {
        Backend::Rustc => "rustc",
        Backend::CgClif => "cg-clif",
        Backend::CgGcc => "cg-gcc",
    }
}

/// The outcome that the child lane wrote, which reads better than a guess.
fn child_outcome(report: &Path) -> Option<Outcome> {
    let bytes = std::fs::read(report.join("report.json")).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    for key in ["outcome", "setup_outcome"] {
        let found = value.get(key).filter(|found| found.is_string());
        if let Some(outcome) = found.and_then(|found| serde_json::from_value(found.clone()).ok()) {
            return Some(outcome);
        }
    }
    let capabilities: Vec<&serde_json::Value> = value["configurations"]
        .as_array()
        .map(|configurations| {
            configurations
                .iter()
                .flat_map(|configuration| {
                    configuration["capabilities"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    let all = |label: &str| {
        !capabilities.is_empty()
            && capabilities
                .iter()
                .all(|capability| capability["observation"]["outcome"] == label)
    };
    if all("unavailable") {
        return Some(Outcome::Unavailable);
    }
    if all("unsupported") {
        return Some(Outcome::Unsupported);
    }
    None
}

fn relative_report(session: &Session, report: &Path) -> PathBuf {
    report
        .strip_prefix(&session.root)
        .unwrap_or(report)
        .to_owned()
}

fn execute_check(
    check: Check,
    options: &Options,
    compiler: &CompilerOptions,
    fixtures: &[Fixture],
    out: PathBuf,
) -> Result<bool> {
    let common = CommonOptions {
        out,
        ..options.common.clone()
    };
    match check {
        Check::Revisions => super::revisions::run(super::revisions::Options {
            common,
            compiler: compiler.clone(),
            sequence: None,
            daemon: Vec::new(),
            daemon_tools: PathBuf::from(".tools/bin"),
            internal_toolchain: None,
            alternate_toolchain: None,
            restart_daemons: false,
            observer_control: None,
            observer_replay: None,
        }),
        Check::Mir => super::mir::run(super::mir::Options {
            common,
            compiler: compiler.clone(),
            source: None,
            edition: "2024".into(),
            dump_mir: None,
            compare_executables: true,
            debug_toolchain: None,
            debug_provenance: None,
        }),
        Check::Conformance => super::conformance::run(super::conformance::Options {
            common,
            compiler: compiler.clone(),
            mode: super::conformance::Mode::Builtin,
            fixture: fixtures.to_vec(),
            release: false,
            rust_checkout: None,
            rust_revision: None,
            suite_filter: Vec::new(),
            exclude: Vec::new(),
            python: None,
            llvm_filecheck: None,
            llvm_config: None,
            solver_expect: None,
            solver_replay: None,
            compiletest_replay: None,
            solver_flag: Vec::new(),
            debugger: None,
            compiletest_control: Vec::new(),
            daemon: super::conformance::DaemonSelection::RaJit,
            daemon_tools: PathBuf::from(".tools/bin"),
            daemon_codegen: super::conformance::DaemonCodegen::Cranelift,
        }),
        Check::Corpus => super::corpus::run(super::corpus::Options {
            common,
            compiler: compiler.clone(),
            manifest: None,
            allow_git: false,
            ast_grep: None,
            require_features: Vec::new(),
            optimization: 0,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The matrix outcome follows the first refused check.
    #[test]
    fn a_blocked_matrix_names_the_first_outcome() {
        assert_eq!(matrix_outcome(true, &[]), Outcome::Pass);
        assert_eq!(matrix_outcome(false, &[]), Outcome::Fail);
        let records = vec![BackendRecord {
            backend: Backend::Rustc,
            passed: false,
            checks: vec![
                CheckRecord {
                    name: "mir",
                    outcome: Outcome::Fail,
                    passed: false,
                    elapsed_ms: 0,
                    report: PathBuf::from("rustc/mir"),
                    error: None,
                },
                CheckRecord {
                    name: "top",
                    outcome: Outcome::Unavailable,
                    passed: false,
                    elapsed_ms: 0,
                    report: PathBuf::from("rustc/top"),
                    error: None,
                },
            ],
        }];
        assert_eq!(matrix_outcome(false, &records), Outcome::Fail);
    }

    #[test]
    fn selections_reject_duplicates_and_keep_order() {
        assert_eq!(
            selected_backends(&[Backend::CgClif, Backend::Rustc]).expect("valid"),
            vec![Backend::CgClif, Backend::Rustc]
        );
        assert!(selected_backends(&[Backend::Rustc, Backend::Rustc]).is_err());
        assert_eq!(
            selected_checks(&[]).expect("default"),
            vec![
                Check::Revisions,
                Check::Mir,
                Check::Conformance,
                Check::Corpus
            ]
        );
        assert!(selected_checks(&[Check::Mir, Check::Mir]).is_err());
    }
}
