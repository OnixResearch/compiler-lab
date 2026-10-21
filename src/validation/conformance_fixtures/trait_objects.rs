use std::sync::atomic::{AtomicUsize, Ordering};
static DROPS: AtomicUsize = AtomicUsize::new(0);
trait Evaluate {
    fn evaluate(&self, input: i64) -> i64;
    fn twice(&self, input: i64) -> i64 { self.evaluate(input) * 2 }
}
struct Offset(i64);
struct Product(i64);
impl Evaluate for Offset {
    fn evaluate(&self, input: i64) -> i64 { input + self.0 }
}
impl Evaluate for Product {
    fn evaluate(&self, input: i64) -> i64 { input * self.0 }
}
impl Drop for Offset {
    fn drop(&mut self) { DROPS.fetch_add(1, Ordering::SeqCst); }
}
impl Drop for Product {
    fn drop(&mut self) { DROPS.fetch_add(10, Ordering::SeqCst); }
}
#[inline(never)]
fn dispatch(value: &dyn Evaluate) -> i64 { value.twice(7) }
fn main() {
    let values: Vec<Box<dyn Evaluate>> = vec![Box::new(Offset(3)), Box::new(Product(4))];
    assert_eq!(dispatch(std::hint::black_box(&*values[0])), 20);
    assert_eq!(dispatch(std::hint::black_box(&*values[1])), 56);
    drop(values);
    assert_eq!(DROPS.load(Ordering::SeqCst), 11);
    println!("trait-objects:20:56:11");
}
