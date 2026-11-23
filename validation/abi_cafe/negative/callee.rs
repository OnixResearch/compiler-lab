#[repr(C)]
pub struct Pair {
    pub a: u64,
    pub b: u64,
}

#[no_mangle]
pub extern "C" fn sum_pair(pair: Pair) -> u64 {
    pair.a + pair.b + 1
}
