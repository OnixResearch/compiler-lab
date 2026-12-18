pub fn generic<T: Copy>(value: T) -> T {
    value
}

pub fn features(seed: u64, values: &[u64]) -> u64 {
    let mut total = (seed as u64);
    for value in values {
        for inner in 0..2 {
            total = total.wrapping_add(*value << inner);
        }
    }
    println!("total = {total}");
    generic(total)
}

#[cfg(test)]
mod tests {
    #[test]
    fn features_run() {
        assert_eq!(super::features(1, &[2, 3]), 16);
    }
}

// The comment mentions fn generic<T>(value: T) -> T { value } and a << b.
const NOTE: &str = "for a in b { for c in d { } } and x as u64";
