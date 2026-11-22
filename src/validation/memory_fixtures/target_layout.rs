fn main() {
    let width = std::mem::size_of::<usize>() * 8;
    let endian = if cfg!(target_endian = "little") {
        "little"
    } else {
        "big"
    };
    println!("{width}:{endian}");
}
