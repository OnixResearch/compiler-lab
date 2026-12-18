pub fn flags(a: i32, b: i32) -> (bool, bool, bool, bool) {
    (a == b, a != b, a < b, a >= b)
}

pub fn strict(a: i32, b: i32) -> bool {
    a >= b && a <= b
}
