# Run documentation contracts against the current CLI

## Why

The docs job uses `cargo test --bin compiler-lab` with the `documented_` filter. Its build plan contains the test harness, not the standalone CLI.

Some tests in `src/docs_contract.rs` start `target/debug/compiler-lab`. A clean checkout does not contain that binary.

## What Changes

Run the CLI subprocess contracts as integration tests. Use the Cargo executable path for that target. Keep the parser-only checks in the binary unit suite.

## Impact

The docs job tests the current source revision. It needs no separate build or default target directory.

## Out of Scope

Keep the existing contract assertions and pinned tools. Do not replace CLI execution with a text search or run unrelated compiler suites.
