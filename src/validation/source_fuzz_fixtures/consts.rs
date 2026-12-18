const fn square(value: usize) -> usize { value.wrapping_mul(value) }
struct Table<const N: usize>([u16; N]);
impl<const N: usize> Table<N> { fn first(&self) -> Option<u16> { self.0.first().copied() } }
fn main() { let table = Table::<{ square(2) }>([13; square(2)]); let _ = table.first(); }
