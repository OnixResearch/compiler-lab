trait Fold {
    fn fold(self, other: Self) -> Self;
}

impl Fold for u64 {
    fn fold(self, other: Self) -> Self { self.wrapping_mul(3).wrapping_add(other) }
}

impl Fold for (i32, i32) {
    fn fold(self, other: Self) -> Self { (self.0 + other.0, self.1 - other.1) }
}

#[inline(never)]
fn reduce<T: Fold + Copy, const N: usize>(items: [T; N]) -> T {
    let mut result = items[0];
    for item in &items[1..] { result = result.fold(*item); }
    result
}

fn main() {
    assert_eq!(reduce(std::hint::black_box([2_u64, 5, 7])), 40);
    assert_eq!(reduce(std::hint::black_box([(2, 9), (5, 3), (7, 1)])), (14, 5));
    println!("generics:40:14:5");
}
