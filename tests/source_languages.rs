use compiler_lab::{
    case::{Buffers, Case, SCHEMA},
    evaluator::{Condition, Step},
    integer::Op,
    process::{ProcessStatus, run_command},
    source_backend::Language,
};
use std::{fs, time::Duration};

fn boundary_cases() -> Vec<Case> {
    let words = [0, 1, 32, 33, 63, 64, 65, u64::MAX, 1 << 63, (1 << 63) - 1];
    let inputs: Vec<_> = words
        .iter()
        .flat_map(|&x| words.iter().map(move |&y| [x, y]))
        .collect();
    let mut steps = vec![Vec::new()];
    for op in [
        Op::Add,
        Op::Sub,
        Op::Mul,
        Op::Xor,
        Op::And,
        Op::Or,
        Op::Shl,
        Op::Shr,
        Op::SignedShr,
        Op::RotateLeft,
    ] {
        steps.push(vec![Step::Scalar {
            op,
            immediate: u64::MAX,
        }]);
    }
    for condition in [
        Condition::Equal,
        Condition::UnsignedLess,
        Condition::SignedLess,
    ] {
        steps.push(vec![Step::Branch {
            condition,
            pivot: 1 << 63,
            then_op: Op::Add,
            else_op: Op::Sub,
            immediate: 1,
        }]);
    }
    for limit in [0, 1, 32] {
        for op in [
            Op::Add,
            Op::Sub,
            Op::Mul,
            Op::Xor,
            Op::And,
            Op::Or,
            Op::Shl,
            Op::Shr,
            Op::SignedShr,
            Op::RotateLeft,
        ] {
            steps.push(vec![Step::Loop {
                limit,
                op,
                immediate: u64::MAX,
            }]);
        }
    }
    let mut cases: Vec<_> = steps
        .into_iter()
        .enumerate()
        .map(|(index, steps)| Case {
            buffers: None,
            contract: None,
            schema: SCHEMA,
            seed: index as u64,
            inputs: inputs.clone(),
            steps,
        })
        .collect();
    for op in [Op::Shl, Op::Shr, Op::SignedShr, Op::RotateLeft] {
        cases.push(Case {
            buffers: None,
            contract: None,
            schema: SCHEMA,
            seed: cases.len() as u64,
            inputs: (0..64)
                .flat_map(|shift| [[1 << 63, shift], [(1 << 63) - 1, shift]])
                .collect(),
            steps: vec![Step::Scalar { op, immediate: 0 }],
        });
    }
    cases.extend([
        compiler_lab::case::generate(17, 24),
        compiler_lab::case::generate(u64::MAX, 24),
    ]);
    cases.push(Case {
        schema: SCHEMA,
        seed: 100,
        inputs: inputs.clone(),
        buffers: Some(Buffers {
            input: vec![0, 1 << 63, u64::MAX],
            output_len: 4,
        }),
        contract: None,
        steps: vec![
            Step::Store { index: 3 },
            Step::Load { index: 2 },
            Step::Scalar {
                op: Op::SignedShr,
                immediate: 64,
            },
            Step::Store { index: 0 },
            Step::Load { index: 1 },
            Step::Store { index: 2 },
        ],
    });
    cases.push(Case {
        schema: SCHEMA,
        seed: 101,
        inputs: inputs.clone(),
        buffers: Some(Buffers {
            input: vec![],
            output_len: 0,
        }),
        contract: None,
        steps: vec![Step::Scalar {
            op: Op::Mul,
            immediate: 1,
        }],
    });
    cases.push(Case {
        schema: SCHEMA,
        seed: 102,
        inputs,
        buffers: Some(Buffers {
            input: (0..16).map(|index| (1u64 << 63) | index).collect(),
            output_len: 16,
        }),
        contract: None,
        steps: vec![
            Step::Loop {
                limit: 32,
                op: Op::Add,
                immediate: u64::MAX,
            },
            Step::Store { index: 15 },
            Step::Load { index: 15 },
            Step::Store { index: 0 },
        ],
    });
    cases.extend(
        compiler_lab::switch::corpus()
            .into_iter()
            .map(|(_, case)| case),
    );
    cases
}

