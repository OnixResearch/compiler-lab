# Tasks

- [x] Add `--manifest-path` and `-p/--package` Cargo crate MIR extraction to `src/validation/vein_mir.rs`.
- [x] Verify real `vein-core` MIR extraction emits valid `schema_version = 1` JSON accepted by `vein --find-algo-equiv --mir-json`.
- [x] Implement `compiler-lab serve` persistent Lean 4 worker pool with strict 3-axiom checking and <30ms warm-request latency.
- [ ] Wire live Kani differential harness execution into `validate vein-equiv --kani-manifest`.
- [x] Add CLI integration tests in `tests/vein_equiv_cli.rs` and verify `cargo clippy --tests -- -D warnings`.
