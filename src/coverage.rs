use crate::{
    coverage_cache::{
        BuildCache, CacheReport, CacheSettings, InputIdentity, PreparationTiming, elapsed_ns,
        file_hash,
    },
    lab::{reserve_directory, write_json},
};
use anyhow::{Context, Result, ensure};
use compiler_lab::{
    coverage_map::{CoverageMap, HitSet},
    coverage_runtime::{CollectedCounters, CounterTimings},
    process::{ProcessOutput, ProcessStatus, run_command_with_budget},
    storage::{StorageBudget, StorageLimitError, StorageLimits, StorageUsage, remove_owned_tree},
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::BufReader,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

#[derive(Default, Serialize)]
struct Metric {
    covered: u64,
    count: u64,
}

impl Metric {
    fn add(&mut self, value: &Value) -> Result<()> {
        self.covered += value["covered"]
            .as_u64()
            .context("Coverage has no covered count")?;
        self.count += value["count"]
            .as_u64()
            .context("Coverage has no total count")?;
        Ok(())
    }
}

#[derive(Default, Serialize)]
struct CoverageSummary {
    scope: &'static str,
    files: usize,
    lines: Metric,
    regions: Metric,
    functions: Metric,
}

fn summarize(value: &Value) -> Result<CoverageSummary> {
    ensure!(
        value["type"] == "llvm.coverage.json.export",
        "Unexpected LLVM coverage format"
    );
    let data = value["data"]
        .as_array()
        .context("Coverage has no data array")?;
    let mut result = CoverageSummary {
        scope: "Coverage covers the cranelift-codegen and cranelift-frontend compiler source.",
        ..Default::default()
    };
    let mut files = BTreeSet::new();
    for record in data {
        for file in record["files"]
            .as_array()
            .context("Coverage has no file array")?
        {
            let name = file["filename"]
                .as_str()
                .context("Coverage has no source filename")?;
            if !files.insert(name) {
                continue;
            }
            result.lines.add(&file["summary"]["lines"])?;
            result.regions.add(&file["summary"]["regions"])?;
            result.functions.add(&file["summary"]["functions"])?;
        }
    }
    result.files = files.len();
    ensure!(
        result.regions.covered > 0,
        "No compiler regions executed under coverage"
    );
    Ok(result)
}

pub fn collect(
    manifest: &Path,
    out: &Path,
    cases: u32,
    seed: u64,
    size: u32,
    limits: StorageLimits,
) -> Result<bool> {
    let manifest = fs::canonicalize(manifest)
        .with_context(|| format!("The lab manifest is absent at {}", manifest.display()))?;
    let project = manifest
        .parent()
        .context("The manifest has no parent directory")?;
    reserve_directory(out)?;
    let out = fs::canonicalize(out)?;
    let budget = StorageBudget::new(&out, limits)?;
    let target = private_build_directory(&out)?;
    let mut stop_note = None;
    let result = (|| -> Result<bool> {
        budget.check()?;
        let raw = out.join("coverage.json");
        let mut command = Command::new("cargo");
        command
            .args([
                "llvm-cov",
                "run",
                "--locked",
                "--offline",
                "--manifest-path",
            ])
            .arg(&manifest)
            .args([
                "--bin",
                "compiler-lab",
                "--json",
                "--skip-functions",
                "--dep-coverage",
                "cranelift-codegen,cranelift-frontend",
                "--output-path",
            ])
            .arg(&raw)
            .args([
                "--",
                "run",
                "--lane",
                "clif",
                "--cases",
                &cases.to_string(),
                "--seed",
                &seed.to_string(),
                "--size",
                &size.to_string(),
                "--out",
            ])
            .arg(out.join("campaign"));
        configure(&mut command, project, &target)?;
        let execution = run_command_with_budget(&mut command, Duration::from_secs(3600), &budget)?;
        write_json(&out.join("command.json"), &execution)?;
        if execution.status != ProcessStatus::Success {
            crate::output::error_line(format_args!("{}", execution.stderr));
            if execution.status == ProcessStatus::StorageLimit {
                let usage = budget.usage()?;
                stop_note = Some(format!(
                    "The coverage build stopped at a storage limit: used {} bytes, maximum {} bytes, available {} bytes, minimum {} bytes",
                    usage.used_bytes, limits.max_bytes, usage.free_bytes, limits.min_free_bytes
                ));
            }
            return Ok(false);
        }
        let value: Value = serde_json::from_reader(BufReader::new(
            File::open(&raw)
                .with_context(|| format!("Open the LLVM coverage JSON {}", raw.display()))?,
        ))
        .with_context(|| format!("Read the LLVM coverage JSON {}", raw.display()))?;
        let summary = summarize(&value)?;
        write_json(&out.join("summary.json"), &summary)?;
        budget.check()?;
        crate::output::line(format_args!("Scope: {}", summary.scope));
        crate::output::line(format_args!(
            "Lines: {}/{}",
            summary.lines.covered, summary.lines.count
        ));
        crate::output::line(format_args!(
            "Regions: {}/{}",
            summary.regions.covered, summary.regions.count
        ));
        crate::output::line(format_args!(
            "Functions: {}/{}",
            summary.functions.covered, summary.functions.count
        ));
        crate::output::line(format_args!("Coverage: {}", raw.display()));
        Ok(true)
    })();
    let cleanup = remove_owned_tree(&out, &target);
    let usage = budget.usage()?;
    write_json(
        &out.join("storage.json"),
        &CoverageStorage {
            limits,
            usage,
            build_removed: cleanup.is_ok(),
            error: cleanup
                .as_ref()
                .err()
                .map(|error| format!("{error:#}"))
                .or_else(|| result.as_ref().err().map(|error| format!("{error:#}")))
                .or(stop_note.clone()),
        },
    )?;
    cleanup?;
    match result {
        Err(error) if error.downcast_ref::<StorageLimitError>().is_some() => {
            crate::output::error_line(format_args!("{error:#}"));
            Ok(false)
        }
        result => result,
    }
}

#[derive(Serialize)]
struct CoverageStorage {
    limits: StorageLimits,
    usage: StorageUsage,
    build_removed: bool,
    error: Option<String>,
}

fn private_build_directory(out: &Path) -> Result<PathBuf> {
    let target = out.join(".build");
    fs::create_dir(&target)?;
    fs::write(
        target.join("CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n# Temporary compiler-lab build files.\n",
    )?;
    Ok(target)
}

pub(crate) fn configure(command: &mut Command, project: &Path, target: &Path) -> Result<()> {
    command
        .current_dir(project)
        .env("CARGO_LLVM_COV_TARGET_DIR", target)
        .env("CARGO_LLVM_COV_SETUP", "no")
        .env("CARGO_PROFILE_DEV_DEBUG", "0");
    for key in [
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "LLVM_PROFILE_FILE",
        "NIX_BUILD_TOP",
    ] {
        command.env_remove(key);
    }
    let local_tools = project.join(".tools/bin");
    if local_tools.is_dir() {
        let mut paths = vec![local_tools];
        if let Some(path) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&path));
        }
        command.env("PATH", std::env::join_paths(paths)?);
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) struct StorageCommandStop(pub(crate) String);

