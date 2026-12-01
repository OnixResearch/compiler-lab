# Bind benchmark comparisons to the selected compiler

## Why

Two C++ benchmark runs used the command name `c++`. One resolved to Clang 21.1.8. The other resolved to GCC 15.2.0. The report recorded distinct executable hashes but marked both optimization rows `compared`.

## What Changes

Compare the resolved compiler identity before reporting a latency change. Compare different known compilers only if the user selects that comparison explicitly.

## Impact

`src/benchmark.rs` owns the identity capture, compatibility decision, and comparison rows. `docs/benchmarking.md` describes their meaning.

## Out of Scope

Do not compare whole reports byte for byte. Different timings and source revisions are normal. Keep all other workload and host checks.
