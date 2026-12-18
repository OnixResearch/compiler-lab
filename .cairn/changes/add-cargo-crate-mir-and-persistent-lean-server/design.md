# Design: Cargo Crate MIR + Hot Lean 4 Daemon

1. **Cargo Workspace MIR**: Run `cargo rustc --manifest-path <PATH> -p <CRATE> --lib -- --emit=mir` with `RUSTC_WRAPPER=""` into a private target dir, parse the emitted `.mir` file(s) via `src/validation/vein_mir.rs`, and emit deterministic `schema_version = 1` JSON.
2. **Persistent Lean 4 Worker Pool**: Spawn a bounded pool of long-lived `lean --server` / pre-compiled `.olean` workers so repeated proof audits skip `import Std.Tactic.BVDecide` cold start while still enforcing `#print axioms` strictly within `[propext, Classical.choice, Quot.sound]`.
3. **Kani / Vermilion Escalation**: Accept `--kani-manifest <JSON>` and optional Verus target flags, reporting `kani_status` and `vermilion_status` in the structured audit report.
