fn bump(values: &mut [i32]) {
    for value in values.iter_mut() {
        if *value >= 3 {
            *value <<= 1;
        }
    }
}
fn main() {
    let mut values = [1, 3, 5];
    bump(&mut values);
    println!("{:?}", values);
}
