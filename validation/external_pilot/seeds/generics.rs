trait Combine: Copy { fn combine(self, rhs: Self) -> Self; }
impl Combine for u32 { fn combine(self, rhs: Self) -> Self { self.wrapping_mul(rhs).wrapping_add(1) } }
fn pair<T: Combine>(left: T, right: T) -> (T, T) { (left.combine(right), right.combine(left)) }
fn main() { let _ = pair(3u32, 11u32); }
