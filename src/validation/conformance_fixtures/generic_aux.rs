pub trait Combine {
    fn combine(self, other: Self) -> Self;
}
impl Combine for u64 {
    fn combine(self, other: Self) -> Self { self * 3 + other }
}
#[inline(never)]
pub fn fold<T: Combine + Copy>(values: &[T]) -> T {
    let mut result = values[0];
    for value in &values[1..] { result = result.combine(*value); }
    result
}
#[inline(never)]
pub fn array<T: Copy, const N: usize>(value: T) -> [T; N] { [value; N] }
