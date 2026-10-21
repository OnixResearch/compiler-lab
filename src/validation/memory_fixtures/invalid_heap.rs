fn main() {
    let values = Box::new([5_u64, 7]);
    let pointer = values.as_ptr();
    // This read is deliberately outside the allocation. It is a detector control only.
    let invalid = unsafe { pointer.add(2).read_volatile() };
    println!("{invalid}");
}
