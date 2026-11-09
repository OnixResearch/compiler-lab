use super::*;

fn stage(backend: &str, phase: &str, command: &mut Command, timeout: Duration) -> Observation {
    let note = format!("Command: {command:?}");
    match run_command(command, timeout) {
        Ok(process) => Observation {
            backend: backend.to_owned(),
            phase: phase.to_owned(),
            outcome: process_outcome(&process, true),
            values: None,
            note,
            process: Some(process),
            compile_process: None,
            rust_run: None,
        },
        Err(error) => error_observation(backend, error),
    }
}

fn generated_file(observation: &mut Observation, path: &Path) -> Option<String> {
    if observation.outcome != Outcome::Pass {
        return None;
    }
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && metadata.len() > 0 => {
            match compiler_lab::validation::hash_file(path) {
                Ok(hash) => {
                    observation.note.push_str(&format!(
                        "\nGenerated artifact: {}\nArtifact BLAKE3: {hash}",
                        path.display()
                    ));
                    return Some(hash);
                }
                Err(error) => {
                    observation.outcome = Outcome::HarnessError;
                    observation.note.push_str(&format!("\n{error:#}"));
                }
            }
        }
        _ => {
            observation.phase = "artifact".to_owned();
            observation.outcome = Outcome::CompilerFailure;
            observation
                .note
                .push_str("\nThe frontend did not produce the required current artifact.");
        }
    }
    None
}

fn native(
    backend: &str,
    directory: &Path,
    binary: &Path,
    compile: &mut Command,
    input_count: usize,
    timeout: Duration,
) -> Result<Observation> {
    invalidate_artifact(binary)?;
    compile.current_dir(directory);
    let mut observation = stage(backend, "compile", compile, timeout);
    if observation.outcome != Outcome::Pass {
        return Ok(observation);
    }
    if !executable_artifact(binary) {
        observation.phase = "artifact".to_owned();
        observation.outcome = Outcome::CompilerFailure;
        observation
            .note
            .push_str("\nThe compiler did not produce the required current executable.");
        return Ok(observation);
    }
    let mut execute = Command::new(binary);
    execute.current_dir(directory).env("BENDRTS", "");
    observation
        .note
        .push_str(&format!("\nExecution command: {execute:?}"));
    let process = match run_command(&mut execute, timeout) {
        Ok(process) => process,
        Err(error) => {
            let mut failure = error_observation(backend, error);
            failure.note = format!("{}\n{}", observation.note, failure.note);
            failure.compile_process = observation.process;
            return Ok(failure);
        }
    };
    observation.phase = "execute".to_owned();
    observation.outcome = process_outcome(&process, false);
    if observation.outcome == Outcome::Pass {
        match parse_values(&process.stdout, input_count) {
            Ok(values) => observation.values = Some(values),
            Err(error) => {
                observation.outcome = Outcome::InvalidOutput;
                observation.note.push_str(&format!("\n{error:#}"));
            }
        }
    }
    observation.compile_process = observation.process.take();
    observation.process = Some(process);
    Ok(observation)
}

