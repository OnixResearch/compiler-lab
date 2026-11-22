use std::cell::Cell;
use std::mem::DropGuard;
use std::panic::{AssertUnwindSafe, catch_unwind};

fn main() {
    let cleanups = Cell::new(0usize);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let result = catch_unwind(AssertUnwindSafe(|| {
        let _guard = DropGuard::new(9u64, |value| {
            cleanups.set(cleanups.get() + value as usize);
        });
        panic!("unwind");
    }));
    std::panic::set_hook(hook);
    println!("drop-guard-unwind:caught={}:cleanups={}", result.is_err(), cleanups.get());
}