fn check_language(language: Language, compiler: &str, runtime: &str) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join(language.source_name());
    let artifact = if language.runtime_only() {
        source.clone()
    } else {
        directory.path().join(language.artifact_name())
    };
    if language == Language::Java {
        fs::create_dir(&artifact).unwrap();
    }
    for case in boundary_cases() {
        fs::write(&source, language.source(&case)).unwrap();
        let expected = case.expected();
        for optimized in [false, true] {
            if optimized && !language.has_optimized() {
                continue;
            }
            let backend = language.backend(optimized);
            if !language.runtime_only() {
                let compilation = run_command(
                    language
                        .compile_command(compiler, optimized, &source, &artifact)
                        .current_dir(directory.path()),
                    Duration::from_secs(120),
                )
                .unwrap();
                assert_eq!(
                    compilation.status,
                    ProcessStatus::Success,
                    "{backend} case {}: {}",
                    case.seed,
                    compilation.stderr,
                );
            }
            let execution = run_command(
                &mut language.execution_command(runtime, &artifact, optimized),
                Duration::from_secs(30),
            )
            .unwrap();
            assert_eq!(
                execution.status,
                ProcessStatus::Success,
                "{backend} case {}: {}",
                case.seed,
                execution.stderr,
            );
            let actual = compiler_lab::source_backend::parse_values(
                &execution.stdout,
                case.output_word_count(),
            )
            .unwrap();
            assert_eq!(actual, expected, "{backend} case {}", case.seed);
        }
    }
}

#[test]
#[ignore = "Needs rustc on PATH"]
fn rust_switch_corpus_matches_the_evaluator_at_both_optimization_levels() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("case.rs");
    let artifact = directory.path().join("program");
    for (name, case) in compiler_lab::switch::corpus() {
        fs::write(&source, case.to_rust()).unwrap();
        for optimization in [0, 2] {
            let compilation = run_command(
                std::process::Command::new("rustc")
                    .arg("--edition=2024")
                    .arg("-C")
                    .arg(format!("opt-level={optimization}"))
                    .arg(&source)
                    .arg("-o")
                    .arg(&artifact),
                Duration::from_secs(120),
            )
            .unwrap();
            assert_eq!(
                compilation.status,
                ProcessStatus::Success,
                "{name}: {}",
                compilation.stderr
            );
            let execution = run_command(
                &mut std::process::Command::new(&artifact),
                Duration::from_secs(30),
            )
            .unwrap();
            assert_eq!(
                execution.status,
                ProcessStatus::Success,
                "{name}: {}",
                execution.stderr
            );
            let actual = compiler_lab::source_backend::parse_values(
                &execution.stdout,
                case.output_word_count(),
            )
            .unwrap();
            assert_eq!(actual, case.expected(), "switch {name}, O{optimization}");
        }
    }
}

#[test]
#[ignore = "Needs iverilog, vvp and verilator on PATH"]
fn verilog_preserves_integer_branch_and_loop_boundaries() {
    let directory = tempfile::tempdir().unwrap();
    let module = directory.path().join(compiler_lab::verilog::MODULE_FILE);
    let testbench = directory.path().join(compiler_lab::verilog::TESTBENCH_FILE);
    let verilator = std::env::var("VERILATOR").unwrap_or_else(|_| "verilator".to_owned());
    for case in boundary_cases() {
        fs::write(&module, compiler_lab::verilog::module(&case)).unwrap();
        fs::write(&testbench, compiler_lab::verilog::testbench(&case)).unwrap();
        let expected = case.expected();
        let word_count = case.output_word_count();

        let compilation = run_command(
            std::process::Command::new("iverilog")
                .arg("-g2012")
                .arg("-o")
                .arg(directory.path().join("case.vvp"))
                .arg(&module)
                .arg(&testbench),
            Duration::from_secs(120),
        )
        .unwrap();
        assert_eq!(
            compilation.status,
            ProcessStatus::Success,
            "icarus seed {}: {}",
            case.seed,
            compilation.stderr
        );
        let execution = run_command(
            std::process::Command::new("vvp")
                .current_dir(directory.path())
                .arg("case.vvp"),
            Duration::from_secs(120),
        )
        .unwrap();
        assert_eq!(
            execution.status,
            ProcessStatus::Success,
            "icarus seed {}: {}",
            case.seed,
            execution.stderr
        );
        let actual = compiler_lab::source_backend::parse_values(&execution.stdout, word_count)
            .unwrap_or_else(|error| {
                panic!("icarus seed {}: {error:#}", case.seed);
            });
        assert_eq!(actual, expected, "icarus seed {}", case.seed);

        for optimization in ["-O0", "-O3"] {
            let build_directory = directory.path().join(format!("verilator{optimization}"));
            let build = run_command(
                std::process::Command::new(&verilator)
                    .current_dir(directory.path())
                    .args(["--binary", optimization, "--top-module", "testbench"])
                    .arg("--Mdir")
                    .arg(&build_directory)
                    .arg(&module)
                    .arg(&testbench),
                Duration::from_secs(600),
            )
            .unwrap();
            assert_eq!(
                build.status,
                ProcessStatus::Success,
                "verilator {optimization} seed {}: {}",
                case.seed,
                build.stderr
            );
            let execution = run_command(
                std::process::Command::new(build_directory.join("Vtestbench"))
                    .arg("+verilator+quiet"),
                Duration::from_secs(120),
            )
            .unwrap();
            assert_eq!(
                execution.status,
                ProcessStatus::Success,
                "verilator {optimization} seed {}: {}",
                case.seed,
                execution.stderr
            );
            let actual = compiler_lab::source_backend::parse_values(&execution.stdout, word_count)
                .unwrap_or_else(|error| {
                    panic!("verilator {optimization} seed {}: {error:#}", case.seed);
                });
            assert_eq!(
                actual, expected,
                "verilator {optimization} seed {}",
                case.seed
            );
        }
    }
}

