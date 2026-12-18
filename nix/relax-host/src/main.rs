//! A process host for the pinned Relax compiler library.
//!
//! Relax ships as a library whose command driver is `relax_compiler::cli_main`.
//! This host adds one setting before that driver runs:
//! `COMPILER_LAB_RELAX_CHECK_FIRST=1` selects Relax's check-first admission (`jit::CHECK_FIRST`).
//! An absent value or `0` keeps the library default.
//! Any other value stops the host with exit status 2, before Relax reads an input.

use std::sync::atomic::Ordering;

const CHECK_FIRST: &str = "COMPILER_LAB_RELAX_CHECK_FIRST";

fn main() {
    match std::env::var(CHECK_FIRST).as_deref() {
        Err(std::env::VarError::NotPresent) | Ok("0") => {}
        Ok("1") => relax_compiler::jit::CHECK_FIRST.store(true, Ordering::Relaxed),
        _ => {
            eprintln!("compiler-lab-relax-host: {CHECK_FIRST} must be 0 or 1");
            std::process::exit(2);
        }
    }
    // The driver reads raw program arguments itself; this list only selects Relax options.
    let arguments: Vec<String> = std::env::args_os()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let session = relax_compiler::session_from_env(&arguments);
    relax_compiler::cli_main(&session);
}
