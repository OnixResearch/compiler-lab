fn checked(value: u32) -> Result<u32, String> {
    if value == 0 { Err("zero".into()) } else { Ok(value << 2) }
}
fn main() {
    println!("{}", checked(3).unwrap_or(0));
    println!("{}", checked(0).unwrap_or(9));
}
