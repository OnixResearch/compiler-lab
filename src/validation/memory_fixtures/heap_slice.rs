fn main() {
    let mut values = vec![3_i64, 5, 7, 11];
    values[1..3].copy_from_slice(&[13, 17]);
    let total: i64 = values.iter().sum();
    println!("{total}:{}:{}", values[1], values[2]);
}
