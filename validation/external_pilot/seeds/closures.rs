fn sorted(values: &mut [i32]) {
    values.sort_by(|left, right| right.cmp(left));
}
fn main() {
    let mut values = [4, 1, 3];
    sorted(&mut values);
    println!("{:?}", values);
}