#[test]
#[ignore = "Needs iverilog and vvp on PATH"]
fn verilog_mixed_signed_ternary_mutation_produces_a_mismatch() {
    let case = Case {
        schema: SCHEMA,
        seed: 104,
        inputs: vec![[u64::MAX, 1], [u64::MAX, 63], [1 << 63, 7], [0, 63]],
        steps: vec![Step::Scalar {
            op: Op::SignedShr,
            immediate: 0,
        }],
        buffers: None,
        contract: None,
    };
    let mutated = compiler_lab::verilog::module(&case).replace(
        "x = ashr64(x, rhs);",
        "x = (x[63]) ? ((x >>> rhs) + x - x) : ((x >>> rhs) + x - x);",
    );
    assert!(
        mutated.contains(">>>"),
        "the mutation must reach the module"
    );
    let directory = tempfile::tempdir().unwrap();
    let module = directory.path().join(compiler_lab::verilog::MODULE_FILE);
    let testbench = directory.path().join(compiler_lab::verilog::TESTBENCH_FILE);
    fs::write(&module, mutated).unwrap();
    fs::write(&testbench, compiler_lab::verilog::testbench(&case)).unwrap();
    let compilation = run_command(
        std::process::Command::new("iverilog")
            .arg("-g2012")
            .arg("-o")
            .arg(directory.path().join("case.vvp"))
            .arg(&module)
            .arg(&testbench),
        Duration::from_secs(120),
    )
    .unwrap();
    assert_eq!(
        compilation.status,
        ProcessStatus::Success,
        "{}",
        compilation.stderr
    );
    let execution = run_command(
        std::process::Command::new("vvp")
            .current_dir(directory.path())
            .arg("case.vvp"),
        Duration::from_secs(120),
    )
    .unwrap();
    assert_eq!(execution.status, ProcessStatus::Success);
    let actual =
        compiler_lab::source_backend::parse_values(&execution.stdout, case.output_word_count())
            .unwrap();
    assert_ne!(
        actual,
        case.expected(),
        "an unsigned ternary context must turn the arithmetic shift into a logical shift"
    );
}

