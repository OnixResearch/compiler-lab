#[inline(never)]
pub extern "C" fn generated(mut x: u64, y: u64) -> u64 {
    x = x.wrapping_add(y ^ 11400714819323198485u64);
    x = x.wrapping_mul(y ^ 15485907386658061715u64);
    x = x ^ (y ^ 11936128518282651045u64);
    x ^ y.rotate_left(17)
}

fn main() {
    let bytes = std::env::args().nth(1).unwrap().into_bytes();
    let bytes: [u8; 4] = bytes.try_into().unwrap();
    let inputs: &[[u64; 2]] = &[
        [0u64, 0u64],
        [1u64, 2u64],
        [18446744073709551615u64, 17u64],
        [9223372036854775808u64, 18446744073709551615u64],
        [81985529216486895u64, 18364758544493064720u64],
    ];
    let mut rows: Vec<u64> = inputs.iter().map(|&[a,b]| generated(std::hint::black_box(a), std::hint::black_box(b))).collect();
    rows[0] ^= 1;
    let witness = u32::from_ne_bytes(bytes);
    println!("{{\"rows\":{:?},\"witness\":{witness}}}", rows);
}
