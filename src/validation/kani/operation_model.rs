//! A finite projection of any deterministic operation on u64 inputs.
//!
//! A new argument tuple receives an unrestricted result. Repeated tuples retain that result.
//! The control-flow proofs therefore cover every deterministic integer primitive, including the concrete implementation.
//! Separate harnesses prove every concrete operation against its arithmetic or bit-level specification.

use crate::integer::Op;

const CAPACITY: usize = 8;

#[derive(Clone, Copy)]
struct Entry {
    op: Op,
    x: u64,
    rhs: u64,
    result: u64,
}

const EMPTY: Entry = Entry {
    op: Op::Add,
    x: 0,
    rhs: 0,
    result: 0,
};

struct Cache {
    entries: [Entry; CAPACITY],
    length: usize,
}

static mut CACHE: Cache = Cache {
    entries: [EMPTY; CAPACITY],
    length: 0,
};

/// Preserve functional consistency without a specific arithmetic implementation.
pub fn apply(op: Op, x: u64, rhs: u64) -> u64 {
    // Each proof starts with a fresh cache. One verifier thread owns all accesses.
    let cache = &raw mut CACHE;
    unsafe {
        let length = (*cache).length;
        macro_rules! find {
            ($($index:literal),*) => {
                $(
                    if length > $index {
                        let entry = (*cache).entries[$index];
                        if entry.op == op && entry.x == x && entry.rhs == rhs {
                            return entry.result;
                        }
                    }
                )*
            };
        }
        find!(0, 1, 2, 3, 4, 5, 6, 7);
        assert!(
            length < CAPACITY,
            "operation model capacity exceeds eight calls"
        );
        let result = kani::any();
        (*cache).entries[length] = Entry { op, x, rhs, result };
        (*cache).length = length + 1;
        result
    }
}