#[test]
#[ignore = "Needs a 64-bit Souffle on PATH"]
fn datalog_preserves_integer_branch_and_loop_boundaries() {
    let directory = tempfile::tempdir().unwrap();
    let program = directory.path().join(compiler_lab::datalog::PROGRAM_FILE);
    let souffle = std::env::var("SOUFFLE").unwrap_or_else(|_| "souffle".to_owned());
    for case in boundary_cases() {
        fs::write(&program, compiler_lab::datalog::source(&case)).unwrap();
        let expected = case.expected();
        let stride = case.output_stride();
        let read = |output: &std::path::Path| -> Vec<u64> {
            let text = fs::read_to_string(output.join("result.csv")).unwrap();
            let mut rows = vec![None; expected.len()];
            for line in text.lines().filter(|line| !line.trim().is_empty()) {
                let fields: Vec<_> = line.split('\t').collect();
                assert_eq!(fields.len(), 3, "seed {}: {line}", case.seed);
                let i: u64 = fields[0].trim().parse().unwrap();
                let w: u64 = fields[1].trim().parse().unwrap();
                let v: u64 = fields[2].trim().parse().unwrap();
                assert!(i < case.inputs.len() as u64 && w < stride as u64);
                let slot = &mut rows[(i as usize) * stride + (w as usize)];
                assert!(slot.is_none(), "seed {}: duplicate tuple", case.seed);
                *slot = Some(v);
            }
            rows.into_iter()
                .map(|value| value.unwrap_or_else(|| panic!("seed {}: missing tuple", case.seed)))
                .collect()
        };

        fs::create_dir_all(directory.path().join("interpreted")).unwrap();
        fs::create_dir_all(directory.path().join("compiled")).unwrap();
        let interpretation = run_command(
            std::process::Command::new(&souffle)
                .current_dir(directory.path())
                .args(["-D", "interpreted"])
                .arg(&program),
            Duration::from_secs(600),
        )
        .unwrap();
        assert_eq!(
            interpretation.status,
            ProcessStatus::Success,
            "interpreted seed {}: {}",
            case.seed,
            interpretation.stderr
        );
        assert_eq!(
            read(&directory.path().join("interpreted")),
            expected,
            "interpreted seed {}",
            case.seed
        );

        let synthesis = run_command(
            std::process::Command::new(&souffle)
                .current_dir(directory.path())
                .args(["-o", "program"])
                .arg(&program),
            Duration::from_secs(600),
        )
        .unwrap();
        assert_eq!(
            synthesis.status,
            ProcessStatus::Success,
            "compiled seed {}: {}",
            case.seed,
            synthesis.stderr
        );
        let execution = run_command(
            std::process::Command::new(directory.path().join("program"))
                .current_dir(directory.path())
                .args(["-D", "compiled"]),
            Duration::from_secs(600),
        )
        .unwrap();
        assert_eq!(
            execution.status,
            ProcessStatus::Success,
            "compiled seed {}: {}",
            case.seed,
            execution.stderr
        );
        assert_eq!(
            read(&directory.path().join("compiled")),
            expected,
            "compiled seed {}",
            case.seed
        );
    }
}

#[test]
#[ignore = "Needs SWI-Prolog, Scryer Prolog and Trealla on PATH"]
fn prolog_preserves_integer_branch_and_loop_boundaries() {
    let directory = tempfile::tempdir().unwrap();
    let program = directory.path().join(compiler_lab::prolog::PROGRAM_FILE);
    let swipl = std::env::var("SWIPL").unwrap_or_else(|_| "swipl".to_owned());
    let scryer = std::env::var("SCRYER").unwrap_or_else(|_| "scryer-prolog".to_owned());
    let tpl = std::env::var("TPL").unwrap_or_else(|_| "tpl".to_owned());
    let engines = [
        "prolog-swi",
        "prolog-swi-O",
        "prolog-scryer",
        "prolog-trealla",
    ];
    for case in boundary_cases() {
        fs::write(&program, compiler_lab::prolog::source(&case)).unwrap();
        let expected = case.expected();
        for backend in engines {
            let mut command = match backend {
                "prolog-scryer" => std::process::Command::new(&scryer),
                "prolog-trealla" => std::process::Command::new(&tpl),
                _ => std::process::Command::new(&swipl),
            };
            command.current_dir(directory.path());
            match backend {
                "prolog-swi" => {
                    command.args(["-q", "-g", "main", "-t", "halt"]);
                }
                "prolog-swi-O" => {
                    command.args(["-q", "-O", "-g", "main", "-t", "halt"]);
                }
                "prolog-scryer" => {
                    command.args(["-f", "-g", "main,halt"]);
                }
                _ => {
                    command.args(["-q", "-g", "main"]);
                }
            }
            command.arg(&program);
            let execution = run_command(&mut command, Duration::from_secs(120)).unwrap();
            assert_eq!(
                execution.status,
                ProcessStatus::Success,
                "{backend} seed {}: {}",
                case.seed,
                execution.stderr
            );
            let text: String = execution
                .stdout
                .lines()
                .filter(|line| !line.trim_start().starts_with('%'))
                .collect::<Vec<_>>()
                .join("\n");
            let actual = compiler_lab::source_backend::parse_values(&text, expected.len()).unwrap();
            assert_eq!(actual, expected, "{backend} seed {}", case.seed);
        }
    }
}

