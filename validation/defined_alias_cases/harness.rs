use std::io::{self, BufRead, Read, Write};

extern "C" {
    fn alias_kernel(a: *mut u8, b: *mut u8, acc: u64) -> u64;
}

fn parse_word(row: &[u8; 17]) -> Option<u64> {
    if row[16] != b'\n' {
        return None;
    }
    let mut word = 0u64;
    for &ch in &row[..16] {
        let digit = match ch {
            b'0'..=b'9' => ch - b'0',
            b'a'..=b'f' => ch - b'a' + 10,
            _ => return None,
        };
        word = (word << 4) | u64::from(digit);
    }
    Some(word)
}

fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    let mut index = 0usize;
    let mut row = [0; 17];
    while !input.fill_buf()?.is_empty() {
        input.read_exact(&mut row)?;
        let word = parse_word(&row).ok_or(io::ErrorKind::InvalidData)?;
        let mut image = INITIAL;
        let base = image.as_mut_ptr();
        // The case validator bounds each access within this single live array.
        let result = unsafe { alias_kernel(base.add(A_BASE), base.add(B_BASE), word) };
        write!(out, "{index} {result:016x} ")?;
        for &byte in &image {
            write!(out, "{byte:02x}")?;
        }
        writeln!(out)?;
        index += 1;
    }
    out.flush()
}
