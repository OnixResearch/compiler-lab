use std::cell::RefCell;
use std::rc::Rc;

struct Item {
    id: u32,
    log: Rc<RefCell<Vec<u32>>>,
}

impl Drop for Item {
    fn drop(&mut self) {
        self.log.borrow_mut().push(self.id);
    }
}

fn main() {
    let log = Rc::new(RefCell::new(Vec::new()));
    {
        let first = Item { id: 1, log: Rc::clone(&log) };
        let second = Item { id: 2, log: Rc::clone(&log) };
        let moved = first;
        let mut items = vec![moved, second];
        let removed = items.remove(0);
        drop(removed);
        drop(items);
    }
    let entries = log.borrow();
    println!("{}:{}:{}", entries.len(), entries[0], entries[1]);
}
