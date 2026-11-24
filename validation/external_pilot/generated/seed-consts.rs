const fn twice(value: u32) -> u32 { value << 1 }
const DOUBLE: u32 = twice(21);
fn main() { println!("{}", DOUBLE); }
