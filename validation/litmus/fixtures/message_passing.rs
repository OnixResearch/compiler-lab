use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

fn main() {
    let data = Arc::new(AtomicUsize::new(0));
    let flag = Arc::new(AtomicBool::new(false));
    let writer_data = Arc::clone(&data);
    let writer_flag = Arc::clone(&flag);
    let writer = thread::spawn(move || {
        writer_data.store(42, Ordering::Relaxed);
        writer_flag.store(true, Ordering::Release);
    });
    while !flag.load(Ordering::Acquire) {
        std::hint::spin_loop();
    }
    let value = data.load(Ordering::Relaxed);
    writer.join().unwrap();
    println!("{value}");
}
