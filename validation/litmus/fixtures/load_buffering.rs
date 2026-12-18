use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

fn main() {
    let x = Arc::new(AtomicUsize::new(0));
    let y = Arc::new(AtomicUsize::new(0));
    let first_x = Arc::clone(&x);
    let first_y = Arc::clone(&y);
    let first = thread::spawn(move || {
        let value = first_x.load(Ordering::Relaxed);
        first_y.store(1, Ordering::Relaxed);
        value
    });
    let second_x = Arc::clone(&x);
    let second_y = Arc::clone(&y);
    let second = thread::spawn(move || {
        let value = second_y.load(Ordering::Relaxed);
        second_x.store(1, Ordering::Relaxed);
        value
    });
    println!("{}{}", first.join().unwrap(), second.join().unwrap());
}
