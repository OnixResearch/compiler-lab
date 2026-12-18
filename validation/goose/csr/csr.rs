const OFFSETS: [u32; 7] = [0, 2, 4, 7, 9, 11, 12];
const TARGETS: [u32; 12] = [1, 2, 0, 2, 0, 1, 3, 2, 4, 3, 5, 4];

fn main() {
    let bump = std::env::args()
        .nth(1)
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(0)
        % 3;
    let t0 = std::time::Instant::now();
    let mut total = 0u64;
    for _ in 0..100_000_000 {
        let mut sum = 0u32;
        for v in 0..6u32 {
            let start = OFFSETS[v as usize] as usize;
            let end = OFFSETS[v as usize + 1] as usize;
            for &target in &TARGETS[start..end] {
                sum += v * 10 + target + bump;
            }
        }
        total += sum as u64;
    }
    let ns = t0.elapsed().as_nanos();
    println!("{}:{}:{}", total, TARGETS.len(), ns);
}
