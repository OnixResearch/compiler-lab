use std::{env, fs};

fn signed_scale(x: u64, y: u64) -> u64 {
    #[cfg(not(fault_shift))]
    { ((x as i64) >> (y & 63)) as u64 }
    #[cfg(fault_shift)]
    { x >> (y & 63) }
}

fn mix64(x: u64, y: u64) -> u64 {
    let mut z = x.wrapping_add(y);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

fn main() {
    let input = fs::read_to_string(env::args().nth(1).expect("Input path is absent"))
        .expect("Input file is not available");
    for line in input.lines() {
        let mut fields = line.split_whitespace();
        let name = fields.next().expect("Contract name is absent");
        let x: u64 = fields.next().expect("Left input is absent").parse().expect("Invalid left input");
        let y: u64 = fields.next().expect("Right input is absent").parse().expect("Invalid right input");
        assert!(fields.next().is_none());
        let value = match name {
            "signed-scale" => signed_scale(x, y),
            "mix64" => mix64(x, y),
            _ => panic!("Unknown scalar contract"),
        };
        println!("{value}");
    }
}
