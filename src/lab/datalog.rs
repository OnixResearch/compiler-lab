//! Datalog differential lane: one generated program, two Souffle execution modes.
//!
//! The interpreter evaluates the program directly. The compiled mode synthesizes C++ and builds an executable.
//! The result relation is an unordered set of tuples, so this lane reads the CSV output itself.
//! A 32-bit engine reports `unavailable`, never a mismatch.

use super::*;
use anyhow::bail;
use compiler_lab::datalog as emitter;

fn stage(
    backend: &str,
    phase: &str,
    command: &mut Command,
    directory: &Path,
    timeout: Duration,
) -> Result<Observation> {
    let note = format!("Command: {command:?}");
    let observation = match run_command(command, timeout) {
        Ok(process) => Observation {
            backend: backend.to_owned(),
            phase: phase.to_owned(),
            outcome: process_outcome(&process, phase != "execute"),
            values: None,
            note,
            process: Some(process),
            compile_process: None,
            rust_run: None,
        },
        Err(error) => {
            let mut observation = error_observation(backend, error);
            observation.phase = phase.to_owned();
            observation.note = format!("{note}\n{}", observation.note);
            observation
        }
    };
    write_json(
        &directory.join(format!("{backend}-{phase}.json")),
        &observation,
    )?;
    Ok(observation)
}

/// Read the unordered `result` relation and order it by `Case::expected()`.
///
/// Exactly one tuple must exist for every `(i, w)` key in range, and none outside it.
fn read_result(directory: &Path, inputs: usize, stride: usize) -> Result<Vec<u64>> {
    let path = directory.join("result.csv");
    let text = fs::read_to_string(&path)
        .with_context(|| format!("The result relation {} is absent", path.display()))?;
    let mut values: BTreeMap<(u64, u64), u64> = BTreeMap::new();
    for (number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let fields: Vec<_> = line.split('\t').collect();
        ensure!(
            fields.len() == 3,
            "Line {} of the result relation has {} fields, not 3",
            number + 1,
            fields.len()
        );
        let parse = |field: &str, name: &str| -> Result<u64> {
            field
                .trim()
                .parse::<u64>()
                .with_context(|| format!("Line {} has an invalid {name}", number + 1))
        };
        let key = (
            parse(fields[0], "input number")?,
            parse(fields[1], "word number")?,
        );
        let value = parse(fields[2], "value")?;
        ensure!(
            key.0 < inputs as u64 && key.1 < stride as u64,
            "The result relation holds the out-of-range tuple {key:?}"
        );
        if let Some(previous) = values.insert(key, value) {
            bail!(
                "The result relation holds two values for {key:?}: {previous} and {value}"
            );
        }
    }
    let mut ordered = Vec::with_capacity(inputs * stride);
    for index in 0..inputs as u64 {
        for word in 0..stride as u64 {
            let key = (index, word);
            ordered.push(values.get(&key).copied().with_context(|| {
                format!("The result relation has no tuple for {key:?}")
            })?);
        }
    }
    Ok(ordered)
}

/// The two probe outcomes that a run reports before any case executes.
enum Probe {
    /// The engine holds a 64-bit unsigned word, or it does not.
    Domain(bool),
    /// The engine did not answer before the deadline.
    Timeout(ProcessOutput),
    /// The engine did not start at all.
    Failed(String),
}

/// Check that this engine holds a 64-bit unsigned word before any run.
fn domain_probe(config: &RunConfig, directory: &Path, timeout: Duration) -> Result<Probe> {
    let probe = directory.join("domain-probe");
    fs::create_dir_all(&probe)?;
    fs::write(
        probe.join("probe.dl"),
        format!(".decl w(x: unsigned)\nw({}).\n.output w\n", u64::MAX),
    )?;
    let mut command = Command::new(&config.souffle);
    command.current_dir(&probe).args(["-D", "."]).arg("probe.dl");
    let process = match run_command(&mut command, timeout) {
        Ok(process) => process,
        Err(error) => return Ok(Probe::Failed(format!("{error:#}"))),
    };
    write_json(&probe.join("process.json"), &process)?;
    if process.status == ProcessStatus::Timeout {
        return Ok(Probe::Timeout(process));
    }
    if process.status != ProcessStatus::Success {
        return Ok(Probe::Domain(false));
    }
    let text = fs::read_to_string(probe.join("w.csv")).unwrap_or_default();
    Ok(Probe::Domain(text.lines().any(|line| {
        line.split('\t')
            .next()
            .is_some_and(|field| field.trim() == u64::MAX.to_string())
    })))
}

