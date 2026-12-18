fn total(limit: u32) -> u32 {
    let mut sum = 0;
    let mut index = 0;
    while index <= limit {
        sum += index << 1;
        index += 1;
    }
    sum
}
fn main() {
    println!("{}", total(6));
}
