use compiler_lab::case::Case;
use std::fmt;

mod reference;

pub const MAX_BYTES: usize = 64 * 1024;
pub const TARGET: &str = "case_semantics";

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Rejected,
    Match,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Mismatch {
    pub control: bool,
    pub schema: u32,
    pub seed: u64,
    pub row: usize,
    // Zero denotes the return value. Output words start at one.
    pub column: usize,
    pub actual: Option<u64>,
    pub reference: Option<u64>,
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = if self.control { "wrong-result-control" } else { "semantic-mismatch" };
        write!(f, "{label}: target={TARGET} schema={} seed={} row={} column={} actual={:?} reference={:?}",
            self.schema, self.seed, self.row, self.column, self.actual, self.reference)
    }
}

pub fn check(bytes: &[u8], control: bool) -> Result<Outcome, Mismatch> {
    if bytes.len() > MAX_BYTES {
        return Ok(Outcome::Rejected);
    }
    let Ok(case) = serde_json::from_slice::<Case>(bytes) else {
        return Ok(Outcome::Rejected);
    };
    if case.validate().is_err() {
        return Ok(Outcome::Rejected);
    }
    let mut actual = case.expected();
    let reference = reference::evaluate(&case);
    if control {
        // Change a return word after evaluation. Do not change the oracle or bypass the comparison.
        if let Some(first) = actual.first_mut() {
            *first ^= 1;
        }
    }
    let stride = case.output_stride();
    for index in 0..actual.len().max(reference.len()) {
        let actual = actual.get(index).copied();
        let reference = reference.get(index).copied();
        if actual != reference {
            return Err(Mismatch {
                control,
                schema: case.schema,
                seed: case.seed,
                row: index / stride,
                column: index % stride,
                actual,
                reference,
            });
        }
    }
    Ok(Outcome::Match)
}