pub(super) fn run_bend(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    expected: &[u64],
) -> Result<Vec<Observation>> {
    let directory = work.join("bend").join(format!("{:016x}", case.seed));
    fs::create_dir_all(&directory)?;
    let source = directory.join("case.bend");
    let generated = directory.join("case.bend.c");
    fs::write(&source, case.to_bend())?;
    invalidate_artifact(&generated)?;
    let source_hash = compiler_lab::validation::hash_file(&source)?;
    let timeout = Duration::from_millis(config.timeout_ms);
    let mut check = Command::new(&config.bend_compiler);
    check
        .arg(&source)
        .arg("--check-only")
        .current_dir(&directory);
    let checked = stage("bend-typecheck", "verify", &mut check, timeout);
    let passed = checked.outcome == Outcome::Pass;
    let mut observations = vec![checked];
    if !passed {
        return Ok(observations);
    }
    let mut extract = Command::new(&config.bend_compiler);
    extract
        .arg(&source)
        .arg("-o")
        .arg(&generated)
        .current_dir(&directory);
    let mut extracted = stage("bend-extract-c", "extract", &mut extract, timeout);
    extracted.note.push_str(&format!("\nBend source BLAKE3: {source_hash}\nTarget: CPU through generated C. Type checking is not runtime evidence."));
    let generated_hash = generated_file(&mut extracted, &generated);
    observations.push(extracted);
    let Some(generated_hash) = generated_hash else {
        return Ok(observations);
    };
    for optimization in [0, 2] {
        let backend = format!("bend-native-c-O{optimization}");
        let binary = directory.join(format!("program-O{optimization}"));
        let mut compile = Command::new(&config.c_compiler);
        compile
            .arg("-std=c11")
            .arg(format!("-O{optimization}"))
            .arg(&generated)
            .args(["-lpthread", "-lm", "-o"])
            .arg(&binary);
        let mut observed = native(
            &backend,
            &directory,
            &binary,
            &mut compile,
            case.output_word_count(),
            timeout,
        )?;
        observed.note.push_str(&format!(
            "\nBend source BLAKE3: {source_hash}\nGenerated C BLAKE3: {generated_hash}"
        ));
        if optimization == 0 {
            compare(&mut observed, expected, true, case.output_stride());
        } else {
            let baseline = observations
                .last()
                .and_then(|item| item.values.as_deref())
                .context("The Bend baseline values are absent")?;
            compare(&mut observed, baseline, false, case.output_stride());
        }
        let passed = observed.outcome == Outcome::Pass;
        observations.push(observed);
        if !passed {
            break;
        }
    }
    Ok(observations)
}

fn ocaml_command(
    mut command: Command,
    compiler: &Path,
    optimized: bool,
    package: &str,
    sources: &[&Path],
    binary: &Path,
) -> Command {
    command
        .env(
            "OCAMLFIND_COMMANDS",
            format!("ocamlopt={}", compiler.display()),
        )
        .args(["ocamlopt", "-package", package, "-linkpkg"])
        .arg(if optimized { "-O3" } else { "-Oclassic" })
        .args(sources)
        .arg("-o")
        .arg(binary);
    command
}

pub(super) fn run_rocq(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    expected: &[u64],
) -> Result<Vec<Observation>> {
    let directory = work.join("rocq").join(format!("{:016x}", case.seed));
    fs::create_dir_all(&directory)?;
    let source = directory.join("case.v");
    let checked_object = directory.join("case.vo");
    let generated = directory.join("CaseRocq.ml");
    let interface = directory.join("CaseRocq.mli");
    let extract_source = directory.join("Extract.v");
    let driver = directory.join("DriverRocq.ml");
    fs::write(&source, case.to_rocq())?;
    fs::write(&extract_source, compiler_lab::rocq::extraction())?;
    fs::write(&driver, compiler_lab::rocq::driver(case))?;
    for path in [&checked_object, &generated, &interface] {
        invalidate_artifact(path)?;
    }
    let source_hash = compiler_lab::validation::hash_file(&source)?;
    let timeout = Duration::from_millis(config.timeout_ms);
    let mut check = Command::new(&config.rocq_compiler);
    check.arg("-q").arg(&source).current_dir(&directory);
    let mut checked = stage("rocq-check", "verify", &mut check, timeout);
    let checked_hash = generated_file(&mut checked, &checked_object);
    let mut observations = vec![checked];
    if checked_hash.is_none() {
        return Ok(observations);
    }
    let mut extract = Command::new(&config.rocq_compiler);
    extract
        .arg("-q")
        .arg(&extract_source)
        .current_dir(&directory);
    let mut extracted = stage("rocq-extract-ocaml", "extract", &mut extract, timeout);
    extracted.note.push_str(&format!("\nRocq source BLAKE3: {source_hash}\nTarget: OCaml with Zarith. Kernel checking is not runtime evidence."));
    let generated_hash = generated_file(&mut extracted, &generated);
    observations.push(extracted);
    let Some(generated_hash) = generated_hash else {
        return Ok(observations);
    };
    let compiler = match compiler_lab::validation::find_tool(&config.ocaml_compiler) {
        Ok(compiler) => compiler,
        Err(error) => {
            observations.push(error_observation("rocq-native-ocaml", error));
            return Ok(observations);
        }
    };
    for optimized in [false, true] {
        let mode = if optimized { "O3" } else { "classic" };
        let backend = format!("rocq-native-ocaml-{mode}");
        let binary = directory.join(format!("program-{mode}"));
        let mut compile = ocaml_command(
            Command::new(&config.ocamlfind),
            &compiler,
            optimized,
            "zarith",
            &[&interface, &generated, &driver],
            &binary,
        );
        let mut observed = native(
            &backend,
            &directory,
            &binary,
            &mut compile,
            case.output_word_count(),
            timeout,
        )?;
        observed.note.push_str(&format!(
            "\nRocq source BLAKE3: {source_hash}\nExtracted OCaml BLAKE3: {generated_hash}"
        ));
        if !optimized {
            compare(&mut observed, expected, true, case.output_stride());
        } else {
            let baseline = observations
                .last()
                .and_then(|item| item.values.as_deref())
                .context("The Rocq baseline values are absent")?;
            compare(&mut observed, baseline, false, case.output_stride());
        }
        let passed = observed.outcome == Outcome::Pass;
        observations.push(observed);
        if !passed {
            break;
        }
    }
    Ok(observations)
}

