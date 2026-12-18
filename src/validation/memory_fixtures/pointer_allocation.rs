fn main() {
    let mut values = Box::new([10_i64, 20, 30, 40]);
    let pointer = values.as_mut_ptr();
    // All offsets remain inside this allocation. No reference overlaps these writes.
    unsafe {
        let value = pointer.add(1).read();
        pointer.add(2).write(value + 7);
        pointer.add(3).write(pointer.read() + 2);
    }
    println!("{}:{}:{}:{}", values[0], values[1], values[2], values[3]);
}
