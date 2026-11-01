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
