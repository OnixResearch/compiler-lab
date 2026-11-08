//! Prolog differential lane: four engine modes over one generated program.
//!
//! The engines share no implementation, so agreement is independent evidence.
//! Scryer prints singleton-variable warnings on stdout, so this lane drops comment lines.
//! Every engine prints one decimal word per line, and the model stays the oracle.

use super::*;
use compiler_lab::prolog as emitter;

fn read_values(stdout: &str, expected_len: usize) -> Result<Vec<u64>> {
    let text: String = stdout
        .lines()
        .filter(|line| !line.trim_start().starts_with('%'))
        .collect::<Vec<_>>()
        .join("\n");
    compiler_lab::source_backend::parse_values(&text, expected_len)
}

fn stage(
    backend: &str,
    command: &mut Command,
    directory: &Path,
    timeout: Duration,
) -> Result<Observation> {
    let note = format!("Command: {command:?}");
    let observation = match run_command(command, timeout) {
        Ok(process) => Observation {
            backend: backend.to_owned(),
            phase: "execute".to_owned(),
            outcome: process_outcome(&process, false),
            values: None,
            note,
            process: Some(process),
            compile_process: None,
            rust_run: None,
        },
        Err(error) => error_observation(backend, error),
    };
    write_json(
        &directory.join(format!("{backend}-execute.json")),
        &observation,
    )?;
    Ok(observation)
}

/// Run the Prolog lane over one case.
pub(super) fn run(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    expected: &[u64],
) -> Result<Vec<Observation>> {
    case.validate()?;
    ensure!(
        expected == case.expected(),
        "Prolog expected values differ from the model"
    );
    let seed_directory = work.join("prolog").join(format!("{:016x}", case.seed));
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
    let tools = serde_json::json!({
        "prolog-swi": compiler_lab::source_backend::tool_identity(
            &config.swipl,
            &["--version"],
            timeout,
        ),
        "prolog-scryer": compiler_lab::source_backend::tool_identity(
            &config.scryer,
            &["--version"],
            timeout,
        ),
        "prolog-trealla": compiler_lab::source_backend::tool_identity(
            &config.tpl,
            &["--version"],
            timeout,
        ),
    });
    write_json(&directory.join("tools.json"), &tools)?;

    let mut observations = Vec::new();
    for (backend, program, arguments) in [
        (
            "prolog-swi",
            &config.swipl,
            vec![
                "-q".to_owned(),
                "-g".to_owned(),
                "main".to_owned(),
                "-t".to_owned(),
                "halt".to_owned(),
                emitter::PROGRAM_FILE.to_owned(),
            ],
        ),
        (
            "prolog-swi-O",
            &config.swipl,
            vec![
                "-q".to_owned(),
                "-O".to_owned(),
                "-g".to_owned(),
                "main".to_owned(),
                "-t".to_owned(),
                "halt".to_owned(),
                emitter::PROGRAM_FILE.to_owned(),
            ],
        ),
        (
            "prolog-scryer",
            &config.scryer,
            vec![
                "-f".to_owned(),
                "-g".to_owned(),
                "main,halt".to_owned(),
                emitter::PROGRAM_FILE.to_owned(),
            ],
        ),
        (
            "prolog-trealla",
            &config.tpl,
            vec![
                "-q".to_owned(),
                "-g".to_owned(),
                "main".to_owned(),
                emitter::PROGRAM_FILE.to_owned(),
            ],
        ),
    ] {
        let mut command = Command::new(program);
        command.current_dir(&directory).args(&arguments);
        let mut observation = stage(backend, &mut command, &directory, timeout)?;
        if observation.outcome == Outcome::Pass {
            let stdout = observation
                .process
                .as_ref()
                .map(|process| process.stdout.clone())
                .unwrap_or_default();
            match read_values(&stdout, expected.len()) {
                Ok(values) => observation.values = Some(values),
                Err(error) => {
                    observation.outcome = Outcome::InvalidOutput;
                    observation.note.push_str(&format!("\n{error:#}"));
                }
            }
        }
        compare(&mut observation, expected, true, case.output_stride());
        observations.push(observation);
    }
    Ok(observations)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_drops_engine_comment_lines() {
        let text = "% Warning: singleton variables I\n7\n9\n";
        assert_eq!(read_values(text, 2).unwrap(), vec![7, 9]);
        assert!(read_values(text, 3).is_err());
        assert!(read_values("7\nnot a word\n", 2).is_err());
    }
}