pub(super) fn run_fstar(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    expected: &[u64],
) -> Result<Vec<Observation>> {
    let directory = work.join("fstar").join(format!("{:016x}", case.seed));
    fs::create_dir_all(&directory)?;
    let source = directory.join("case.fst");
    let checked_object = directory.join("case.fst.checked");
    let generated = directory.join("Case.ml");
    let driver = directory.join("DriverFstar.ml");
    fs::write(&source, case.to_fstar())?;
    fs::write(&driver, compiler_lab::fstar::driver(case))?;
    for path in [&checked_object, &generated] {
        invalidate_artifact(path)?;
    }
    let source_hash = compiler_lab::validation::hash_file(&source)?;
    let timeout = Duration::from_millis(config.timeout_ms);
    let frontend = match compiler_lab::validation::find_tool(&config.fstar_compiler) {
        Ok(program) => program,
        Err(error) => return Ok(vec![error_observation("fstar-check", error)]),
    };
    let mut check = Command::new(&frontend);
    check
        .args(["--cache_checked_modules", "--cache_dir"])
        .arg(&directory)
        .args(["--force", "--report_assumes", "error"])
        .arg(&source)
        .current_dir(&directory);
    let mut checked = stage("fstar-check", "verify", &mut check, timeout);
    let checked_hash = generated_file(&mut checked, &checked_object);
    let mut observations = vec![checked];
    if checked_hash.is_none() {
        return Ok(observations);
    }
    let mut extract = Command::new(&frontend);
    extract
        .args(["--cache_checked_modules", "--cache_dir"])
        .arg(&directory)
        .args([
            "--report_assumes",
            "error",
            "--codegen",
            "OCaml",
            "--extract",
            "Case",
            "--odir",
        ])
        .arg(&directory)
        .arg(&source)
        .current_dir(&directory);
    let mut extracted = stage("fstar-extract-ocaml", "extract", &mut extract, timeout);
    extracted.note.push_str(&format!("\nF* source BLAKE3: {source_hash}\nTarget: OCaml with fstar.lib. Source verification is not runtime evidence."));
    let generated_hash = generated_file(&mut extracted, &generated);
    observations.push(extracted);
    let Some(generated_hash) = generated_hash else {
        return Ok(observations);
    };
    let compiler = match compiler_lab::validation::find_tool(&config.ocaml_compiler) {
        Ok(compiler) => compiler,
        Err(error) => {
            observations.push(error_observation("fstar-native-ocaml", error));
            return Ok(observations);
        }
    };
    let package_tool = match compiler_lab::validation::find_tool(&config.ocamlfind) {
        Ok(program) => program,
        Err(error) => {
            observations.push(error_observation("fstar-native-ocaml", error));
            return Ok(observations);
        }
    };
    for optimized in [false, true] {
        let mode = if optimized { "O3" } else { "classic" };
        let backend = format!("fstar-native-ocaml-{mode}");
        let binary = directory.join(format!("program-{mode}"));
        let mut prefix = Command::new(&frontend);
        prefix.arg("--ocamlenv").arg(&package_tool);
        let mut compile = ocaml_command(
            prefix,
            &compiler,
            optimized,
            "fstar.lib",
            &[&generated, &driver],
            &binary,
        );
        let mut observed = native(
            &backend,
            &directory,
            &binary,
            &mut compile,
            case.output_word_count(),
            timeout,
        )?;
        observed.note.push_str(&format!(
            "\nF* source BLAKE3: {source_hash}\nExtracted OCaml BLAKE3: {generated_hash}"
        ));
        if !optimized {
            compare(&mut observed, expected, true, case.output_stride());
        } else {
            let baseline = observations
                .last()
                .and_then(|item| item.values.as_deref())
                .context("The F* baseline values are absent")?;
            compare(&mut observed, baseline, false, case.output_stride());
        }
        let passed = observed.outcome == Outcome::Pass;
        observations.push(observed);
        if !passed {
            break;
        }
    }
    Ok(observations)
}

