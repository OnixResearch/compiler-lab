use std::cell::Cell;
use std::mem::DropGuard;
use std::rc::Rc;

struct Token(Rc<Cell<usize>>);

impl Drop for Token {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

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
    let captured = Rc::new(Cell::new(0usize));
    {
        let token = Token(Rc::clone(&captured));
        let guard = DropGuard::new(token, |token| drop(token));
        drop(guard);
    }
    let after_exit = captured.get();
    let returned = {
        let token = Token(Rc::clone(&captured));
        DropGuard::dismiss(DropGuard::new(token, |token| drop(token)))
    };
    let after_dismiss = captured.get();
    drop(returned);
    let after_drop = captured.get();
    println!(
        "drop-guard:cleanups={}:taken={}:dismissed={dismissed}:early={early_value}:captured={after_exit}:{after_dismiss}:{after_drop}",
        cleanups.get(),
        taken.get()
    );
}