/// Read the C++ compiler that the compiled mode uses from a verbose build.
///
/// The engine compiles the choice in at build time, so the command line is the only record of it.
fn cxx_probe(config: &RunConfig, directory: &Path, timeout: Duration) -> Option<String> {
    let probe = directory.join("cxx-probe");
    fs::create_dir_all(&probe).ok()?;
    fs::write(probe.join("probe.dl"), ".decl w(x: unsigned)\nw(1).\n.output w\n").ok()?;
    let mut command = Command::new(&config.souffle);
    command
        .current_dir(&probe)
        .args(["-o", "probe-program", "--verbose"])
        .arg("probe.dl");
    let process = run_command(&mut command, timeout).ok()?;
    write_json(&probe.join("process.json"), &process).ok()?;
    fs::remove_file(probe.join("probe-program")).ok();
    process
        .stderr
        .lines()
        .find_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix('"')?;
            Some(rest.split('"').next()?.to_owned())
        })
}

/// Run the Datalog lane over one case.
pub(super) fn run(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    expected: &[u64],
) -> Result<Vec<Observation>> {
    case.validate()?;
    ensure!(
        expected == case.expected(),
        "Datalog expected values differ from the model"
    );
    let seed_directory = work.join("datalog").join(format!("{:016x}", case.seed));
    fs::create_dir_all(&seed_directory)?;
    let mut attempt = 0_u64;
    let directory = loop {
        let path = seed_directory.join(format!("attempt-{attempt}"));
        match fs::create_dir(&path) {
            Ok(()) => break fs::canonicalize(path)?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => attempt += 1,
            Err(error) => return Err(error.into()),
        }
    };
    let timeout = Duration::from_millis(config.timeout_ms);
    let program = emitter::source(case);
    fs::write(directory.join(emitter::PROGRAM_FILE), &program)?;
    write_json(
        &directory.join("source-identities.json"),
        &serde_json::json!({
            emitter::PROGRAM_FILE: compiler_lab::validation::hash_file(
                &directory.join(emitter::PROGRAM_FILE)
            )?,
        }),
    )?;
    write_json(&directory.join("case.json"), case)?;
    write_json(&directory.join("expected.json"), &expected)?;
    let cxx = cxx_probe(config, &directory, timeout);
    let souffle = compiler_lab::source_backend::tool_identity(
        &config.souffle,
        &["--version"],
        timeout,
    );
    let domain_width = souffle["version"]["stdout"]
        .as_str()
        .and_then(|text| text.lines().find_map(|line| line.trim().strip_prefix("Word size: ")))
        .map(str::to_owned);
    let tools = serde_json::json!({
        "souffle": souffle,
        "souffle-domain": domain_width,
        "souffle-cxx": cxx.as_deref().map(|program| {
            compiler_lab::source_backend::tool_identity(program, &["--version"], timeout)
        }),
        "souffle-cxx-command": cxx,
    });
    write_json(&directory.join("tools.json"), &tools)?;

    let mut observations = Vec::new();
    let probe = domain_probe(config, &directory, timeout)?;
    let stopped = match probe {
        Probe::Timeout(process) => Some((
            Outcome::Timeout,
            "The domain probe did not answer before the deadline.",
            Some(process),
        )),
        Probe::Failed(text) => Some((
            Outcome::Unavailable,
            "The Souffle engine did not start.",
            Some(ProcessOutput {
                status: ProcessStatus::Failure,
                exit_code: None,
                stdout: String::new(),
                stderr: text,
                elapsed_ms: 0,
            }),
        )),
        Probe::Domain(false) => Some((
            Outcome::Unavailable,
            "The Souffle engine does not hold a 64-bit unsigned word. The stock build keeps SOUFFLE_DOMAIN_64BIT off.",
            None,
        )),
        Probe::Domain(true) => None,
    };
    if let Some((outcome, note, process)) = stopped {
        for backend in ["datalog-souffle-interpreter", "datalog-souffle-compiled"] {
            observations.push(Observation {
                backend: backend.to_owned(),
                phase: "domain".to_owned(),
                outcome,
                values: None,
                note: note.to_owned(),
                process: process.clone(),
                compile_process: None,
                rust_run: None,
            });
        }
        return Ok(observations);
    }

    let interpreter_output = directory.join("interpreter-out");
    fs::create_dir_all(&interpreter_output)?;
    let mut interpreter = Command::new(&config.souffle);
    interpreter
        .current_dir(&directory)
        .args(["-D", "interpreter-out"])
        .arg(emitter::PROGRAM_FILE);
    let mut observation = stage(
        "datalog-souffle-interpreter",
        "execute",
        &mut interpreter,
        &directory,
        timeout,
    )?;
    if observation.outcome == Outcome::Pass {
        match read_result(&interpreter_output, case.inputs.len(), case.output_stride()) {
            Ok(values) => observation.values = Some(values),
            Err(error) => {
                observation.outcome = Outcome::InvalidOutput;
                observation.note.push_str(&format!("\n{error:#}"));
            }
        }
    }
    compare(
        &mut observation,
        expected,
        true,
        case.output_stride(),
    );
    observations.push(observation);

    let compiled_output = directory.join("compiled-out");
    fs::create_dir_all(&compiled_output)?;
    let mut synthesize = Command::new(&config.souffle);
    synthesize
        .current_dir(&directory)
        .args(["-o", "program"])
        .arg(emitter::PROGRAM_FILE);
    let mut observation = stage(
        "datalog-souffle-compiled",
        "synthesize",
        &mut synthesize,
        &directory,
        timeout,
    )?;
    if observation.outcome == Outcome::Pass {
        let mut execute = Command::new(directory.join("program"));
        execute.current_dir(&directory).args(["-D", "compiled-out"]);
        let mut executed = stage(
            "datalog-souffle-compiled",
            "execute",
            &mut execute,
            &directory,
            timeout,
        )?;
        executed.compile_process = observation.compile_process.take();
        executed.note.push_str(&format!(
            "\n{}\n{}",
            observation.note,
            "The compiled mode runs Souffle's synthesized C++ build."
        ));
        if executed.outcome == Outcome::Pass {
            match read_result(&compiled_output, case.inputs.len(), case.output_stride()) {
                Ok(values) => executed.values = Some(values),
                Err(error) => {
                    executed.outcome = Outcome::InvalidOutput;
                    executed.note.push_str(&format!("\n{error:#}"));
                }
            }
        }
        observation = executed;
    }
    compare(
        &mut observation,
        expected,
        true,
        case.output_stride(),
    );
    observations.push(observation);
    Ok(observations)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_rejects_missing_extra_and_duplicate_tuples() {
        let directory = tempfile::tempdir().unwrap();
        let write = |text: &str| {
            fs::write(directory.path().join("result.csv"), text).unwrap();
            read_result(directory.path(), 2, 1)
        };
        assert_eq!(write("0\t0\t7\n1\t0\t9\n").unwrap(), vec![7, 9]);
        assert!(write("0\t0\t7\n").is_err());
        assert!(write("0\t0\t7\n1\t0\t9\n2\t0\t1\n").is_err());
        assert!(write("0\t0\t7\n0\t0\t7\n1\t0\t9\n").is_err());
        assert!(write("0\t0\n1\t0\t9\n").is_err());
    }
}
