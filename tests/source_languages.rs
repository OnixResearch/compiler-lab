use compiler_lab::{
    case::{Case, SCHEMA},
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
    for limit in [0, 32] {
        steps.push(vec![Step::Loop {
            limit,
            op: Op::Add,
            immediate: u64::MAX,
        }]);
    }
    steps
        .into_iter()
        .enumerate()
        .map(|(index, steps)| Case {
            schema: SCHEMA,
            seed: index as u64,
            inputs: inputs.clone(),
            steps,
        })
        .collect()
}

fn check_language(language: Language, compiler: &str) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join(language.source_name());
    let artifact = directory.path().join(language.artifact_name());
    for case in boundary_cases() {
        fs::write(&source, language.source(&case)).unwrap();
        let expected = case.expected();
        for optimized in [false, true] {
            let backend = language.backend(optimized);
            let compilation = run_command(
                &mut language.compile_command(compiler, optimized, &source, &artifact),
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
            let execution = run_command(
                &mut language.execution_command("java", &artifact),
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
            let actual: Vec<u64> = execution
                .stdout
                .split_whitespace()
                .map(|value| value.parse().unwrap())
                .collect();
            assert_eq!(actual, expected, "{backend} case {}", case.seed);
        }
    }
}

#[test]
#[ignore = "Needs swiftc on PATH"]
fn swift_preserves_integer_branch_and_loop_boundaries() {
    check_language(Language::Swift, "swiftc");
}

#[test]
#[ignore = "Needs kotlinc and java on PATH"]
fn kotlin_preserves_integer_branch_and_loop_boundaries() {
    check_language(Language::Kotlin, "kotlinc");
}
