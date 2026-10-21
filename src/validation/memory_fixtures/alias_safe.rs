fn main() {
    let mut values = vec![1_i64, 2, 3, 4];
    {
        let (left, right) = values.split_at_mut(2);
        left[0] += right[0];
        right[1] += left[1];
    }
    let first = &mut values[0];
    *first *= 3;
    println!("{}:{}:{}:{}", values[0], values[1], values[2], values[3]);
}
