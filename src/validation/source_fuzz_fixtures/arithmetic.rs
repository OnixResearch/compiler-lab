fn fold(values: &[i64]) -> i64 {
    values.iter().fold(3, |sum, value| sum.wrapping_add(*value).rotate_left(2))
}
fn main() {
    let values = [0, 1, 7, 19, 31];
    let _ = fold(&values) ^ 42;
}
