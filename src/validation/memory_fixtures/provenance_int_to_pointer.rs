fn main() {
    let pointer = 0x1000usize as *const u8;
    println!("{}", pointer.addr());
}
