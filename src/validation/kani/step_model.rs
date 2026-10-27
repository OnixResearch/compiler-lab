//! A finite projection of any deterministic instruction transition.
//!
//! Concrete scalar, branch, and loop proofs justify this abstraction.
//! Four runtime transitions and four reference transitions need at most eight distinct argument tuples.

use crate::evaluator::Step;
use crate::integer::Op;

const CAPACITY: usize = 8;

struct Entry {
    instruction: Step,
    x: u64,
    y: u64,
    result: u64,
}

const EMPTY: Entry = Entry {
    instruction: Step::Scalar {
        op: Op::Add,
        immediate: 0,
    },
    x: 0,
    y: 0,
    result: 0,
};

struct Cache {
    entries: [Entry; CAPACITY],
    length: usize,
}

static mut CACHE: Cache = Cache {
    entries: [const { EMPTY }; CAPACITY],
    length: 0,
};

/// Preserve functional consistency for a complete instruction transition.
pub fn step(instruction: &Step, x: u64, y: u64) -> u64 {
    // Each proof starts with a fresh cache. One verifier thread owns all accesses.
    let cache = &raw mut CACHE;
    unsafe {
        let length = (*cache).length;
        macro_rules! find {
            ($($index:literal),*) => {
                $(
                    if length > $index {
                        let entry = &(*cache).entries[$index];
                        if entry.instruction == *instruction && entry.x == x && entry.y == y {
                            return entry.result;
                        }
                    }
                )*
            };
        }
        find!(0, 1, 2, 3, 4, 5, 6, 7);
        assert!(
            length < CAPACITY,
            "instruction model capacity exceeds eight calls"
        );
        let result = kani::any();
        (*cache).entries[length] = Entry {
            instruction: instruction.clone(),
            x,
            y,
            result,
        };
        (*cache).length = length + 1;
        result
    }
}
