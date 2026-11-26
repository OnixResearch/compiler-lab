//! Fixture for the borrow, move, and drop fact extractor.

pub struct Ledger {
    pub total: u64,
}

pub fn pure_add(a: u64, b: u64) -> u64 {
    a.wrapping_add(b)
}

pub fn write_through(value: &mut u64, new: u64) {
    *value = new;
}

pub fn checked_set(ledger: &mut Ledger, value: u64) -> Result<(), &'static str> {
    if value > 100 {
        return Err("out of range");
    }
    ledger.total = value;
    Ok(())
}

pub fn caller(ledger: &mut Ledger) -> Result<(), &'static str> {
    let mut x = 0u64;
    write_through(&mut x, 5);
    checked_set(ledger, 7)
}

pub fn consume(value: String) -> usize {
    value.len()
}
