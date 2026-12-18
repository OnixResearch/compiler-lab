// compiler-lab Relax live scenario `held-root-and-new-root`, version 1.
// Counterpart of noble-live-update/held-root-and-new-root: a root holds across a nested replacement,
// then a new root starts. Each root reports the version of every callee call it made.
//   root_a = A * 1_000_000 + leaf_b(0) * 1000 + leaf_b(1); a held root parks after leaf_b(0).
//   root_t = mid_c() = leaf_d() * 10 + 1, a transitive chain.
//   version 0: A = 1, leaf_b(i) = 100 + i, leaf_d = 7.  version 1: leaf_b(i) = 200 + i, leaf_d = 8.
// Each test run releases the root that the previous run parked, prints its result, starts a fresh
// root and a transitive root, and parks a new held root.
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

static SEGMENT: AtomicU64 = AtomicU64::new(0);
static PARKED: AtomicBool = AtomicBool::new(false);
static GO: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);
static RESULT: AtomicU64 = AtomicU64::new(0);
static HELD: Mutex<bool> = Mutex::new(false);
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

fn wait_go(hold: bool) {
    if hold {
        PARKED.store(true, Ordering::SeqCst);
        while !GO.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

// The dead locals keep leaf_b above Relax's O1 source-size inlining gate (upstream
// tests/live/body_on_stack uses the same device), so root_a calls it through its slot.
fn leaf_b(i: u64) -> u64 {
    let _d0 = 0u64; let _d1 = 1u64; let _d2 = 2u64; let _d3 = 3u64; let _d4 = 4u64;
    let _d5 = 5u64; let _d6 = 6u64; let _d7 = 7u64; let _d8 = 8u64; let _d9 = 9u64;
    let _e0 = 0u64; let _e1 = 1u64; let _e2 = 2u64; let _e3 = 3u64; let _e4 = 4u64;
    let _e5 = 5u64; let _e6 = 6u64; let _e7 = 7u64; let _e8 = 8u64; let _e9 = 9u64;
    200 + i
}

fn root_a(hold: bool) -> u64 {
    let mut selections = 0u64;
    for i in 0..2 {
        if i == 1 {
            wait_go(hold);
        }
        selections = selections * 1000 + leaf_b(i);
    }
    1_000_000 + selections
}

fn leaf_d() -> u64 {
    8
}

fn mid_c() -> u64 {
    leaf_d() * 10 + 1
}

fn root_t() -> u64 {
    mid_c()
}

fn park_one() {
    PARKED.store(false, Ordering::SeqCst);
    GO.store(false, Ordering::SeqCst);
    DONE.store(false, Ordering::SeqCst);
    std::thread::spawn(|| {
        let result = root_a(true);
        RESULT.store(result, Ordering::SeqCst);
        DONE.store(true, Ordering::SeqCst);
    });
    while !PARKED.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn root() {
    begin();
    let mut held = HELD.lock().unwrap();
    let previous = if *held {
        GO.store(true, Ordering::SeqCst);
        while !DONE.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        RESULT.load(Ordering::SeqCst).to_string()
    } else {
        "none".to_owned()
    };
    println!("CLRELAX held-root held={previous} fresh={} transitive={}", root_a(false), root_t());
    park_one();
    *held = true;
}
