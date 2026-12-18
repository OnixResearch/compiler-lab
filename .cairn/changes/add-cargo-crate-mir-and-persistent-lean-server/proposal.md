# Proposal: Add Whole-Crate Cargo MIR Exporter and Persistent Lean 4 Worker Server

## Why
Live Wave 40 dogfooding of `compiler-lab validate vein-equiv --emit-mir` showed standalone `rustc --crate-type lib` fails on multi-module workspace files (`use crate::...`), and per-invocation `lean` subprocesses pay a ~1-2s `import Std.Tactic.BVDecide` cold start.

## What Changes
- Extend `validate vein-equiv --emit-mir` with `--manifest-path <Cargo.toml> [-p <crate>]` invoking `cargo rustc --lib -- --emit=mir` to export monomorphized, trait-resolved MIR JSON matching `vein-core::extract::mir_bridge::parse_mir_json` for whole crates.
- Add `compiler-lab serve` persistent Lean 4 worker daemon holding a pre-loaded `Std.Tactic.BVDecide` environment across JSON-RPC/JSONL proof audit requests (<30ms per proof, strict 3-axiom check).
- Wire automatic Tier 2 Kani harness execution (`--kani-manifest`) and Tier 3 `vermilion` escalation into `validate vein-equiv`.