impl std::fmt::Display for StorageCommandStop {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for StorageCommandStop {}

pub(crate) fn is_storage_stop(error: &anyhow::Error) -> bool {
    error.downcast_ref::<StorageLimitError>().is_some()
        || error.downcast_ref::<StorageCommandStop>().is_some()
}

fn checked(
    command: &mut Command,
    timeout: Duration,
    archive: &Path,
    budget: &StorageBudget,
) -> Result<ProcessOutput> {
    let output = run_command_with_budget(command, timeout, budget)?;
    write_json(archive, &output)?;
    if output.status == ProcessStatus::StorageLimit {
        return Err(StorageCommandStop(output.stderr.clone()).into());
    }
    ensure!(
        output.status == ProcessStatus::Success,
        "Coverage command failed. Evidence: {}\n{}",
        archive.display(),
        output.stderr
    );
    Ok(output)
}

pub(crate) struct InstrumentedCompiler {
    pub binary: PathBuf,
    pub mapping: CoverageMap,
    pub preparation: PreparationTiming,
    pub cache: CacheReport,
}

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct FeedbackTiming {
    pub counters: CounterTimings,
    pub decode_ns: u64,
    pub evaluate_ns: u64,
    pub write_ns: u64,
}

pub(crate) struct MeasuredCoverage {
    pub hits: HitSet,
    pub timing: FeedbackTiming,
}

impl InstrumentedCompiler {
    pub fn prepare(
        manifest: &Path,
        out: &Path,
        budget: &StorageBudget,
        cache_settings: &CacheSettings,
    ) -> Result<Self> {
        let start = Instant::now();
        let manifest = fs::canonicalize(manifest)
            .with_context(|| format!("The lab manifest is absent at {}", manifest.display()))?;
        ensure!(
            manifest.is_file(),
            "The lab manifest is not a file at {}",
            manifest.display()
        );
        let project = manifest.parent().context("The manifest has no parent")?;
        let out = fs::canonicalize(out).context("Find the instrumentation directory")?;
        let target = private_build_directory(&out)?;
        let result = (|| -> Result<Self> {
            let mut preparation = PreparationTiming::default();
            let scan_start = Instant::now();
            let directory = BuildCache::directory(cache_settings, project)?;
            ensure!(
                !directory.starts_with(crate::coverage_cache::run_directory(&out))
                    && !crate::coverage_cache::run_directory(&out).starts_with(&directory),
                "The build cache and run evidence must use separate directories"
            );
            let inputs = InputIdentity::capture(&manifest, &out, &directory, budget, false)?;
            preparation.input_scan_ns = elapsed_ns(scan_start);
            let filters =
                compiler_lab::coverage_map::compiler_source_filters(cranelift_codegen::VERSION);
            let includes: Vec<_> = filters.iter().map(String::as_str).collect();
            let lookup_start = Instant::now();
            let cache = BuildCache::open(&directory, &inputs.key, cache_settings)?;
            let mut report = cache.report();
            let cached = cache.lookup(&out, budget, &mut report, &includes)?;
            preparation.lookup_ns = elapsed_ns(lookup_start);
            if let Some(cached) = cached {
                preparation.install_ns = cached.install_ns;
                preparation.mapping_ns = cached.mapping_ns;
                preparation.lookup_ns = preparation
                    .lookup_ns
                    .saturating_sub(cached.install_ns)
                    .saturating_sub(cached.mapping_ns);
                preparation.total_ns = elapsed_ns(start);
                write_json(&out.join("build-cache.json"), &report)?;
                write_json(&out.join("preparation.json"), &preparation)?;
                return Ok(Self {
                    binary: cached.binary,
                    mapping: cached.mapping,
                    preparation,
                    cache: report,
                });
            }
            write_json(&out.join("build-cache.json"), &report)?;
            let build_start = Instant::now();
            let mut build = Command::new(&inputs.cargo);
            configure(&mut build, project, &target)?;
            build
                .args([
                    "llvm-cov",
                    "run",
                    "--locked",
                    "--offline",
                    "--json",
                    "--skip-functions",
                    "--dep-coverage",
                    "cranelift-codegen,cranelift-frontend",
                    "--manifest-path",
                ])
                .arg(&manifest)
                .arg("--output-path")
                .arg(out.join("build-coverage.json"))
                .args([
                    "--bin",
                    "compiler-lab",
                    "--target",
                    &inputs.host,
                    "--",
                    "--version",
                ]);
            checked(
                &mut build,
                Duration::from_secs(3600),
                &out.join("build.json"),
                budget,
            )?;
            preparation.build_ns = elapsed_ns(build_start);
            let scan_start = Instant::now();
            let after = InputIdentity::capture(&manifest, &out, &directory, budget, true)?;
            preparation.input_scan_ns = preparation
                .input_scan_ns
                .saturating_add(elapsed_ns(scan_start));
            if after.key != inputs.key {
                write_json(&out.join("changed-build-inputs.json"), &after)?;
            }
            ensure!(
                after.key == inputs.key,
                "Instrumented build inputs changed. The build cannot enter the cache"
            );
            let install_start = Instant::now();
            let binary = out.join(format!(
                "compiler-lab-instrumented{}",
                std::env::consts::EXE_SUFFIX
            ));
            fs::copy(
                target.join(&inputs.host).join(format!(
                    "debug/compiler-lab{}",
                    std::env::consts::EXE_SUFFIX
                )),
                &binary,
            )
            .context("Preserve the instrumented compiler binary")?;
            budget.check()?;
            preparation.install_ns = elapsed_ns(install_start);
            let mapping_start = Instant::now();
            let mapping = CoverageMap::from_binary(&binary, &includes)?;
            ensure!(
                mapping.binary_hash() == file_hash(&binary)?,
                "The coverage mapping does not identify the preserved executable"
            );
            let mapping_path = out.join(format!(
                "coverage-map-{}-v{}.bin",
                mapping.binary_hash(),
                mapping.profile_version()
            ));
            mapping.write(&mapping_path)?;
            preparation.mapping_ns = elapsed_ns(mapping_start);
            budget.check()?;
            let install_start = Instant::now();
            cache.publish(&out, &binary, &mapping_path, &mut report)?;
            preparation.install_ns = preparation
                .install_ns
                .saturating_add(elapsed_ns(install_start));
            preparation.total_ns = elapsed_ns(start);
            write_json(&out.join("build-cache.json"), &report)?;
            write_json(&out.join("preparation.json"), &preparation)?;
            Ok(Self {
                binary,
                mapping,
                preparation,
                cache: report,
            })
        })();
        let cleanup_start = Instant::now();
        remove_owned_tree(&out, &target).with_context(|| match &result {
            Err(error) => format!("Remove the private coverage build after {error:#}"),
            Ok(_) => "Remove the private coverage build".to_owned(),
        })?;
        result
            .map(|mut compiler| {
                compiler.preparation.install_ns = compiler
                    .preparation
                    .install_ns
                    .saturating_add(elapsed_ns(cleanup_start));
                compiler.preparation.total_ns = elapsed_ns(start);
                compiler
            })
            .and_then(|compiler| {
                write_json(&out.join("preparation.json"), &compiler.preparation)?;
                Ok(compiler)
            })
    }

