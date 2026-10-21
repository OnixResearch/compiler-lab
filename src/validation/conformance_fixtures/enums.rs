enum Value {
    Empty,
    Pair(u64, i64),
    Buffer([u8; 17]),
}

#[inline(never)]
fn evaluate(value: Value) -> i64 {
    match value {
        Value::Empty => 3,
        Value::Pair(left, right) => left as i64 + right,
        Value::Buffer(bytes) => bytes.iter().map(|&byte| byte as i64).sum(),
    }
}

fn main() {
    let values = [
        evaluate(std::hint::black_box(Value::Empty)),
        evaluate(std::hint::black_box(Value::Pair(19, -7))),
        evaluate(std::hint::black_box(Value::Buffer([2; 17]))),
    ];
    assert_eq!(values, [3, 12, 34]);
    let niche = Some(Box::new(41_u64));
    assert_eq!(niche.as_deref(), Some(&41));
    assert!(Option::<Box<u64>>::None.is_none());
    println!("enums:3:12:34:41");
}
