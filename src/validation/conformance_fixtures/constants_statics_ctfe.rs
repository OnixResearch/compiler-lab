use std::sync::atomic::{AtomicU64, Ordering};
const fn table() -> [u64; 6] {
    let mut values = [0; 6];
    let mut index = 0;
    while index < values.len() {
        values[index] = (index as u64 + 1) * (index as u64 + 1);
        index += 1;
    }
    values
}
const TABLE: [u64; 6] = table();
const LENGTH: usize = TABLE[2] as usize;
static TEXT: &str = "static";
static COUNTER: AtomicU64 = AtomicU64::new(TABLE[5]);
fn main() {
    let bytes = [7_u8; LENGTH];
    assert_eq!(TABLE, [1, 4, 9, 16, 25, 36]);
    assert_eq!(bytes.len(), 9);
    assert_eq!(COUNTER.fetch_add(TABLE[4], Ordering::SeqCst), 36);
    assert_eq!(COUNTER.load(Ordering::SeqCst), 61);
    assert_eq!(TEXT, "static");
    println!("constants-statics-ctfe:9:36:61:static");
}