    pub fn measure(
        &self,
        execution: &mut ProcessOutput,
        feedback: &Path,
        budget: &StorageBudget,
    ) -> Result<MeasuredCoverage> {
        budget.check()?;
        let decode_start = Instant::now();
        let counters: CollectedCounters = serde_json::from_str(&execution.stdout)
            .context("Decode direct compiler counter feedback")?;
        let decode_ns = elapsed_ns(decode_start);
        execution.stdout.clear();
        let evaluate_start = Instant::now();
        let hits = self.mapping.evaluate(&counters.snapshot)?;
        ensure!(
            hits.count() > 0,
            "No compiler source region entries executed"
        );
        let evaluate_ns = elapsed_ns(evaluate_start);
        let write_start = Instant::now();
        hits.write(feedback)?;
        let write_ns = elapsed_ns(write_start);
        budget.check()?;
        Ok(MeasuredCoverage {
            hits,
            timing: FeedbackTiming {
                counters: counters.timings,
                decode_ns,
                evaluate_ns,
                write_ns,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn copy_sources(source: &Path, destination: &Path) {
        fs::create_dir(destination).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                copy_sources(&entry.path(), &destination.join(entry.file_name()));
            } else {
                fs::copy(entry.path(), destination.join(entry.file_name())).unwrap();
            }
        }
    }

    fn real_build_fixture(root: &Path) -> (PathBuf, CacheSettings) {
        let original = Path::new(env!("CARGO_MANIFEST_DIR"));
        let project = root.join("project");
        crate::build_inputs::copy(original, &project).unwrap();
        if original.join(".tools").exists() {
            std::os::unix::fs::symlink(original.join(".tools"), project.join(".tools")).unwrap();
        }
        if original.join(".cargo").exists() {
            copy_sources(&original.join(".cargo"), &project.join(".cargo"));
        }
        let settings = CacheSettings {
            directory: Some(root.join("cache")),
            max_bytes: 512 * 1024 * 1024,
            min_free_bytes: 0,
        };
        (project.join("Cargo.toml"), settings)
    }

    fn real_build_budget(out: &Path) -> StorageBudget {
        fs::create_dir(out).unwrap();
        StorageBudget::new(
            out,
            StorageLimits {
                max_bytes: 16 * 1024 * 1024 * 1024,
                min_free_bytes: 0,
            },
        )
        .unwrap()
    }

    #[test]
    #[ignore = "Requires cargo-llvm-cov, llvm-tools-preview, and offline compiler dependencies. Performs real instrumented builds."]
    fn real_cache_reuses_concurrent_builds_and_rebuilds_corruption_and_source_changes() {
        let temporary = tempfile::tempdir().unwrap();
        let (manifest, settings) = real_build_fixture(temporary.path());
        let first_out = temporary.path().join("first");
        let second_out = temporary.path().join("second");
        let first_budget = real_build_budget(&first_out);
        let second_budget = real_build_budget(&second_out);
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                InstrumentedCompiler::prepare(&manifest, &first_out, &first_budget, &settings)
                    .unwrap()
            });
            let second = scope.spawn(|| {
                InstrumentedCompiler::prepare(&manifest, &second_out, &second_budget, &settings)
                    .unwrap()
            });
            (first.join().unwrap(), second.join().unwrap())
        });
        let mut statuses = [first.cache.status.as_str(), second.cache.status.as_str()];
        statuses.sort();
        assert_eq!(statuses, ["hit", "miss"]);
        assert_eq!(first.cache.key, second.cache.key);
        assert_eq!(first.cache.binary_blake3, second.cache.binary_blake3);
        assert_eq!(
            [first.preparation.build_ns, second.preparation.build_ns]
                .iter()
                .filter(|cost| **cost == 0)
                .count(),
            1
        );
        assert!(!first_out.join(".build").exists());
        assert!(!second_out.join(".build").exists());
        let warm_out = if first.cache.status == "hit" {
            &first_out
        } else {
            &second_out
        };
        assert!(warm_out.join("build-cached.json").exists());
        assert!(!warm_out.join("build.json").exists());
        let mut version = Command::new(&second.binary);
        version
            .arg("--version")
            .env("LLVM_PROFILE_FILE", second_out.join("version.profraw"));
        checked(
            &mut version,
            Duration::from_secs(30),
            &second_out.join("version.json"),
            &second_budget,
        )
        .unwrap();

