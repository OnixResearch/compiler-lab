#![cfg(all(unix, any(target_arch = "x86_64", target_arch = "aarch64")))]

use compiler_lab::{
    case::{Buffers, Case, MAX_BUFFER_WORDS, OBSERVED_SCHEMA},
    engine::NativeProgram,
    evaluator::Step,
};

#[test]
fn artifact_copy_outlives_scalar_program() {
    let case = compiler_lab::case::generate(7, 12);
    let (artifact, digest) = {
        let (program, artifact) = NativeProgram::compile_with_artifact(&case, "speed").unwrap();
        assert_eq!(program.execute(&case), case.expected());
        assert_eq!(program.execute(&case), case.expected());
        let digest = blake3::hash(&artifact.bytes);
        (artifact, digest)
    };
    assert!(!artifact.bytes.is_empty());
    assert_eq!(blake3::hash(&artifact.bytes), digest);
}

#[test]
fn buffered_program_checks_shape_and_accesses_last_word() {
    let last = MAX_BUFFER_WORDS - 1;
    let mut words = vec![0; MAX_BUFFER_WORDS];
    words[last] = 1 << 63;
    let case = Case {
        schema: OBSERVED_SCHEMA,
        seed: 0,
        inputs: vec![[1, 2], [3, u64::MAX]],
        steps: vec![Step::Load { index: last }, Step::Store { index: last }],
        buffers: Some(Buffers {
            input: words,
            output_len: MAX_BUFFER_WORDS,
        }),
        contract: None,
    };
    let program = NativeProgram::compile(&case, "speed").unwrap();
    assert_eq!(program.execute(&case), case.expected());

    let mut next = case.clone();
    next.buffers.as_mut().unwrap().input[last] = u64::MAX;
    assert_eq!(program.execute(&next), next.expected());

    next.buffers.as_mut().unwrap().input.pop();
    assert!(NativeProgram::compile(&next, "speed").is_err());
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| program.execute(&next))).is_err()
    );
}

#[cfg(coverage)]
#[test]
fn instrumented_snapshot_reads_live_counters() {
    use compiler_lab::coverage_runtime::{PROFILE_VERSION, Snapshot};
    use std::sync::{
        Barrier,
        atomic::{AtomicBool, Ordering},
    };

    let started = Barrier::new(2);
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::hint::black_box(compiler_lab::case::generate(0, 2));
            started.wait();
            while !stop.load(Ordering::Acquire) {
                std::hint::black_box(compiler_lab::case::generate(0, 2));
            }
        });
        started.wait();
        let snapshots = (0..4).map(|_| Snapshot::capture()).collect::<Vec<_>>();
        stop.store(true, Ordering::Release);
        for snapshot in snapshots {
            let snapshot = snapshot.unwrap();
            assert_eq!(snapshot.version, PROFILE_VERSION);
            assert!(!snapshot.functions.is_empty());
        }
    });
}
