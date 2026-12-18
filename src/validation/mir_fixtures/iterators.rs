fn checksum(values: &mut [u32]) -> u32 {
    for (index, value) in values.iter_mut().enumerate() {
        *value = value.wrapping_add(index as u32).rotate_left(index as u32);
    }
    values.iter().copied().fold(0, u32::wrapping_add)
}

fn main() {
    let mut empty = [];
    assert_eq!(checksum(&mut empty), 0);
    let mut values = [u32::MAX, 0, 1, 7];
    let result = checksum(&mut values);
    assert_eq!(values, [u32::MAX, 2, 12, 80]);
    assert_eq!(result, 93);
    let result: Result<u32, u32> = values.into_iter().try_fold(0_u32, |sum, value| {
        if value == 12 { Err(sum) } else { Ok(sum.wrapping_add(value)) }
    });
    assert_eq!(result, Err(1));
    println!("iterators:93:1");
}