        let entry = settings
            .directory
            .as_ref()
            .unwrap()
            .join("entries")
            .join(&first.cache.key);
        fs::write(
            entry.join("compiler-lab-instrumented"),
            b"corrupt executable",
        )
        .unwrap();
        assert_eq!(file_hash(&first.binary).unwrap(), first.cache.binary_blake3);
        assert_eq!(
            file_hash(&second.binary).unwrap(),
            second.cache.binary_blake3
        );
        let repair_out = temporary.path().join("repair");
        let repair_budget = real_build_budget(&repair_out);
        let repaired =
            InstrumentedCompiler::prepare(&manifest, &repair_out, &repair_budget, &settings)
                .unwrap();
        assert_eq!(repaired.cache.status, "corrupt");
        assert_eq!(repaired.cache.publication, "published");
        assert!(repaired.preparation.build_ns > 0);
        fs::write(entry.join("coverage-map.bin"), b"corrupt mapping").unwrap();
        let corrupt_map_out = temporary.path().join("corrupt-map");
        let corrupt_map_budget = real_build_budget(&corrupt_map_out);
        let cache = BuildCache::open(
            settings.directory.as_ref().unwrap(),
            &repaired.cache.key,
            &settings,
        )
        .unwrap();
        let mut report = cache.report();
        let filters =
            compiler_lab::coverage_map::compiler_source_filters(cranelift_codegen::VERSION);
        let includes: Vec<_> = filters.iter().map(String::as_str).collect();
        assert!(
            cache
                .lookup(
                    &corrupt_map_out,
                    &corrupt_map_budget,
                    &mut report,
                    &includes
                )
                .unwrap()
                .is_none()
        );
        assert_eq!(report.status, "corrupt");
        assert!(!corrupt_map_out.join("compiler-lab-instrumented").exists());
        assert_eq!(
            file_hash(&repaired.binary).unwrap(),
            repaired.cache.binary_blake3
        );
        drop(cache);

