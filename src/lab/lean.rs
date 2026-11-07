use super::*;
use compiler_lab::lean as emitter;

fn command(program: &str, directory: &Path, cc: &str) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(directory)
        .env("ELAN_TOOLCHAIN", emitter::TOOLCHAIN)
        .env("LEAN_CC", cc);
    command
}

fn stage(
    backend: &str,
    phase: &str,
    command: &mut Command,
    directory: &Path,
    timeout: Duration,
) -> Result<Observation> {
    let note = format!("Command: {command:?}\n{}", emitter::LIMITATION);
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

fn blocked(backend: &str, prerequisite: &Observation) -> Observation {
    Observation {
        backend: backend.to_owned(),
        phase: prerequisite.phase.clone(),
        outcome: prerequisite.outcome,
        values: None,
        note: format!(
            "Prerequisite {}: {}",
            prerequisite.backend, prerequisite.note
        ),
        process: prerequisite.process.clone(),
        compile_process: None,
        rust_run: None,
    }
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

fn compare_values(
    observation: &mut Observation,
    expected: &[u64],
    kernel: Option<&[u64]>,
    stride: usize,
) {
    if observation.outcome != Outcome::Pass {
        return;
    }
    let Some(values) = observation.values.as_ref() else {
        return;
    };
    for (index, (&observed, &expected)) in values.iter().zip(expected).enumerate() {
        if observed != expected {
            observation.outcome = Outcome::Mismatch;
            observation.note.push_str(&format!("\nStage {} input index {}, word index {} (0 is return): model expected {expected}, observed {observed}.", observation.backend, index / stride, index % stride));
        }
        if let Some(kernel) = kernel
            && observed != kernel[index]
        {
            observation.outcome = Outcome::Mismatch;
            observation.note.push_str(&format!("\nStage {} input index {}, word index {} (0 is return): kernel expected {}, observed {observed}.", observation.backend, index / stride, index % stride, kernel[index]));
        }
    }
    if kernel.is_none() {
        observation.note.push_str("\nThe kernel reference is not admitted. This stage has only a concrete model comparison.");
    }
}

fn parse(observation: &mut Observation, input_count: usize) {
    if observation.outcome != Outcome::Pass {
        return;
    }
    match parse_values(
        &observation
            .process
            .as_ref()
            .expect("successful stage has process evidence")
            .stdout,
        input_count,
    ) {
        Ok(values) => observation.values = Some(values),
        Err(error) => {
            observation.outcome = Outcome::InvalidOutput;
            observation.note.push_str(&format!("\n{error:#}"));
        }
    }
}

/// Run a separate Lean lane with ordinary kernel, interpreter, and native stages.
pub(super) fn run(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    expected: &[u64],
) -> Result<Vec<Observation>> {
    case.validate()?;
    ensure!(
        expected == case.expected(),
        "Lean expected values differ from the model"
    );
    let seed_directory = work.join("lean").join(format!("{:016x}", case.seed));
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
    let lean = &config.lean_compiler;
    let lake = &config.lake;
    let leanc = &config.leanc;
    let cc = &config.c_compiler;
    fs::write(
        directory.join("lean-toolchain"),
        format!("{}\n", emitter::TOOLCHAIN),
    )?;
    fs::write(directory.join("case.lean"), emitter::source(case))?;
    fs::write(
        directory.join("Kernel.lean"),
        emitter::theorems(case, 0..case.inputs.len()),
    )?;
    fs::write(directory.join("probe.lean"), emitter::probe(case))?;
    let mut source_identities = BTreeMap::new();
    for name in ["case.lean", "Kernel.lean", "probe.lean", "lean-toolchain"] {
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
    let mut prerequisites = Vec::new();
    for (name, tool) in [
        ("lean", lean.as_str()),
        ("lake", lake.as_str()),
        ("leanc", leanc.as_str()),
        ("cc", cc.as_str()),
    ] {
        let mut version = command(tool, &directory, cc);
        version.arg("--version");
        let mut identity = stage(name, "identity", &mut version, &directory, timeout)?;
        let pinned = emitter::TOOLCHAIN
            .rsplit(':')
            .next()
            .unwrap_or_default()
            .trim_start_matches('v');
        if name == "lean"
            && identity.outcome == Outcome::Pass
            && !identity
                .process
                .as_ref()
                .unwrap()
                .stdout
                .contains(&format!("version {pinned}"))
        {
            identity.outcome = Outcome::Unverified;
            identity.note.push_str(&format!(
                "\nUnsupported Lean version. This lane needs Lean {pinned}."
            ));
        }
        if identity.outcome == Outcome::CompilerFailure
            || identity.outcome == Outcome::ExecutionFailure
        {
            identity.outcome = Outcome::Unavailable;
            identity
                .note
                .push_str("\nThe tool identity is not available.");
        }
        prerequisites.push(identity);
    }
    let mut prefix_command = command(lean, &directory, cc);
    prefix_command.arg("--print-prefix");
    let prefix = stage(
        "lean-prefix",
        "identity",
        &mut prefix_command,
        &directory,
        timeout,
    )?;
    let libraries = prefix
        .process
        .as_ref()
        .map(|process| PathBuf::from(process.stdout.trim()).join("lib"));
    prerequisites.push(prefix);
    write_json(&directory.join("identities.json"), &prerequisites)?;
    let mut observations = Vec::new();
    let common_failure = prerequisites[..2]
        .iter()
        .find(|item| item.outcome != Outcome::Pass);
    if let Some(failure) = common_failure {
        for backend in [
            "lean-kernel",
            "lean-interp",
            "lean-native-O0",
            "lean-native-O2",
        ] {
            observations.push(blocked(backend, failure));
        }
    } else {
        let object = directory.join("Kernel.olean");
        invalidate_artifact(&object)?;
        for name in ["Kernel.olean.server", "Kernel.olean.private"] {
            invalidate_artifact(&directory.join(name))?;
        }
        let mut compile = command(lean, &directory, cc);
        compile.args(["-o", "Kernel.olean", "Kernel.lean"]);
        let mut kernel = stage(
            "lean-kernel",
            "elaborate",
            &mut compile,
            &directory,
            timeout,
        )?;
        if artifact(&mut kernel, &object)? {
            let declarations: Vec<_> = (0..case.inputs.len())
                .map(|index| format!("input_{index}"))
                .collect();
            let replay = compiler_lab::validation::lean_recheck::check_standalone(
                &directory, directory.to_str().context("Lean evidence path is not UTF-8")?,
                "Kernel", &declarations, &directory.join("recheck"), config.timeout_ms,
            ).unwrap_or_else(|error| serde_json::json!({"outcome": "harness_error", "detail": format!("{error:#}")}));
            write_json(&directory.join("kernel-replay.json"), &replay)?;
            kernel.phase = "kernel-replay".to_owned();
            kernel
                .note
                .push_str(&format!("\nReplay evidence: {replay}"));
            kernel.outcome = match replay["outcome"].as_str() {
                Some("accepted") => Outcome::Pass,
                Some("unavailable") => Outcome::Unavailable,
                Some("timeout") => Outcome::Timeout,
                Some("storage_limit") => Outcome::StorageLimit,
                Some("harness_error") => Outcome::HarnessError,
                _ => Outcome::Unverified,
            };
            if kernel.outcome == Outcome::Pass {
                kernel.values = Some(expected.to_vec());
                kernel.note.push_str("\nEach input_i theorem admits the return and every output word through ordinary kernel reduction and fresh replay.");
            }
        } else if kernel.outcome == Outcome::CompilerFailure {
            // Each input word gets its own source and ordinary reduction record.
            for index in 0..case.inputs.len() {
                for word in 0..case.output_stride() {
                    let phase = format!("input-{index}-word-{word}");
                    let filename = format!("Input{index}Word{word}.lean");
                    let expression = emitter::concrete_output(case, index);
                    let source = format!(
                        "{}\n#reduce (({expression}).getD {word} 0).toNat\n",
                        emitter::theorems(case, [index])
                    );
                    fs::write(directory.join(&filename), source)?;
                    let mut check = command(lean, &directory, cc);
                    check.arg(&filename);
                    let diagnostic = stage("lean-kernel", &phase, &mut check, &directory, timeout)?;
                    if diagnostic.outcome != Outcome::Pass {
                        let expected = expected[index * case.output_stride() + word];
                        kernel.note.push_str(&format!("\nKernel admission failed at input index {index}, word index {word} (0 is return), model expected {expected}. See lean-kernel-{phase}.json."));
                        if let Some(observed) = diagnostic.process.as_ref().and_then(|process| {
                            process
                                .stdout
                                .lines()
                                .rev()
                                .find_map(|line| line.trim().parse::<u64>().ok())
                        }) {
                            kernel.note.push_str(&format!("\nKernel input index {index}, word index {word}: model expected {expected}, observed {observed}."));
                            if observed != expected {
                                kernel.outcome = Outcome::OracleDisagreement;
                            }
                        }
                    }
                }
            }
        }
        let kernel_values = kernel.values.clone();
        observations.push(kernel);
        let mut interpret = command(lean, &directory, cc);
        interpret.args(["--run", "case.lean"]);
        let mut interpreter = stage(
            "lean-interp",
            "execute",
            &mut interpret,
            &directory,
            timeout,
        )?;
        parse(&mut interpreter, case.output_word_count());
        compare_values(
            &mut interpreter,
            expected,
            kernel_values.as_deref(),
            case.output_stride(),
        );
        observations.push(interpreter);

        let c_file = directory.join("case.c");
        invalidate_artifact(&c_file)?;
        let mut emit_c = command(lean, &directory, cc);
        emit_c.args(["-c", "case.c", "case.lean"]);
        let mut c_stage = stage("lean-c", "compile", &mut emit_c, &directory, timeout)?;
        let c_ready = artifact(&mut c_stage, &c_file)?;
        write_json(&directory.join("c-artifact.json"), &c_stage)?;
        for optimization in [0, 2] {
            let backend = format!("lean-native-O{optimization}");
            if let Some(failure) = prerequisites[2..]
                .iter()
                .find(|item| item.outcome != Outcome::Pass)
            {
                observations.push(blocked(&backend, failure));
                continue;
            }
            if !c_ready {
                observations.push(blocked(&backend, &c_stage));
                continue;
            }
            let binary = directory.join(format!("native-O{optimization}"));
            invalidate_artifact(&binary)?;
            let mut compile = command(leanc, &directory, cc);
            compile
                .arg("-v")
                .arg(format!("-O{optimization}"))
                .arg("-L")
                .arg(
                    libraries
                        .as_ref()
                        .context("The Lean library prefix is absent")?,
                )
                .arg("case.c")
                .arg("-o")
                .arg(&binary);
            let mut native = stage(&backend, "compile", &mut compile, &directory, timeout)?;
            if artifact(&mut native, &binary)? && executable_artifact(&binary) {
                let compiled = native.process.take();
                let compile_note = native.note;
                let mut execute = command(
                    binary
                        .to_str()
                        .context("Lean executable path is not UTF-8")?,
                    &directory,
                    cc,
                );
                native = stage(&backend, "execute", &mut execute, &directory, timeout)?;
                native.compile_process = compiled;
                native.note.push_str(&format!(
                    "\n{compile_note}\nC source BLAKE3: {}",
                    compiler_lab::validation::hash_file(&c_file)?
                ));
                parse(&mut native, case.output_word_count());
                compare_values(
                    &mut native,
                    expected,
                    kernel_values.as_deref(),
                    case.output_stride(),
                );
            } else if native.outcome == Outcome::Pass {
                native.outcome = Outcome::CompilerFailure;
                native
                    .note
                    .push_str("\nThe output is not an executable file.");
            }
            observations.push(native);
        }
    }
    if let Some(lasm) = std::env::var_os("COMPILER_LAB_LEAN_LASM") {
        let mut identity = Command::new(lasm);
        identity.current_dir(&directory).arg("--version");
        let mut optional = stage(
            "lean-lasm-wasm",
            "identity",
            &mut identity,
            &directory,
            timeout,
        )?;
        if optional.outcome == Outcome::Pass {
            optional.outcome = Outcome::Unverified;
            optional.note.push_str("\nUnsupported selection: Lasm uses Lean 4.35.0 and WASI preview1. The pinned Wasmtime engine has no WASI host. No Wasm execution occurred.");
        }
        observations.push(optional);
    }
    write_json(&directory.join("observations.json"), &observations)?;
    Ok(observations)
}

/// Preserve all sources, C output, command records, and kernel replay evidence.
pub(super) fn preserve(work: &Path, bundle: &Path, case: &Case) -> Result<()> {
    fn copy(source: &Path, destination: &Path) -> Result<()> {
        fs::create_dir_all(destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                copy(&entry.path(), &destination.join(entry.file_name()))?;
            } else if kind.is_file() {
                fs::copy(entry.path(), destination.join(entry.file_name()))?;
            }
        }
        Ok(())
    }
    let source = work.join("lean").join(format!("{:016x}", case.seed));
    if source.is_dir() {
        copy(&source, &bundle.join("lean"))?;
    }
    Ok(())
}
