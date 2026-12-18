fn fold(values: &[i64]) -> i64 {
    values.iter().fold(0, |sum, value| sum.wrapping_add(*value).rotate_left(2))
}
fn main() {
    let values = [1, 3, 5, 7];
    println!("{}", fold(&values) ^ 9);
}