        let source = manifest.parent().unwrap().join("src/main.rs");
        fs::OpenOptions::new()
            .append(true)
            .open(&source)
            .unwrap()
            .write_all(b"\nconst _: u8 = 17;\n")
            .unwrap();
        let changed_out = temporary.path().join("changed");
        let changed_budget = real_build_budget(&changed_out);
        let changed =
            InstrumentedCompiler::prepare(&manifest, &changed_out, &changed_budget, &settings)
                .unwrap();
        assert_eq!(changed.cache.status, "miss");
        assert_ne!(changed.cache.key, first.cache.key);
        assert!(changed.preparation.build_ns > 0);
        fs::OpenOptions::new()
            .append(true)
            .open(source)
            .unwrap()
            .write_all(b"\ncompile_error!(\"Cache failure publication test\");\n")
            .unwrap();
        let failed_out = temporary.path().join("failed");
        let failed_budget = real_build_budget(&failed_out);
        assert!(
            InstrumentedCompiler::prepare(&manifest, &failed_out, &failed_budget, &settings)
                .is_err()
        );
        let failed: Value =
            serde_json::from_reader(File::open(failed_out.join("build-cache.json")).unwrap())
                .unwrap();
        assert!(
            !settings
                .directory
                .as_ref()
                .unwrap()
                .join("entries")
                .join(failed["key"].as_str().unwrap())
                .exists()
        );
        assert!(!failed_out.join(".build").exists());
    }

    #[test]
    #[ignore = "Requires cargo-llvm-cov, llvm-tools-preview, and offline compiler dependencies. Performs a real instrumented build."]
    fn real_build_rejects_inputs_changed_after_the_initial_scan() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        let temporary = tempfile::tempdir().unwrap();
        let (manifest, settings) = real_build_fixture(temporary.path());
        let out = temporary.path().join("changed-inputs");
        let budget = real_build_budget(&out);
        let complete = Arc::new(AtomicBool::new(false));
        let watcher_complete = complete.clone();
        let watched = out.join("build-inputs.json");
        let source = manifest.parent().unwrap().join("src/main.rs");
        let writer = std::thread::spawn(move || {
            while !watched.exists() {
                if watcher_complete.load(Ordering::Acquire) {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            fs::OpenOptions::new()
                .append(true)
                .open(source)
                .unwrap()
                .write_all(b"\nconst _: u8 = 29;\n")
                .unwrap();
            true
        });
        let result = InstrumentedCompiler::prepare(&manifest, &out, &budget, &settings);
        complete.store(true, Ordering::Release);
        assert!(writer.join().unwrap());
        let error = format!("{:#}", result.err().expect("the build must fail"));
        assert!(
            error.contains("Instrumented build inputs changed"),
            "A changed-input build must fail on the changed inputs, not on {error}"
        );
        let after: Value =
            serde_json::from_reader(File::open(out.join("changed-build-inputs.json")).unwrap())
                .unwrap();
        let initial: Value =
            serde_json::from_reader(File::open(out.join("build-inputs.json")).unwrap()).unwrap();
        assert_ne!(initial["key"], after["key"]);
        assert!(
            !settings
                .directory
                .as_ref()
                .unwrap()
                .join("entries")
                .join(initial["key"].as_str().unwrap())
                .exists()
        );
        assert!(!out.join(".build").exists());
    }

    #[test]
    fn coverage_without_compiler_execution_fails() {
        let value = json!({
            "type": "llvm.coverage.json.export",
            "data": [{"files": [{
                "filename": "compiler.rs",
                "summary": {
                    "lines": {"covered": 0, "count": 20},
                    "regions": {"covered": 0, "count": 40},
                    "functions": {"covered": 0, "count": 3}
                }
            }]}]
        });
        assert!(summarize(&value).is_err());
    }
}
