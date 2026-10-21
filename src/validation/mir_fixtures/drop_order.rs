use std::cell::RefCell;

struct Guard<'a>(u8, &'a RefCell<Vec<u8>>);

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.1.borrow_mut().push(self.0);
    }
}

fn main() {
    let trace = RefCell::new(Vec::new());
    {
        let first = Guard(1, &trace);
        let pair = (Guard(2, &trace), Guard(3, &trace));
        let moved = Some(first);
        drop(pair.0);
        drop(moved);
    }
    assert_eq!(*trace.borrow(), [2, 1, 3]);
    println!("drop-order:213");
}
