use std::cell::Cell;
use std::mem::DropGuard;

fn early(cleanups: &Cell<usize>, taken: &Cell<u64>) -> u64 {
    let guard = DropGuard::new(21u64, |value| {
        cleanups.set(cleanups.get() + 1);
        taken.set(value);
    });
    if *guard == 21 {
        return 5;
    }
    0
}

fn main() {
    let cleanups = Cell::new(0);
    let taken = Cell::new(0u64);
    {
        let guard = DropGuard::new(41u64, |value| {
            cleanups.set(cleanups.get() + 1);
            taken.set(value + 1);
        });
        assert_eq!(*guard, 41);
    }
    let dismissed = {
        let guard = DropGuard::new(7u64, |_| cleanups.set(cleanups.get() + 100));
        DropGuard::dismiss(guard)
    };
    let early_value = early(&cleanups, &taken);
    println!(
        "drop-guard:cleanups={}:taken={}:dismissed={dismissed}:early={early_value}",
        cleanups.get(),
        taken.get()
    );
}
