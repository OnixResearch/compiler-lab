fn flags(a: i32, b: i32) -> (bool, bool, bool, bool) {
    (a == b, a != b, a <= b, a >= b)
}
fn main() {
    println!("{:?}", flags(3, 5));
}
