//! A finite projection of any deterministic instruction transition.
//!
//! Concrete scalar, branch, loop, switch, operand, and narrow proofs justify this abstraction.
//! Four runtime transitions and four reference transitions need at most eight distinct argument tuples.
//! Both executions borrow the same immutable instruction array.
//! Its addresses identify instructions without copies of switch arms.
//! Distinct addresses can receive independent results, even when their instruction values match.
//! This broader model includes every deterministic function of instruction content, scalar inputs, and live words.

use crate::evaluator::{Live, Step};

const CAPACITY: usize = 8;

struct Entry {
    instruction: *const Step,
    x: u64,
    y: u64,
    live: Live,
    result: u64,
}

const EMPTY: Entry = Entry {
    instruction: std::ptr::null(),
    x: 0,
    y: 0,
    live: Live {
        first: 0,
        slots: [0; crate::evaluator::SLOTS],
    },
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
pub fn step(instruction: &Step, x: u64, y: u64, live: &Live) -> u64 {
    // Each proof starts with a fresh cache. One verifier thread owns all accesses.
    let cache = &raw mut CACHE;
    unsafe {
        let length = (*cache).length;
        macro_rules! find {
            ($($index:literal),*) => {
                $(
                    if length > $index {
                        let entry = &(*cache).entries[$index];
                        if entry.instruction == instruction as *const Step
                            && entry.x == x
                            && entry.y == y
                            && entry.live == *live
                        {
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
            instruction,
            x,
            y,
            live: *live,
            result,
        };
        (*cache).length = length + 1;
        result
    }
}
