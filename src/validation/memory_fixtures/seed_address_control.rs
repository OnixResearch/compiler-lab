fn main() {
    let seed = std::env::var("COMPILER_LAB_MIRI_SEED")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    let block = Box::new([0u8; 8]);
    let address = block.as_ptr() as usize;
    if seed == 0 || address % 16 == 0 {
        println!("safe");
    } else {
        println!("unsafe");
        unsafe {
            std::ptr::read_volatile((address as *const u8).add(64));
        }
    }
}
