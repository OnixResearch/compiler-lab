mod inner {
    pub fn adjust(value: i32) -> i32 {
        if value >= 4 { value - 1 } else { value + 1 }
    }
}
fn main() { println!("{}", inner::adjust(7)); }
