fn main() {
    let mut values = [7u8, 11, 13];
    let pointer = values.as_mut_ptr();
    let shifted = pointer.map_addr(|address| address + 2);
    let value = unsafe { shifted.read() };
    println!("{value}");
}
