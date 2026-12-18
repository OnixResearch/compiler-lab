// compiler-lab Relax live scenario `typed-admission`, version 4.
// Counterpart of the incompatible-admission families of noble-live-update/typed-cases-and-bounds,
// with the checked-before-execution sequence of compiler-lab issue 189.
// value() names the version whose body ran: 11 (v0), 12 (v1, a type error), 13 (v3, a layout change
// of a value that a thread-local holds), 14 or 15 (v4, a borrow error) and 16 (v5, the corrected
// edit). v2 changes the signature of scale() without its caller. Every version is a complete crate
// root; the edits after v1 apply against the version that runs.
use std::cell::RefCell;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;

static SEGMENT: AtomicU64 = AtomicU64::new(0);
// One random word per process image: a new process or a restart changes it.
static IMAGE: LazyLock<u64> =
    LazyLock::new(|| std::collections::hash_map::RandomState::new().build_hasher().finish());

struct Held {
    a: u64,
}

thread_local! {
    static HELD: RefCell<Option<Held>> = RefCell::new(None);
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

fn value() -> u64 {
    let mut x = 14u64;
    let r = &x;
    x = 15;
    *r
}

fn scale(x: u64) -> u64 {
    x * 2
}

#[test]
fn root() {
    begin();
    HELD.with(|held| {
        if held.borrow().is_none() {
            *held.borrow_mut() = Some(Held { a: 5 });
        }
    });
    let held = HELD.with(|held| held.borrow().as_ref().map_or(0, |held| held.a));
    let value = value();
    println!("CLRELAX typed-admission value={value} scaled={} held={held}", scale(value));
}
