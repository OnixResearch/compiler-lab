fn classify(value: i32) -> &'static str {
    match value {
        0 => "zero",
        1..=9 => "small",
        other if other == 10 => "ten",
        _ => "large",
    }
}
fn main() { println!("{}", classify(4)); }
