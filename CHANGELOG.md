# Changelog

## Unreleased

- Add pinned devenv and flake inputs with lock files.
- Share the Rust toolchain and project-local Cargo and Rustup state across both development shells.
- Add the Nix package, app, formatter, unit checks, and installed CLI smoke check.
- Add devenv check and smoke tasks, test commands, and direnv integration.
- Add a self-test command that compiles compiler-lab through its own compiler adapters.
- Compare deterministic probes across rustc optimization levels and selected Rust backends.
- Preserve source snapshots, compiler evidence, and daemon worker logs for self-test runs.
- Separate ra-jit preparation from the verified comparison build.
- Distinguish compiler setup timeouts from unavailable toolchains.
- Add coverage-guided integer campaigns with live LLVM counters and retained replay bundles.
- Change retained cases and preserve parent links and source coverage gains.
- Add bounded failure reduction with strict defect identity and reference checks.
- Reduce supported guided failures automatically without changing the campaign failure result.
- Add isolated nested, thread, and uncaught panic checks to each self-test compiler build.
- Make schema 4 self-test reports include numeric acceptance, panic evidence, storage limits, and cleanup status.
- Stream large LLVM exports to files without the diagnostic pipe limit.
- Add run-size and free-space limits to coverage, guided campaigns, and self-tests.
- Stop child process groups at storage limits without a compiler-defect classification.
- Remove owned temporary profiles and build targets while preserving cases, evidence, and executables.
- Preserve partial results and report storage stops and cleanup failures.
- Record a bounded campaign and retained-case comparisons across Cranelift releases.
- Add cg-clif and cg-gcc Rust candidates with matched LLVM references.
- Pin the nightly, GCC backend, patched libgccjit, and GCC standard library sysroot in Nix.
- Add Core Wasm output and explicit Wasmtime Cranelift and Winch workers.
- Preserve backend, sysroot, compiler, and module identities in command evidence.
- Add wasm and all lanes with replay and reduction support.
- Make schema 3 probes record Wasm results and unsupported panic checks.
- Signal each child process group at most once during timeout or storage cleanup.
- Replace per-case LLVM profile merges and exports with direct worker counters and Rust source-entry evaluation.
- Cache coverage mappings by binary BLAKE3 hash and profile ABI version.
- Use dense region IDs and checksum-protected bitsets for guided case selection.
- Preserve LLVM counter expressions, macro expansions, skipped regions, and generic instantiation counts.
- Keep complete LLVM reports through the coverage command.
- Make schema 4 guided reports preserve feedback evidence, cache provenance, and stage timing.
- Reuse instrumented builds across campaigns with complete input identities, atomic publication, bounded storage, and independent run copies.
- Use BLAKE3 for application identities and retain MD5 for LLVM protocol references.
- Add a C differential lane that compares C at O0 with the integer model and C at O2 with O0.
- Select the C compiler with `--c-compiler` and preserve `case.c` in bundles.
- Keep missing C compilers and C compile failures as observations.
- Add `validate snapshots capture` and `validate snapshots diff` with schema 1 MIR snapshots.
- Compare MIR snapshots by function and ignore const-evaluation duplicates.
- Reject unknown snapshot fields and unsupported snapshot schema versions.
- Add exact LLVM source-entry parity checks for isolated workers and source fixtures on Linux and macOS.
- Add a `validate` command family for compiler state, semantics, diagnostics, memory, and targets.
- Compare ordered source revisions with clean and retained Cargo state and private compiler daemons.
- Emit MIR with `-Zvalidate-mir` and optional optimized execution and debug-assertion compiler checks.
- Execute semantic fixtures or a pinned upstream bootstrap suite through an exact Rust checkout.
- Export and repeat saved failures with exact ICE or assertion predicates, latest-nightly checks, and optional bisection.
- Compare check, build, and test outcomes for a pinned project corpus with BLAKE3 tree identities.
- Inspect breakpoints, stack frames, and local values through the LLDB Python SB API.
- Compile syntax-aware source mutations with explicit corpus identities and failure contracts.
- Check memory validity with Miri or AddressSanitizer before native compiler comparisons.
- Compile and execute an explicit target through Wasmtime, an emulator, the host, or a dedicated SSH endpoint.
- Add the pinned validation toolchain, validation shell, and native validation and debugger checks.
- Add backend selection to source revisions and MIR executable comparisons.
- Add a matrix command that runs revisions, MIR, conformance, and corpus checks across Rust backends.
- Add a Linux matrix check for the cg-gcc backend.

## 0.1.0

- Add a deterministic integer case generator with Rust and CLIF output.
- Compare the model, Cranelift interpreter, three native optimization modes, and two rustc optimization levels.
- Add optional ra-jit and rustd adapters with explicit compiler evidence.
- Preserve failure bundles, source snapshots, command output, and replay configuration.
- Bound process output and stop Unix process groups at timeout.
- Collect Cranelift compiler coverage through cargo-llvm-cov and LLVM JSON export.
