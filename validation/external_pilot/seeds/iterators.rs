fn evens(values: &[u32]) -> Vec<u32> {
    values.iter().copied().filter(|value| value % 2 == 0).map(|value| value << 1).collect()
}
fn main() { println!("{:?}", evens(&[1, 2, 3, 4])); }
