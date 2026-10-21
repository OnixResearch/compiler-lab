fn classify(value: i64) -> i64 {
    match value {
        i64::MIN => 11,
        -8..=-1 => value.wrapping_neg(),
        0 => 17,
        1..=8 => value.wrapping_mul(value),
        _ => value.rotate_left(7),
    }
}

fn main() {
    let values = [i64::MIN, -8, -1, 0, 1, 8, i64::MAX];
    let checksum = values.into_iter().map(classify).fold(0_i64, i64::wrapping_add);
    assert_eq!(checksum, 37);
    println!("control-flow:{checksum}");
}
