fn main() {
    let mut root = 0u8;
    let to = &mut root as *mut u8;
    unsafe {
        *to = 1;
    }
    let from = &root as *const u8;
    let observed = unsafe { *from };
    unsafe {
        *to = 2;
    }
    println!("{observed}:{root}");
}