#[test]
#[ignore = "Needs csi and csc on PATH"]
fn chicken_preserves_integer_branch_and_loop_boundaries() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join(compiler_lab::chicken::PROGRAM_FILE);
    let csi = std::env::var("CSI").unwrap_or_else(|_| "csi".to_owned());
    let csc = std::env::var("CSC").unwrap_or_else(|_| "csc".to_owned());
    for case in boundary_cases() {
        fs::write(&source, compiler_lab::chicken::source(&case)).unwrap();
        let expected = case.expected();
        let mut interpreted = std::process::Command::new(&csi);
        interpreted
            .current_dir(directory.path())
            .args(["-s", compiler_lab::chicken::PROGRAM_FILE]);
        let execution = run_command(&mut interpreted, Duration::from_secs(120)).unwrap();
        assert_eq!(
            execution.status,
            ProcessStatus::Success,
            "chicken-csi seed {}: {}",
            case.seed,
            execution.stderr
        );
        let actual =
            compiler_lab::source_backend::parse_values(&execution.stdout, expected.len()).unwrap();
        assert_eq!(actual, expected, "chicken-csi seed {}", case.seed);
        for optimization in ["-O0", "-O3"] {
            let binary = directory
                .path()
                .join(format!("program{}", optimization.trim_start_matches('-')));
            let mut build = std::process::Command::new(&csc);
            build
                .current_dir(directory.path())
                .arg(optimization)
                .arg(&source)
                .arg("-o")
                .arg(&binary);
            let compiled = run_command(&mut build, Duration::from_secs(120)).unwrap();
            assert_eq!(
                compiled.status,
                ProcessStatus::Success,
                "csc {optimization} seed {}: {}",
                case.seed,
                compiled.stderr
            );
            let mut run = std::process::Command::new(&binary);
            run.current_dir(directory.path());
            let execution = run_command(&mut run, Duration::from_secs(120)).unwrap();
            assert_eq!(
                execution.status,
                ProcessStatus::Success,
                "csc {optimization} seed {}: {}",
                case.seed,
                execution.stderr
            );
            let actual =
                compiler_lab::source_backend::parse_values(&execution.stdout, expected.len())
                    .unwrap();
            assert_eq!(actual, expected, "csc {optimization} seed {}", case.seed);
        }
    }
}

#[test]
#[ignore = "Needs swiftc on PATH"]
fn swift_preserves_integer_branch_and_loop_boundaries() {
    check_language(Language::Swift, "swiftc", "");
}

#[test]
#[ignore = "Needs kotlinc and java on PATH"]
fn kotlin_preserves_integer_branch_and_loop_boundaries() {
    check_language(Language::Kotlin, "kotlinc", "java");
}

#[test]
#[ignore = "Needs zig 0.14 on PATH"]
fn zig_preserves_integer_branch_and_loop_boundaries() {
    check_language(Language::Zig, "zig", "");
}

#[test]
#[ignore = "Needs go on PATH"]
fn go_preserves_integer_branch_and_loop_boundaries() {
    check_language(Language::Go, "go", "");
}

#[test]
#[ignore = "Needs javac and java on PATH"]
fn java_preserves_integer_branch_and_loop_boundaries() {
    check_language(Language::Java, "javac", "java");
}

#[test]
#[ignore = "Needs ocamlopt on PATH"]
fn ocaml_preserves_integer_branch_and_loop_boundaries() {
    check_language(Language::Ocaml, "ocamlopt", "");
}

#[test]
#[ignore = "Needs ghc on PATH"]
fn haskell_preserves_integer_branch_and_loop_boundaries() {
    check_language(Language::Haskell, "ghc", "");
}

#[test]
#[ignore = "Needs node on PATH"]
fn javascript_preserves_integer_branch_and_loop_boundaries() {
    check_language(Language::Javascript, "", "node");
}

#[test]
#[ignore = "Needs cc and c++ on PATH"]
fn c_family_preserves_integer_branch_and_loop_boundaries() {
    let directory = tempfile::tempdir().unwrap();
    for cpp in [false, true] {
        let source = directory
            .path()
            .join(if cpp { "case.cpp" } else { "case.c" });
        let artifact = directory.path().join("program");
        let compiler =
            compiler_lab::source_backend::CCompiler::selected(if cpp { "c++" } else { "cc" });
        for case in boundary_cases() {
            fs::write(&source, if cpp { case.to_cpp() } else { case.to_c() }).unwrap();
            for optimization in [0, 2] {
                let compilation = run_command(
                    &mut compiler.compile_command(cpp, optimization, &source, &artifact),
                    Duration::from_secs(120),
                )
                .unwrap();
                assert_eq!(
                    compilation.status,
                    ProcessStatus::Success,
                    "{}",
                    compilation.stderr
                );
                let execution = run_command(
                    &mut std::process::Command::new(&artifact),
                    Duration::from_secs(30),
                )
                .unwrap();
                assert_eq!(
                    execution.status,
                    ProcessStatus::Success,
                    "{}",
                    execution.stderr
                );
                let values = compiler_lab::source_backend::parse_values(
                    &execution.stdout,
                    case.output_word_count(),
                )
                .unwrap();
                assert_eq!(
                    values,
                    case.expected(),
                    "C++: {cpp}, O{optimization}, seed {}",
                    case.seed
                );
            }
        }
    }
}

