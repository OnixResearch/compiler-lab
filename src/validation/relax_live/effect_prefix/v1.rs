// compiler-lab Relax live scenario `effect-prefix-and-rollback`, version 1.
// Counterpart of the abnormal effect prefix of noble-live-update/relocation-and-effect-prefix.
// step_a and step_b each print one numbered effect line before they return.
//   version 0: step_a = 10 and step_b(x) = x + 1, effects tagged 0.
//   version 1: one edit changes both (tags 1, step_a = 20); step_b then indexes out of bounds and
//              panics after its effect. Relax rolls the patch group back and reruns the test.
//   version 2: only step_b changes against the running version: x + 3, tag 2.
// The effect counter is application state: a rollback of code does not reset it.
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;

static SEGMENT: AtomicU64 = AtomicU64::new(0);
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
// One random word per process image: a new process or a restart changes it.
static IMAGE: LazyLock<u64> =
    LazyLock::new(|| std::collections::hash_map::RandomState::new().build_hasher().finish());

// One `/proc/self/status` field in kB, or `na` where the platform has no such record.
fn memory(field: &str) -> String {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix(field))
                .map(|rest| rest.trim().trim_end_matches("kB").trim().to_owned())
        })
        .unwrap_or_else(|| "na".to_owned())
}

// `std::relax` exists only in the standard library that Relax compiles.
#[cfg(relax)]
fn runtime() -> String {
    format!("backend=relax domain={}", std::relax::domain())
}

#[cfg(not(relax))]
fn runtime() -> String {
    "backend=native domain=na".to_owned()
}

fn begin() {
    let segment = SEGMENT.fetch_add(1, Ordering::SeqCst);
    let session = std::env::var("COMPILER_LAB_RELAX_SESSION").unwrap_or_else(|_| "absent".to_owned());
    println!(
        "CLRELAX sample segment={segment} session={session} image={:016x} pid={} rss_kb={} hwm_kb={} {}",
        *IMAGE,
        std::process::id(),
        memory("VmRSS:"),
        memory("VmHWM:"),
        runtime()
    );
}

fn effect(step: &str, version: u64) {
    let sequence = SEQUENCE.fetch_add(1, Ordering::SeqCst);
    println!("CLRELAX effect sequence={sequence} step={step} version={version}");
}

fn step_a() -> u64 {
    effect("a", 1);
    20
}

fn step_b(x: u64) -> u64 {
    effect("b", 1);
    let table = [x];
    table[std::hint::black_box(5usize)]
}

#[test]
fn root() {
    begin();
    let x = step_a();
    let y = step_b(x);
    println!("CLRELAX effect-prefix result={y}");
}
