//! The verdict lines that a caller reads.

use std::io::Write;

/// Print one line. A closed pipe is not a failure, so a write error stops the line.
pub fn line(text: impl std::fmt::Display) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{text}");
}
