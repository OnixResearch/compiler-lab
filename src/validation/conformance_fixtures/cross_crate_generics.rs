use generic_aux::{Combine, array, fold};
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pair(i64, i64);
impl Combine for Pair {
    fn combine(self, other: Self) -> Self { Pair(self.0 + other.0, self.1 ^ other.1) }
}
fn main() {
    assert_eq!(fold(&std::hint::black_box([2_u64, 5, 7])), 40);
    assert_eq!(fold(&std::hint::black_box([Pair(2, 9), Pair(5, 3), Pair(7, 1)])), Pair(14, 11));
    assert_eq!(array::<_, 3>(std::hint::black_box(Pair(4, 8))), [Pair(4, 8); 3]);
    println!("cross-crate-generics:40:14:11:3");
}
