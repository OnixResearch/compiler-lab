use std::cell::RefCell;
use std::rc::Rc;
struct Guard(&'static str, Rc<RefCell<Vec<&'static str>>>);
impl Drop for Guard {
    fn drop(&mut self) { self.1.borrow_mut().push(self.0); }
}
#[inline(never)]
fn unwind(log: Rc<RefCell<Vec<&'static str>>>) {
    let _outer = Guard("outer", log.clone());
    let _inner = Guard("inner", log);
    panic!("fixture unwind");
}
fn main() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let log = Rc::new(RefCell::new(Vec::new()));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unwind(log.clone())));
    std::panic::set_hook(hook);
    assert!(result.is_err());
    assert_eq!(*log.borrow(), ["inner", "outer"]);
    println!("drop-unwind:inner,outer");
}
