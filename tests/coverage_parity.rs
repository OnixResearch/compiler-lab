//! Explicit LLVM parity checks. Default test runs do not need instrumented images.

#[cfg(coverage)]
#[path = "fixtures/coverage.rs"]
mod fixture;

use anyhow::{Context, Result, ensure};
use compiler_lab::{
    case::{self, Case},
    coverage_map::CoverageMap,
    coverage_runtime::{CollectedCounters, Snapshot},
    evaluator::{Condition, Step},
    integer::Op,
};
use md5::{Digest, Md5};
use serde_json::{Value, json};
#[cfg(coverage)]
use std::ffi::CString;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

type Entries = BTreeMap<String, BTreeSet<(u32, u32)>>;

#[cfg(coverage)]
unsafe extern "C" {
    fn __llvm_profile_set_filename(filename: *const std::ffi::c_char);
    fn __llvm_profile_write_file() -> std::ffi::c_int;
    fn __llvm_profile_reset_counters();
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    serde_json::to_writer_pretty(File::create(path)?, value)?;
    Ok(())
}

fn command(command: &mut Command, evidence: &Path, label: &str) -> Result<Vec<u8>> {
    write_json(
        &evidence.join(format!("{label}-command.json")),
        &json!({
            "program": command.get_program().to_string_lossy(),
            "arguments": command.get_args().map(|arg| arg.to_string_lossy()).collect::<Vec<_>>(),
        }),
    )?;
    let output = command.output()?;
    fs::write(evidence.join(format!("{label}.stdout")), &output.stdout)?;
    fs::write(evidence.join(format!("{label}.stderr")), &output.stderr)?;
    ensure!(
        output.status.success(),
        "{label} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

struct Tools {
    cov: PathBuf,
    profdata: PathBuf,
}

impl Tools {
    fn matched(evidence: &Path) -> Result<Self> {
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let version = command(Command::new(&rustc).arg("-vV"), evidence, "rustc")?;
        let version = std::str::from_utf8(&version)?;
        let host = version
            .lines()
            .find_map(|line| line.strip_prefix("host: "))
            .context("Rustc has no host triple")?;
        let llvm_version = version
            .lines()
            .find_map(|line| line.strip_prefix("LLVM version: "))
            .context("Rustc has no LLVM version")?;
        let root = command(
            Command::new(&rustc).args(["--print", "sysroot"]),
            evidence,
            "sysroot",
        )?;
        let tools = Path::new(std::str::from_utf8(&root)?.trim())
            .join("lib/rustlib")
            .join(host)
            .join("bin");
        let result = Self {
            cov: tools.join("llvm-cov"),
            profdata: tools.join("llvm-profdata"),
        };
        for (label, path) in [
            ("llvm-cov", &result.cov),
            ("llvm-profdata", &result.profdata),
        ] {
            let output = command(Command::new(path).arg("--version"), evidence, label)?;
            ensure!(
                std::str::from_utf8(&output)?.contains(llvm_version),
                "{label} does not match rustc LLVM {llvm_version}"
            );
        }
        Ok(result)
    }

    fn export(&self, binary: &Path, profile: &Path, evidence: &Path, label: &str) -> Result<Value> {
        let path = evidence.join(format!("{label}.json"));
        let mut export = Command::new(&self.cov);
        export
            .arg("export")
            .arg(binary)
            .arg(format!("-instr-profile={}", profile.display()))
            .stdout(Stdio::from(File::create(&path)?));
        command(&mut export, evidence, label)?;
        serde_json::from_reader(File::open(path)?).context("Decode LLVM export")
    }

    fn merge(&self, inputs: &[PathBuf], output: &Path, evidence: &Path, label: &str) -> Result<()> {
        ensure!(!inputs.is_empty(), "No real LLVM profiles exist");
        command(
            Command::new(&self.profdata)
                .args(["merge", "-sparse"])
                .args(inputs)
                .arg("-o")
                .arg(output),
            evidence,
            label,
        )?;
        Ok(())
    }
}

fn llvm_entries(export: &Value, includes: &[&str]) -> Result<Entries> {
    ensure!(
        export["type"] == "llvm.coverage.json.export",
        "Invalid LLVM export"
    );
    let mut entries = Entries::new();
    for record in export["data"].as_array().context("No LLVM data")? {
        for file in record["files"].as_array().context("No LLVM files")? {
            let name = file["filename"].as_str().context("No LLVM filename")?;
            let Some(include) = includes
                .iter()
                .copied()
                .find(|include| name.contains(*include))
            else {
                continue;
            };
            // The mapping contract uses package-relative source coordinates.
            let name = if include.starts_with('/') && include.len() > 2 {
                let index = name
                    .find(include)
                    .context("LLVM source path has no filter")?;
                if include.ends_with('/') {
                    &name[index + include.len()..]
                } else {
                    &name[index + 1..]
                }
            } else {
                name
            };
            for segment in file["segments"].as_array().context("No LLVM segments")? {
                let segment = segment.as_array().context("Invalid LLVM segment")?;
                ensure!(segment.len() == 6, "Unexpected LLVM segment fields");
                if segment[2].as_u64().context("No segment count")? > 0
                    && segment[3].as_bool().context("No segment count flag")?
                    && segment[4].as_bool().context("No segment entry flag")?
                    && !segment[5].as_bool().context("No segment gap flag")?
                {
                    entries.entry(name.to_owned()).or_default().insert((
                        segment[0].as_u64().context("No segment line")?.try_into()?,
                        segment[1]
                            .as_u64()
                            .context("No segment column")?
                            .try_into()?,
                    ));
                }
            }
        }
    }
    ensure!(
        !entries.is_empty(),
        "LLVM has no executed source entries for {includes:?}"
    );
    Ok(entries)
}

// LLVM defines name references as the low 64 bits of MD5. This is not an artifact identity.
fn llvm_name_reference(name: &str) -> u64 {
    u64::from_le_bytes(Md5::digest(name.as_bytes())[..8].try_into().unwrap())
}

fn compare(
    tools: &Tools,
    binary: &Path,
    snapshot: &Snapshot,
    raw_profiles: &[PathBuf],
    includes: &[&str],
    evidence: &Path,
) -> Result<Entries> {
    write_json(&evidence.join("snapshot.json"), snapshot)?;
    let mut identity = blake3::Hasher::new();
    identity.update_reader(File::open(binary)?)?;
    let binary_blake3 = identity.finalize().to_hex().to_string();
    let reference_profile = evidence.join("reference.profdata");
    tools.merge(
        raw_profiles,
        &reference_profile,
        evidence,
        "reference-merge",
    )?;
    let reference = tools.export(binary, &reference_profile, evidence, "reference-export")?;
    let mut names = BTreeMap::new();
    for record in reference["data"].as_array().context("No LLVM data")? {
        for function in record["functions"]
            .as_array()
            .context("No LLVM functions")?
        {
            let name = function["name"].as_str().context("No LLVM function name")?;
            let hash = llvm_name_reference(name);
            if let Some(previous) = names.insert(hash, name) {
                ensure!(previous == name, "LLVM name-reference collision");
            }
        }
    }
    let text_path = evidence.join("snapshot.proftext");
    let mut text = File::create(&text_path)?;
    let mut matched = 0;
    for function in &snapshot.functions {
        if let Some(name) = names.get(&function.name_hash) {
            writeln!(
                text,
                "{name}\n{}\n{}",
                function.func_hash,
                function.counters.len()
            )?;
            for count in &function.counters {
                writeln!(text, "{count}")?;
            }
            writeln!(text)?;
            matched += 1;
        }
    }
    ensure!(matched > 0, "No live LLVM function names match");
    text.flush()?;
    let profile = evidence.join("snapshot.profdata");
    tools.merge(&[text_path], &profile, evidence, "snapshot-merge")?;
    let export = tools.export(binary, &profile, evidence, "snapshot-export")?;
    let expected = llvm_entries(&export, includes)?;
    let mapping = CoverageMap::from_binary(binary, includes)?;
    ensure!(
        mapping.binary_hash() == binary_blake3,
        "Binary BLAKE3 identity differs"
    );
    mapping.write(&evidence.join("coverage-map.bin"))?;
    let hits = mapping.evaluate(snapshot)?;
    hits.write(&evidence.join("hits.bin"))?;
    let actual = mapping.entries(&hits)?;
    write_json(&evidence.join("llvm-entries.json"), &expected)?;
    write_json(&evidence.join("live-entries.json"), &actual)?;
    let raw_entries = llvm_entries(&reference, includes)?;
    write_json(&evidence.join("raw-entries.json"), &raw_entries)?;
    let equal = actual == expected && actual == raw_entries;
    write_json(
        &evidence.join("comparison.json"),
        &json!({
            "binary_blake3": binary_blake3,
            "matched_functions": matched,
            "live_entries": actual.values().map(BTreeSet::len).sum::<usize>(),
            "llvm_entries": expected.values().map(BTreeSet::len).sum::<usize>(),
            "equal": equal,
        }),
    )?;
    ensure!(
        equal,
        "LLVM source-entry sets differ. Evidence: {}",
        evidence.display()
    );
    Ok(actual)
}

fn worker_parity(tools: &Tools, binary: &Path, root: &Path) -> Result<()> {
    let filters = compiler_lab::coverage_map::compiler_source_filters(cranelift_codegen::VERSION);
    let includes: Vec<_> = filters.iter().map(String::as_str).collect();
    for seed in [1, 17, 64, u64::MAX] {
        let evidence = root.join(format!("workers-{seed}"));
        fs::create_dir(&evidence)?;
        let bundle = evidence.join("bundle");
        fs::create_dir(&bundle)?;
        let mut case: Case = case::generate(seed, 24);
        case.steps.insert(
            0,
            Step::Switch {
                cases: (0..8).map(|label| (label, Op::Add, label + 1)).collect(),
                default: (Op::Xor, 17),
            },
        );
        case.steps.push(Step::Branch {
            condition: Condition::UnsignedLess,
            pivot: 7,
            then_op: Op::RotateLeft,
            else_op: Op::Xor,
            immediate: 3,
        });
        case.steps.push(Step::Loop {
            limit: 8,
            op: Op::Add,
            immediate: 9,
        });
        case.inputs.truncate(case::MAX_INPUTS - 3);
        case.inputs.extend([[0, 0], [1, 3], [u64::MAX, 8]]);
        case.validate()?;
        write_json(&bundle.join("case.json"), &case)?;
        write_json(
            &bundle.join("config.json"),
            &json!({"schema": 1, "lane": "clif", "daemons": [], "toolchain": "1.99.0", "timeout_ms": 60000}),
        )?;
        let profiles = evidence.join("raw");
        fs::create_dir(&profiles)?;
        command(
            Command::new(binary)
                .arg("replay")
                .arg(&bundle)
                .arg("--out")
                .arg(evidence.join("reference-replay"))
                .env("LLVM_PROFILE_FILE", profiles.join("%p.profraw")),
            &evidence,
            "reference-replay",
        )?;
        let mut raw_profiles = fs::read_dir(&profiles)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        raw_profiles.sort();
        ensure!(
            raw_profiles.len() == 5,
            "Expected one parent and four isolated worker profiles"
        );
        let output = command(
            Command::new(binary)
                .arg("replay")
                .arg(&bundle)
                .arg("--collect-counters")
                .arg("--out")
                .arg(evidence.join("live-replay"))
                .env("LLVM_PROFILE_FILE", evidence.join("unexpected-%p.profraw")),
            &evidence,
            "live-replay",
        )?;
        let counters: CollectedCounters = serde_json::from_slice(&output)?;
        write_json(&evidence.join("collected-counters.json"), &counters)?;
        let entries = compare(
            tools,
            binary,
            &counters.snapshot,
            &raw_profiles,
            &includes,
            &evidence,
        )?;
        // These source ranges identify the pinned Cranelift 0.137.0 table emitters.
        ensure!(
            entries.iter().any(|(file, locations)| {
                file.ends_with("/src/switch.rs")
                    && locations.iter().any(|(line, _)| (201..=259).contains(line))
            }),
            "The frontend jump-table region has no executed entries"
        );
        ensure!(
            entries.iter().any(|(file, locations)| {
                (file == "src/isa/aarch64/inst/emit.rs"
                    && locations
                        .iter()
                        .any(|(line, _)| (3240..=3331).contains(line)))
                    || (file == "src/isa/x64/inst/emit.rs"
                        && locations.iter().any(|(line, _)| (689..=753).contains(line)))
            }),
            "The native jump-table region has no executed entries"
        );
        write_json(
            &evidence.join("switch-coverage.json"),
            &json!({"frontend_jump_table": true, "native_jump_table": true}),
        )?;
    }
    Ok(())
}

#[cfg(coverage)]
fn fixture_parity(tools: &Tools, root: &Path) -> Result<()> {
    let binary = std::env::current_exe()?;
    fs::copy(&binary, root.join("fixture-instrumented"))?;
    for input in [0, 1, 2, 3, 7, 12] {
        let evidence = root.join(format!("fixture-{input}"));
        fs::create_dir(&evidence)?;
        let raw = evidence.join("fixture.profraw");
        let filename = CString::new(raw.as_os_str().as_encoded_bytes())?;
        unsafe {
            __llvm_profile_set_filename(filename.as_ptr());
            __llvm_profile_reset_counters();
        }
        std::hint::black_box(fixture::exercise(input));
        let snapshot = Snapshot::capture()?;
        ensure!(
            unsafe { __llvm_profile_write_file() } == 0,
            "LLVM profile write failed"
        );
        compare(
            tools,
            &binary,
            &snapshot,
            &[raw],
            &["/tests/fixtures/coverage.rs"],
            &evidence,
        )?;
    }
    Ok(())
}

#[cfg(not(coverage))]
fn fixture_parity(_: &Tools, _: &Path) -> Result<()> {
    anyhow::bail!("This explicit test needs cargo-llvm-cov instrumentation and cfg(coverage)")
}

#[test]
#[ignore = "Needs cargo-llvm-cov dependency coverage, an instrumented compiler image, and matched LLVM tools"]
fn coverage_parity() -> Result<()> {
    ensure!(
        cfg!(coverage),
        "Run this test through cargo llvm-cov with dependency coverage"
    );
    let root = PathBuf::from(
        std::env::var_os("COMPILER_LAB_COVERAGE_EVIDENCE")
            .context("Set COMPILER_LAB_COVERAGE_EVIDENCE to a new evidence directory")?,
    );
    fs::create_dir_all(&root)?;
    let binary = PathBuf::from(
        std::env::var_os("COMPILER_LAB_COVERAGE_BINARY")
            .context("Set COMPILER_LAB_COVERAGE_BINARY to the instrumented compiler")?,
    );
    let tools = Tools::matched(&root)?;
    worker_parity(&tools, &binary, &root)?;
    fixture_parity(&tools, &root)?;
    write_json(
        &root.join("parity.json"),
        &json!({"equal": true, "worker_cases": 4, "fixture_cases": 6}),
    )?;
    Ok(())
}
