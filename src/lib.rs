pub mod bend;
pub mod case;
pub mod case_contract;
pub mod chicken;
pub mod codegen;
pub mod coverage_map;
pub mod coverage_runtime;
pub mod datalog;
pub mod dataset;
pub mod derivation_repro;
pub mod detection;
pub mod engine;
pub mod evaluator;
pub mod fstar;
pub mod go;
pub mod haskell;
pub mod integer;
pub mod java;
pub mod javascript;
pub mod kotlin;
pub mod lean;
pub mod native_candidate;
pub mod noble_ssa;
pub mod ocaml;
pub mod process;
pub mod prolog;
pub mod rocq;
pub mod rust_backend;
pub mod semantic_trace;
pub mod silicon_qual_manifest;
pub mod source_backend;
pub mod storage;
pub mod swift;
pub mod switch;
pub mod validation;
pub mod verilog;
pub mod wasm;
pub mod zig;

/// The Rust release that every lane and protocol pins.
pub const PINNED_RUST: &str = "1.99.0";

/// The dated nightly that MIR, internal assertions, and Miri need.
pub const PINNED_NIGHTLY: &str = "nightly-2026-10-19";

#[cfg(test)]
mod pinned_rust_tests {
    /// The toolchain file selects the release that the lanes pin in code.
    #[test]
    fn toolchain_file_matches_the_pin() {
        let file = include_str!("../rust-toolchain.toml");
        assert!(
            file.contains(&format!("channel = \"{}\"", super::PINNED_RUST)),
            "rust-toolchain.toml must select the pinned Rust release"
        );
    }
}
