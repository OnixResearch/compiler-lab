# Review unsafe operations at their trust boundaries

## Decisions

Group sites by boundary, including executable JIT memory, pointer and ABI conversions, process control, and coverage counters. For each operation, cite the checks or ownership rules that make it valid.

Use `SAFETY:` at blocks and `# Safety` on public unsafe functions. Document exceptions for generated or external material separately. Fix a missing invariant before describing the operation as valid.

## Rejected Alternatives

A blanket lint suppression or repeated generic assurance does not explain lifetimes, bounds, initialization, or an FFI contract.

## Verification

Exercise the relevant JIT lifetime, ABI, and process tests on their supported hosts. Use Clippy to reject an undocumented new block under the selected review policy.

### Source inventory

- `src/engine.rs`: executable memory release and byte view, two ABI conversions, and two native call forms. The private function pointer types are ABI declarations, not operations. `src/engine/` has no unsafe operations.
- `src/coverage_runtime.rs`: compiler-rt FFI declarations, section queries and record reads, dump flag setup, and atomic counter loads. `src/main.rs` calls the setup APIs before replay or worker execution.
- `src/process.rs`: Unix child status observation with `WNOWAIT`, group cleanup while the leader PID remains reserved, and file status flag calls on owned pipe descriptors. The lifecycle model checks cleanup before reap.
- Clippy checks compiled user-written sites. Generated fixture text and external macro expansions do not count toward the inventory.

### Platform checks

- The CI matrix checks x86-64 Linux and arm64 macOS with default cfgs and with `cfg(coverage)` for Clippy. The matrix runs the JIT, Unix process, and lifecycle tests on both hosts.
- Linux CI also runs an instrumented format-11 counter test with a concurrent Rust worker. The pinned Rust compiler emits atomic updates for source coverage. Other instrumentation modes do not establish that guarantee.
- The existing `coverage-parity` Nix check compares direct counters with LLVM source coverage data. The new lint control does not substitute for either runtime check.

## Risks and Limits

Platform-specific sites might not compile in the default job. Record the target and the check that exercises each such boundary.
