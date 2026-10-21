#![cfg_attr(target_arch = "wasm32", no_std)]

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
pub extern "C" fn target_probe(mut x: u64, y: u64) -> u64 {
    let mut index = 0u32;
    while index < 19 {
        x = x.wrapping_mul(0x9e3779b185ebca87);
        x ^= y.rotate_left(index);
        x = x.wrapping_add(u64::from(index));
        if x & 1 == 0 {
            x = x.rotate_left(13);
        } else {
            x = x.rotate_right(7);
        }
        index += 1;
    }
    x ^ y.wrapping_mul(31)
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    let inputs = [
        (0, 0),
        (1, 2),
        (u64::MAX, 17),
        (1u64 << 63, u64::MAX),
        (0x0123456789abcdef, 0xfedcba9876543210),
    ];
    print!("[");
    for (index, (x, y)) in inputs.into_iter().enumerate() {
        if index != 0 {
            print!(",");
        }
        print!("{}", target_probe(x, y));
    }
    println!("]");
}
