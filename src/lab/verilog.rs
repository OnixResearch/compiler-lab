//! Verilog differential lane: one module, one testbench, three simulator backends.
//!
//! Icarus Verilog interprets the emitted source. Verilator translates it to C++ at two model optimization levels.
//! Every backend compares each printed word with `Case::expected()`.
//! A missing tool reports `unavailable`, and no backend substitutes another simulator.

use super::*;
use compiler_lab::verilog as emitter;

/// Run the Verilog lane over one case.
pub(super) fn run(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    expected: &[u64],
) -> Result<Vec<Observation>> {
    run_retained(case, config, work, expected, None)
}

/// Run the three simulators over one retained candidate module.
///
/// The testbench is fresh for the current witness case, so the candidate
/// bytes stay unchanged while the stimuli shrink.
pub(super) fn run_retained(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    expected: &[u64],
    retained: Option<&str>,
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
    let module = match retained {
        Some(text) => Cow::Borrowed(text),
        None => Cow::Owned(emitter::module(case)),
    };
    let testbench = emitter::testbench(case);
    lane_records(
        &directory,
        case,
        expected,
        &[
            (emitter::MODULE_FILE, &module),
            (emitter::TESTBENCH_FILE, &testbench),
        ],
    )?;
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
                note: "Icarus elaborated the emitted module and testbench.".to_owned(),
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
        let mut executed = stage(
            "verilog-icarus",
            "execute",
            &mut execute,
            &directory,
            timeout,
        )?;
        executed.compile_process = icarus.compile_process.take();
        executed.note.push_str(&format!(
            "\n{}\n{}",
            icarus.note, "Icarus runs the emitted source as an event-driven interpreter."
        ));
        parse(&mut executed, word_count);
        icarus = executed;
    }
    compare(&mut icarus, expected, true, case.output_stride());
    observations.push(icarus);

    for (backend, optimization) in [
        ("verilog-verilator-O0", "-O0"),
        ("verilog-verilator-O3", "-O3"),
    ] {
        let build_directory = directory.join(format!("verilator{optimization}"));
        if build_directory.exists() {
            fs::remove_dir_all(&build_directory)?;
        }
        let mut build = Command::new(&config.verilator);
        build
            .current_dir(&directory)
            .args(["--binary", optimization, "--top-module", "testbench"])
            .arg("--Mdir")
            .arg(&build_directory)
            .args([emitter::MODULE_FILE, emitter::TESTBENCH_FILE]);
        let mut built = stage(backend, "build", &mut build, &directory, timeout)?;
        let artifact_path = build_directory.join("Vtestbench");
        artifact(&mut built, &artifact_path)?;
        let mut observation = built;
        if observation.outcome == Outcome::Pass {
            let mut execute = Command::new(&artifact_path);
            execute.current_dir(&directory).arg("+verilator+quiet");
            let mut executed = stage(backend, "execute", &mut execute, &directory, timeout)?;
            executed.compile_process = observation.compile_process.take();
            executed.note.push_str(&observation.note);
            executed.note.push_str(&format!(
                "\nVerilator translates the source to C++ and builds a native executable. \
                 Model optimization {optimization} is separate from the C++ compiler. \
                 The runtime banner is suppressed by +verilator+quiet so only case words reach the parser."
            ));
            parse(&mut executed, word_count);
            observation = executed;
        }
        compare(&mut observation, expected, true, case.output_stride());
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
                peak_group_rss_bytes: None,
                termination: compiler_lab::process::ProcessTermination::unknown(
                    compiler_lab::process::UnknownTermination::Unavailable,
                ),
                status: ProcessStatus::Success,
                exit_code: Some(0),
                stdout_utf8: Some(true),
                stderr_utf8: Some(true),
                stdout_raw: None,
                stderr_raw: None,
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

    /// Build every Verilator mode, or only O0 when `skip_o3` is true.
    #[cfg(unix)]
    #[allow(clippy::field_reassign_with_default)]
    fn fake_tools(directory: &Path, words: &str, skip_o3: bool) -> RunConfig {
        use std::os::unix::fs::PermissionsExt;

        fs::create_dir_all(directory).unwrap();
        let write = |name: &str, body: &str| {
            let path = directory.join(name);
            fs::write(&path, body).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path.to_string_lossy().into_owned()
        };
        let iverilog = write(
            "iverilog",
            "#!/bin/sh\nif [ \"$1\" = \"-V\" ]; then echo Icarus; exit 0; fi\n             printf vvp > case.vvp\n",
        );
        let vvp = write(
            "vvp",
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"-V\" ]; then echo vvp; exit 0; fi\n\
                 printf '%s\\n' {words}\n",
                words = words.replace('\n', " "),
            ),
        );
        let cxx = write("cxx", "#!/bin/sh\necho c++\n");
        let verilator = write(
            "verilator",
            &format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = \"--version\" ]; then echo Verilator; exit 0; fi\n\
                 optimize=\"\"\nmdir=\"\"\nnext=\"\"\n\
                 for arg in \"$@\"; do\n\
                   if [ \"$next\" = 1 ]; then mdir=\"$arg\"; next=\"\"; continue; fi\n\
                   if [ \"$arg\" = \"--Mdir\" ]; then next=1; fi\n\
                   if [ \"$arg\" = \"-O3\" ]; then optimize=1; fi\n\
                 done\n\
                 if [ \"$optimize\" = {skip_o3} ]; then exit 0; fi\n\
                 mkdir -p \"$mdir\"\n\
                 printf '#!/bin/sh\\nprintf \"%%s\\\\n\" {words}\\n' > \"$mdir/Vtestbench\"\n\
                 chmod +x \"$mdir/Vtestbench\"\n",
                words = words.replace('\n', " "),
                skip_o3 = if skip_o3 { 1 } else { 0 },
            ),
        );
        #[allow(clippy::field_reassign_with_default)]
        let mut config = RunConfig::default();
        config.iverilog = iverilog;
        config.vvp = vvp;
        config.cpp_compiler = cxx;
        config.verilator = verilator;
        config.timeout_ms = 30_000;
        config
    }

    /// A stale executable from another optimization mode cannot satisfy a build.
    #[cfg(unix)]
    #[test]
    fn an_optimization_build_owns_its_executable() {
        let case = compiler_lab::case::generate(7, 8);
        let expected = case.expected();
        let words = expected
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let root = std::env::temp_dir().join(format!(
            "compiler-lab-verilog-freshness-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let tools = root.join("tools");
        let config = fake_tools(&tools, &words, true);
        let outcomes = |attempt| {
            run(
                &case,
                &config,
                &root.join(format!("work-{attempt}")),
                &expected,
            )
            .unwrap()
            .into_iter()
            .map(|observation| (observation.backend, observation.outcome, observation.phase))
            .collect::<Vec<_>>()
        };
        for attempt in 0..2 {
            let observed = outcomes(attempt);
            assert_eq!(observed[0].1, Outcome::Pass, "Icarus: {observed:?}");
            assert_eq!(
                observed[1],
                (
                    "verilog-verilator-O0".to_owned(),
                    Outcome::Pass,
                    "execute".to_owned()
                ),
                "{observed:?}"
            );
            assert_eq!(
                observed[2],
                (
                    "verilog-verilator-O3".to_owned(),
                    Outcome::CompilerFailure,
                    "artifact".to_owned()
                ),
                "A zero-exit build without its own executable cannot pass: {observed:?}"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    /// Identical executable bytes from two modes both belong to their own builds.
    #[cfg(unix)]
    #[test]
    fn identical_executable_bytes_stay_accepted_per_mode() {
        let case = compiler_lab::case::generate(11, 8);
        let expected = case.expected();
        let words = expected
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let root = std::env::temp_dir().join(format!(
            "compiler-lab-verilog-identical-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let tools = root.join("tools");
        let config = fake_tools(&tools, &words, false);
        let observed = run(&case, &config, &root.join("work"), &expected).unwrap();
        let modes: Vec<(&str, Outcome, &str)> = observed
            .iter()
            .map(|item| (item.backend.as_str(), item.outcome, item.phase.as_str()))
            .collect();
        assert_eq!(modes[0], ("verilog-icarus", Outcome::Pass, "execute"));
        assert_eq!(modes[1], ("verilog-verilator-O0", Outcome::Pass, "execute"));
        assert_eq!(modes[2], ("verilog-verilator-O3", Outcome::Pass, "execute"));
        fs::remove_dir_all(root).unwrap();
    }
}
