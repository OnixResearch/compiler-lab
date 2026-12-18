#[no_mangle]
pub extern "C" fn analyze(a: u64, b: u64) -> u64 {
    let c = a.wrapping_mul(3).wrapping_add(b.rotate_left(7));
    let d = c ^ (a >> 5);
    let e = d.wrapping_add(c.wrapping_mul(11));
    e.rotate_right(3) ^ b
}

fn main() {
    let mut acc = 0u64;
    for i in 0..1_000_000u64 {
        acc = acc.wrapping_add(std::hint::black_box(analyze(
            std::hint::black_box(i),
            std::hint::black_box(acc),
        )));
    }
    println!("mca:{acc}");
}
