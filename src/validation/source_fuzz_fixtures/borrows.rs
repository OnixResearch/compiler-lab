fn split<'a>(values: &'a mut [u8]) -> (&'a mut [u8], &'a mut [u8]) { values.split_at_mut(2) }
fn main() {
    let mut data = [1u8, 2, 3, 4];
    let (left, right) = split(&mut data);
    left[0] = right.iter().copied().fold(0, u8::wrapping_add);
    let _ = left[1] == 2 && right[0] != 0;
}
