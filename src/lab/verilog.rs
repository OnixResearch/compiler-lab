//! Verilog differential lane: one module, one testbench, three simulator backends.
//!
//! Icarus Verilog interprets the emitted source. Verilator translates it to C++ at two model optimization levels.
//! Every backend compares each printed word with `Case::expected()`.
//! A missing tool reports `unavailable`, and no backend substitutes another simulator.

use super::*;
use compiler_lab::verilog as emitter;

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

fn artifact(observation: &mut Observation, path: &Path) -> Result<bool> {
    if observation.outcome != Outcome::Pass {
        return Ok(false);
    }
    if !fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0) {
        observation.outcome = Outcome::CompilerFailure;
        observation.phase = "artifact".to_owned();
        observation
            .note
            .push_str("\nThe compiler did not produce the current artifact.");
        return Ok(false);
    }
    observation.note.push_str(&format!(
        "\nArtifact: {}\nBLAKE3: {}",
        path.display(),
        compiler_lab::validation::hash_file(path)?
    ));
    Ok(true)
}

fn parse(observation: &mut Observation, word_count: usize) {
    if observation.outcome != Outcome::Pass {
        return;
    }
    match parse_values(
        &observation
            .process
            .as_ref()
            .expect("successful stage has process evidence")
            .stdout,
        word_count,
    ) {
        Ok(values) => observation.values = Some(values),
        Err(error) => {
            observation.outcome = Outcome::InvalidOutput;
            observation.note.push_str(&format!("\n{error:#}"));
        }
    }
}

/// Run the Verilog lane over one case.
pub(super) fn run(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    expected: &[u64],
) -> Result<Vec<Observation>> {
    case.validate()?;
    ensure!(
        expected == case.expected(),
        "Verilog expected values differ from the model"
    );
    let seed_directory = work.join("verilog").join(format!("{:016x}", case.seed));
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
    let module = emitter::module(case);
    let testbench = emitter::testbench(case);
    fs::write(directory.join(emitter::MODULE_FILE), &module)?;
    fs::write(directory.join(emitter::TESTBENCH_FILE), &testbench)?;
    let mut source_identities = BTreeMap::new();
    for name in [emitter::MODULE_FILE, emitter::TESTBENCH_FILE] {
        source_identities.insert(
            name,
            compiler_lab::validation::hash_file(&directory.join(name))?,
        );
    }
    write_json(
        &directory.join("source-identities.json"),
        &source_identities,
    )?;
    write_json(&directory.join("case.json"), case)?;
    write_json(&directory.join("expected.json"), &expected)?;
    let tools = serde_json::json!({
        "iverilog": compiler_lab::source_backend::tool_identity(
            &config.iverilog,
            &["-V"],
            timeout,
        ),
        "vvp": compiler_lab::source_backend::tool_identity(&config.vvp, &["-V"], timeout),
        "verilator": compiler_lab::source_backend::tool_identity(
            &config.verilator,
            &["--version"],
            timeout,
        ),
        "cxx": compiler_lab::source_backend::tool_identity(
            &config.cpp_compiler,
            &["--version"],
            timeout,
        ),
    });
    write_json(&directory.join("tools.json"), &tools)?;

    let mut observations = Vec::new();
    let word_count = case.output_word_count();

    let mut icarus = match run_command(
        Command::new(&config.iverilog)
            .current_dir(&directory)
            .args(["-g2012", "-o", "case.vvp"])
            .args([emitter::MODULE_FILE, emitter::TESTBENCH_FILE]),
        timeout,
    ) {
        Ok(process) => {
            let mut observation = Observation {
                backend: "verilog-icarus".to_owned(),
                phase: "elaborate".to_owned(),
                outcome: process_outcome(&process, true),
                values: None,
                note: format!("Icarus elaborated the emitted module and testbench."),
                process: None,
                compile_process: Some(process),
                rust_run: None,
            };
            artifact(&mut observation, &directory.join("case.vvp"))?;
            observation
        }
        Err(error) => error_observation("verilog-icarus", error),
    };
    if icarus.outcome == Outcome::Pass || icarus.outcome == Outcome::Mismatch {
        let mut execute = Command::new(&config.vvp);
        execute.current_dir(&directory).arg("case.vvp");
        let mut executed = stage("verilog-icarus", "execute", &mut execute, &directory, timeout)?;
        executed.compile_process = icarus.compile_process.take();
        executed.note.push_str(&format!(
            "\n{}\n{}",
            icarus.note,
            "Icarus runs the emitted source as an event-driven interpreter."
        ));
        parse(&mut executed, word_count);
        icarus = executed;
    }
    compare(
        &mut icarus,
        expected,
        true,
        case.output_stride(),
    );
    observations.push(icarus);

    for (backend, optimization) in [
        ("verilog-verilator-O0", "-O0"),
        ("verilog-verilator-O3", "-O3"),
    ] {
        let mut build = Command::new(&config.verilator);
        build
            .current_dir(&directory)
            .args(["--binary", optimization, "--top-module", "testbench"])
            .args([emitter::MODULE_FILE, emitter::TESTBENCH_FILE]);
        let mut built = stage(backend, "build", &mut build, &directory, timeout)?;
        let artifact_path = directory.join("obj_dir").join("Vtestbench");
        artifact(&mut built, &artifact_path)?;
        let mut observation = built;
        if observation.outcome == Outcome::Pass {
            let mut execute = Command::new(&artifact_path);
            execute.current_dir(&directory).arg("+verilator+quiet");
            let mut executed = stage(backend, "execute", &mut execute, &directory, timeout)?;
            executed.compile_process = observation.compile_process.take();
            executed.note.push_str(&format!(
                "\n{}\n{}",
                observation.note,
                format!("Verilator translates the source to C++ and builds a native executable. Model optimization {optimization} is separate from the C++ compiler. The runtime banner is suppressed by +verilator+quiet so only case words reach the parser.")
            ));
            parse(&mut executed, word_count);
            observation = executed;
        }
        compare(
            &mut observation,
            expected,
            true,
            case.output_stride(),
        );
        observations.push(observation);
    }
    Ok(observations)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(stdout: &str) -> Observation {
        Observation {
            backend: "verilog-icarus".to_owned(),
            phase: "execute".to_owned(),
            outcome: Outcome::Pass,
            values: None,
            note: String::new(),
            process: Some(ProcessOutput {
                status: ProcessStatus::Success,
                exit_code: Some(0),
                stdout: stdout.to_owned(),
                stderr: String::new(),
                elapsed_ms: 0,
            }),
            compile_process: None,
            rust_run: None,
        }
    }

    #[test]
    fn malformed_output_is_rejected() {
        let mut failed = observation("12\nnot-a-word\n");
        parse(&mut failed, 2);
        assert_eq!(failed.outcome, Outcome::InvalidOutput);
        let mut short = observation("12\n");
        parse(&mut short, 2);
        assert_eq!(short.outcome, Outcome::InvalidOutput);
    }

    #[test]
    fn well_formed_words_are_parsed_before_comparison() {
        let mut parsed = observation("18446744073709551615\n0\n");
        parse(&mut parsed, 2);
        assert_eq!(parsed.outcome, Outcome::Pass);
        assert_eq!(parsed.values, Some(vec![u64::MAX, 0]));
    }
}
