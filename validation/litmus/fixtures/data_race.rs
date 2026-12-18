use std::thread;

static mut DATA: usize = 0;

fn main() {
    let writer = thread::spawn(|| unsafe {
        DATA = 1;
    });
    unsafe {
        DATA = 2;
    }
    writer.join().unwrap();
    println!("data-race-control");
}
