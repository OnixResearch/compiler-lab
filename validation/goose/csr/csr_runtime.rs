use std::{env, fs};

fn main() {
    let path = env::args()
        .nth(1)
        .unwrap_or_else(|| "validation/goose/csr/csr_input.txt".to_owned());
    let text = fs::read_to_string(&path).expect("read the CSR input");
    let mut values = text
        .split_whitespace()
        .map(|value| value.parse::<u32>().expect("parse a CSR value"));
    let mut offsets = [0u32; 7];
    for slot in &mut offsets {
        *slot = values.next().expect("offset");
    }
    let mut targets = [0u32; 12];
    for slot in &mut targets {
        *slot = values.next().expect("target");
    }
    let t0 = std::time::Instant::now();
    let mut total = 0u64;
    for _ in 0..100_000_000 {
        let mut sum = 0u32;
        for v in 0..6u32 {
            let start = offsets[v as usize] as usize;
            let end = offsets[v as usize + 1] as usize;
            for &target in &targets[start..end] {
                sum += v * 10 + target;
            }
        }
        total += sum as u64;
    }
    let ns = t0.elapsed().as_nanos();
    println!("{}:{}:{}", total, targets.len(), ns);
}
