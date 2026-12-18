# Spec: Cargo Crate MIR & Persistent Lean Server

- `compiler-lab validate vein-equiv --emit-mir --manifest-path <Cargo.toml> -p <crate>` MUST succeed on multi-module Cargo crates with internal `crate::` imports and external dependencies.
- `compiler-lab serve` MUST reject any theorem using axioms outside `[propext, Classical.choice, Quot.sound]` identically to CLI mode.
