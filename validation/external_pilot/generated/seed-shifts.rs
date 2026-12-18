fn mix(a: u32, b: u32) -> u32 {
    (a << b) ^ (a >> b)
}
fn main() {
    println!("{}", mix(9, 2));
}
