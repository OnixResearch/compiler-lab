// compiler-lab Relax live scenario `saved-callables-and-retention`, version 3.
// Counterpart of noble-live-update/saved-program-and-package-retention: callables saved before
// replacements are called after them, beside fresh calls.
//   leaf(x): version 0 = x + 1000, 1 = x + 2000, 2 = x + 2000, 3 = x + 3000.
//   make(): version 0 = |x| x * 3 + 1; version 1 = |x| x * 3 + 2 with the same captures;
//   versions 2 and 3 = |x| x * 3 + 4 with one more captured value.
// The first run saves `leaf` as a fn pointer and one boxed closure from make(). Each run prints the
// saved fn pointer at 5, a direct leaf(5), the saved closure at 5 and a fresh closure at 5.
use std::cell::RefCell;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

static SEGMENT: AtomicU64 = AtomicU64::new(0);
static SAVED_FN: Mutex<Option<fn(u64) -> u64>> = Mutex::new(None);
// One random word per process image: a new process or a restart changes it.
static IMAGE: LazyLock<u64> =
    LazyLock::new(|| std::collections::hash_map::RandomState::new().build_hasher().finish());

thread_local! {
    static SAVED_CLOSURE: RefCell<Option<Box<dyn Fn(u64) -> u64>>> = RefCell::new(None);
}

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

// The dead locals keep leaf above Relax's O1 source-size inlining gate.
fn leaf(x: u64) -> u64 {
    let _d0 = 0u64; let _d1 = 1u64; let _d2 = 2u64; let _d3 = 3u64; let _d4 = 4u64;
    let _d5 = 5u64; let _d6 = 6u64; let _d7 = 7u64; let _d8 = 8u64; let _d9 = 9u64;
    let _e0 = 0u64; let _e1 = 1u64; let _e2 = 2u64; let _e3 = 3u64; let _e4 = 4u64;
    let _e5 = 5u64; let _e6 = 6u64; let _e7 = 7u64; let _e8 = 8u64; let _e9 = 9u64;
    x + 3000
}

fn make() -> Box<dyn Fn(u64) -> u64> {
    let k = 3;
    let j = 4;
    Box::new(move |x| x * k + j)
}

#[test]
fn root() {
    begin();
    let mut saved = SAVED_FN.lock().unwrap();
    if saved.is_none() {
        *saved = Some(leaf);
    }
    SAVED_CLOSURE.with(|closure| {
        if closure.borrow().is_none() {
            *closure.borrow_mut() = Some(make());
        }
    });
    let saved_fn = (saved.unwrap())(5);
    let saved_closure = SAVED_CLOSURE.with(|closure| (closure.borrow().as_ref().unwrap())(5));
    println!(
        "CLRELAX saved-callables saved_fn={saved_fn} direct={} saved_closure={saved_closure} fresh_closure={}",
        leaf(5),
        make()(5)
    );
}