pub(super) fn preserve(work: &Path, bundle: &Path, case: &Case) -> Result<()> {
    let seed = format!("{:016x}", case.seed);
    for (language, names) in [
        ("bend", &["case.bend.c"][..]),
        (
            "rocq",
            &[
                "case.vo",
                "CaseRocq.ml",
                "CaseRocq.mli",
                "Extract.v",
                "DriverRocq.ml",
            ][..],
        ),
        (
            "fstar",
            &["case.fst.checked", "Case.ml", "DriverFstar.ml"][..],
        ),
    ] {
        let directory = work.join(language).join(&seed);
        for name in names {
            let path = directory.join(name);
            if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
                fs::copy(path, bundle.join(name))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn extraction_lanes_reject_malformed_native_output() {
        use crate::lab::tests::{c_fixture, wrapper};

        for (lane, check, extract, native, setting) in [
            (
                Lane::Rocq,
                "rocq-check",
                "rocq-extract-ocaml",
                "rocq-native-ocaml-classic",
                "ocaml_compiler",
            ),
            (
                Lane::Fstar,
                "fstar-check",
                "fstar-extract-ocaml",
                "fstar-native-ocaml-classic",
                "ocaml_compiler",
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            let compiler = wrapper(
                root.path(),
                r#"output=
previous=
for argument in "$@"; do
    if [ "$previous" = "-o" ]; then output="$argument"; fi
    previous="$argument"
done
printf '#include <stdio.h>\nint main(void) { fputs("not a number", stdout); return 0; }\n' > "${output%/*}/bad.c"
exec cc -std=c11 "${output%/*}/bad.c" -o "$output""#,
            );
            assert_eq!(setting, "ocaml_compiler");
            let config = RunConfig {
                lane,
                ocaml_compiler: compiler,
                timeout_ms: 120_000,
                ..RunConfig::default()
            };
            let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
            let outcomes = report
                .observations
                .iter()
                .map(|observation| (observation.backend.as_str(), observation.outcome))
                .collect::<Vec<_>>();
            assert_eq!(
                outcomes,
                [
                    (check, Outcome::Pass),
                    (extract, Outcome::Pass),
                    (native, Outcome::InvalidOutput)
                ]
            );
            assert!(report.observations[2].values.is_none());
            assert_eq!(report.observations[2].phase, "execute");
        }
    }

    #[test]
    #[cfg(unix)]
    fn bend_malformed_generated_output_never_matches_the_model() {
        use crate::lab::tests::{c_fixture, wrapper};

        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(
            root.path(),
            r#"generated=
previous=
for argument in "$@"; do
    if [ "$previous" = "-o" ]; then generated="$argument"; fi
    previous="$argument"
done
if [ -z "$generated" ]; then exit 0; fi
printf '#include <stdio.h>\nint main(void) { fputs("not a number", stdout); return 0; }\n' > "$generated"
exit 0"#,
        );
        let config = RunConfig {
            lane: Lane::Bend,
            bend_compiler: compiler,
            timeout_ms: 120_000,
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        let outcomes = report
            .observations
            .iter()
            .map(|observation| (observation.backend.as_str(), observation.outcome))
            .collect::<Vec<_>>();
        assert_eq!(
            outcomes,
            [
                ("bend-typecheck", Outcome::Pass),
                ("bend-extract-c", Outcome::Pass),
                ("bend-native-c-O0", Outcome::InvalidOutput)
            ]
        );
        assert!(report.observations[2].values.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn extraction_frontend_timeouts_keep_phase_and_tool_identity() {
        use crate::lab::tests::{assert_failed_process, c_fixture, wrapper};

        for (lane, backend) in [
            (Lane::Bend, "bend-typecheck"),
            (Lane::Rocq, "rocq-check"),
            (Lane::Fstar, "fstar-check"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let compiler = wrapper(
                root.path(),
                "printf 'selected tool control\\n' >&2\nexec sleep 60",
            );
            let mut config = RunConfig {
                lane,
                timeout_ms: 5_000,
                ..RunConfig::default()
            };
            match lane {
                Lane::Bend => config.bend_compiler = compiler.clone(),
                Lane::Rocq => config.rocq_compiler = compiler.clone(),
                Lane::Fstar => config.fstar_compiler = compiler.clone(),
                _ => unreachable!(),
            }
            let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
            assert_eq!(report.observations.len(), 1);
            let observation = &report.observations[0];
            assert_failed_process(
                observation,
                backend,
                "verify",
                Outcome::Timeout,
                ProcessStatus::Timeout,
            );
            assert!(observation.note.contains(&compiler));
            assert!(observation.compile_process.is_none());
        }
    }

    #[test]
    fn native_extraction_failures_keep_their_phase_and_reject_values() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("control.c");
        let binary = directory.path().join("program");
        for (body, outcome, phase) in [
            (
                "int main(void) { invalid C; }",
                Outcome::CompilerFailure,
                "compile",
            ),
            (
                "#include <stdio.h>\nint main(void) { puts(\"invalid\"); }",
                Outcome::InvalidOutput,
                "execute",
            ),
            (
                "#include <stdio.h>\nint main(void) { puts(\"1\\n2\"); }",
                Outcome::InvalidOutput,
                "execute",
            ),
            (
                "int main(void) { return 3; }",
                Outcome::ExecutionFailure,
                "execute",
            ),
            (
                "int main(void) { for (;;) {} }",
                Outcome::Timeout,
                "execute",
            ),
        ] {
            fs::write(&source, body).unwrap();
            let mut compile = Command::new("cc");
            compile.arg(&source).arg("-o").arg(&binary);
            let observation = native(
                "control",
                directory.path(),
                &binary,
                &mut compile,
                1,
                Duration::from_secs(10),
            )
            .unwrap();
            assert_eq!(observation.outcome, outcome, "{}", observation.note);
            assert_eq!(observation.phase, phase);
            assert!(observation.values.is_none());
            assert_eq!(observation.backend, "control");
            let process = observation.process.as_ref().unwrap();
            let expected_status = match outcome {
                Outcome::CompilerFailure | Outcome::ExecutionFailure => ProcessStatus::Failure,
                Outcome::Timeout => ProcessStatus::Timeout,
                _ => ProcessStatus::Success,
            };
            assert_eq!(process.status, expected_status);
            assert!(observation.note.contains("cc"));
            if phase == "compile" {
                assert!(observation.compile_process.is_none());
                assert!(!process.stderr.is_empty());
            } else {
                assert_eq!(
                    observation.compile_process.as_ref().unwrap().status,
                    ProcessStatus::Success
                );
                assert!(observation.note.contains(binary.to_str().unwrap()));
            }
        }
    }
}
