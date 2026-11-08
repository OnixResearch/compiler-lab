//! CHICKEN Scheme differential lane: one program, three paths, one fault control.
//!
//! `csi` interprets the source. `csc -O0` and `csc -O3` translate it to C and then to a native binary.
//! An opt-in `-fixnum-arithmetic` build is a deliberate fault control and reports against its own backend.
//! Every backend compares each printed word with `Case::expected()`.

use super::*;
use compiler_lab::chicken as emitter;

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

/// Read printed words as signed 64-bit decimals.
///
/// The `-fixnum-arithmetic` control wraps words into negative fixnums, so its text is signed.
fn parse_signed(observation: &mut Observation, word_count: usize) {
    if observation.outcome != Outcome::Pass {
        return;
    }
    let stdout = &observation
        .process
        .as_ref()
        .expect("successful stage has process evidence")
        .stdout;
    let mut values = Vec::new();
    for line in stdout.lines() {
        let word = line.trim();
        if word.is_empty() {
            continue;
        }
        match word.parse::<i64>() {
            Ok(value) => values.push(value as u64),
            Err(error) => {
                observation.outcome = Outcome::InvalidOutput;
                observation
                    .note
                    .push_str(&format!("\n{word} is not a signed decimal: {error}"));
                return;
            }
        }
    }
    if values.len() != word_count {
        observation.outcome = Outcome::InvalidOutput;
        observation.note.push_str(&format!(
            "\nThe word count differs: expected {word_count}, observed {}",
            values.len()
        ));
        return;
    }
    observation.values = Some(values);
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

/// The C compiler command and its flags that `csc` would run for one level.
fn c_compiler_command(
    csc: &str,
    optimization: &str,
    directory: &Path,
    timeout: Duration,
) -> String {
    let mut command = Command::new(csc);
    command
        .current_dir(directory)
        .args(["-dry-run", optimization])
        .arg(emitter::PROGRAM_FILE)
        .args(["-o", "program"]);
    match run_command(&mut command, timeout) {
        Ok(process) => process
            .stdout
            .lines()
            .find(|line| line.contains(" -c "))
            .unwrap_or_default()
            .to_owned(),
        Err(error) => format!("unavailable: {error:#}"),
    }
}

/// Run the CHICKEN lane over one case.
pub(super) fn run(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    expected: &[u64],
) -> Result<Vec<Observation>> {
    case.validate()?;
    ensure!(
        expected == case.expected(),
        "Scheme expected values differ from the model"
    );
    let seed_directory = work.join("chicken").join(format!("{:016x}", case.seed));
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
    fs::write(directory.join(emitter::PROGRAM_FILE), emitter::source(case))?;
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
    let tools = serde_json::json!({
        "csc": compiler_lab::source_backend::tool_identity(&config.csc, &["-version"], timeout),
        "csi": compiler_lab::source_backend::tool_identity(&config.csi, &["-version"], timeout),
        "c-compiler-O0": c_compiler_command(&config.csc, "-O0", &directory, timeout),
        "c-compiler-O3": c_compiler_command(&config.csc, "-O3", &directory, timeout),
    });
    write_json(&directory.join("tools.json"), &tools)?;

    let mut observations = Vec::new();
    let word_count = case.output_word_count();

    let mut interpreted = Command::new(&config.csi);
    interpreted
        .current_dir(&directory)
        .args(["-s", emitter::PROGRAM_FILE]);
    let mut csi = stage(
        "chicken-csi",
        "execute",
        &mut interpreted,
        &directory,
        timeout,
    )?;
    parse(&mut csi, word_count);
    compare(&mut csi, expected, true, case.output_stride());
    observations.push(csi);

    let mut builds = vec![
        ("chicken-O0", "-O0"),
        ("chicken-O3", "-O3"),
        ("chicken-O3-fixnum", "-O3"),
    ];
    if !config.chicken_inject_fixnum_arithmetic {
        builds.pop();
    }
    for (backend, optimization) in builds {
        let mut build = Command::new(&config.csc);
        build
            .current_dir(&directory)
            .arg(optimization)
            .args(["-k", emitter::PROGRAM_FILE])
            .args(["-o", &format!("{backend}-program")]);
        if backend == "chicken-O3-fixnum" {
            build.args(["-fixnum-arithmetic"]);
        }
        let mut compiled = stage(backend, "compile", &mut build, &directory, timeout)?;
        compiled.note.push_str(&format!(
            "\nC compiler command: {}",
            c_compiler_command(&config.csc, optimization, &directory, timeout)
        ));
        let kept = directory.join(format!("{backend}-program.c"));
        if compiled.outcome == Outcome::Pass {
            match fs::symlink_metadata(&kept) {
                Ok(_) => compiled.note.push_str(&format!(
                    "\nKept C source: {}\nBLAKE3: {}",
                    kept.display(),
                    compiler_lab::validation::hash_file(&kept)?
                )),
                Err(error) => compiled
                    .note
                    .push_str(&format!("\nThe compiler kept no C source: {error}")),
            }
        }
        let binary = directory.join(format!("{backend}-program"));
        if artifact(&mut compiled, &binary)? {
            let mut execute = Command::new(&binary);
            execute.current_dir(&directory);
            let mut executed = stage(backend, "execute", &mut execute, &directory, timeout)?;
            executed.compile_process = compiled.compile_process.take();
            executed.note.push_str(&format!("\n{}", compiled.note));
            write_json(
                &directory.join(format!("{backend}-execute.json")),
                &executed,
            )?;
            compiled = executed;
        }
        if backend == "chicken-O3-fixnum" {
            parse_signed(&mut compiled, word_count);
        } else {
            parse(&mut compiled, word_count);
        }
        compare(&mut compiled, expected, true, case.output_stride());
        observations.push(compiled);
    }
    Ok(observations)
}
