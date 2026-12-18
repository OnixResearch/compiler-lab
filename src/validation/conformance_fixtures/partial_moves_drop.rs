use std::cell::RefCell;
use std::rc::Rc;
struct Item(&'static str, Rc<RefCell<Vec<&'static str>>>);
impl Drop for Item {
    fn drop(&mut self) { self.1.borrow_mut().push(self.0); }
}
struct Pair { first: Item, second: Item }
fn main() {
    let log = Rc::new(RefCell::new(Vec::new()));
    {
        let pair = Pair { first: Item("first", log.clone()), second: Item("second", log.clone()) };
        let moved = pair.first;
        assert_eq!(pair.second.0, "second");
        drop(moved);
        assert_eq!(*log.borrow(), ["first"]);
        let _last = Item("last", log.clone());
    }
    assert_eq!(*log.borrow(), ["first", "last", "second"]);
    println!("partial-moves-drop:first,last,second");
}