#[test]
#[ignore = "Needs Bend 2 and cc on PATH"]
fn bend_preserves_two_limb_integer_branch_and_loop_boundaries() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("case.bend");
    let generated = directory.path().join("case.bend.c");
    let binary = directory.path().join("program");
    for case in boundary_cases() {
        fs::write(&source, case.to_bend()).unwrap();
        let extraction = run_command(
            std::process::Command::new("bend")
                .arg(&source)
                .arg("-o")
                .arg(&generated),
            Duration::from_secs(120),
        )
        .unwrap();
        assert_eq!(
            extraction.status,
            ProcessStatus::Success,
            "{}",
            extraction.stderr
        );
        let expected = case.expected();
        for optimization in [0, 2] {
            let compilation = run_command(
                std::process::Command::new("cc")
                    .arg("-std=c11")
                    .arg(format!("-O{optimization}"))
                    .arg(&generated)
                    .args(["-lpthread", "-lm", "-o"])
                    .arg(&binary),
                Duration::from_secs(120),
            )
            .unwrap();
            assert_eq!(
                compilation.status,
                ProcessStatus::Success,
                "{}",
                compilation.stderr
            );
            let execution = run_command(
                &mut std::process::Command::new(&binary),
                Duration::from_secs(30),
            )
            .unwrap();
            assert_eq!(
                execution.status,
                ProcessStatus::Success,
                "{}",
                execution.stderr
            );
            let values = compiler_lab::source_backend::parse_values(
                &execution.stdout,
                case.output_word_count(),
            )
            .unwrap();
            assert_eq!(values, expected, "Bend O{optimization}, seed {}", case.seed);
        }
    }
}

fn check_ocaml_extraction(lane: &str) {
    let directory = tempfile::tempdir().unwrap();
    let bundle = directory.path().join("bundle");
    fs::create_dir(&bundle).unwrap();
    fs::write(
        bundle.join("config.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema": 1, "lane": lane, "daemons": [],
            "toolchain": "1.99.0", "timeout_ms": 120000,
        }))
        .unwrap(),
    )
    .unwrap();
    for (index, case) in boundary_cases().into_iter().enumerate() {
        fs::write(bundle.join("case.json"), serde_json::to_vec(&case).unwrap()).unwrap();
        let output = directory.path().join(format!("case-{index}"));
        let execution = run_command(
            std::process::Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
                .arg("replay")
                .arg(&bundle)
                .arg("--out")
                .arg(&output),
            Duration::from_secs(300),
        )
        .unwrap();
        assert_eq!(
            execution.status,
            ProcessStatus::Success,
            "{lane}, boundary {index}: {}\n{}",
            execution.stdout,
            execution.stderr,
        );
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("report.json")).unwrap()).unwrap();
        let expected = case.expected();
        for mode in ["classic", "O3"] {
            let backend = format!("{lane}-native-ocaml-{mode}");
            let observed = report["observations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["backend"] == backend)
                .unwrap();
            assert_eq!(observed["outcome"], "pass", "{observed}");
            let values = compiler_lab::source_backend::parse_values(
                observed["process"]["stdout"].as_str().unwrap(),
                case.output_word_count(),
            )
            .unwrap();
            assert_eq!(values, expected, "{backend}, boundary {index}");
        }
    }
}

#[test]
#[ignore = "Needs Rocq, Stdlib, OCaml, and Zarith on PATH"]
fn rocq_preserves_normalized_integer_branch_and_loop_boundaries() {
    check_ocaml_extraction("rocq");
}

#[test]
#[ignore = "Needs F*, OCaml, and the F* runtime on PATH"]
fn fstar_preserves_fixed_width_integer_branch_and_loop_boundaries() {
    check_ocaml_extraction("fstar");
}
