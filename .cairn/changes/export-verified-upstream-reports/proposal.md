# Export a verified standalone upstream issue packet

## Why

The [C/C++ reducer](../../../docs/workflows.md#reduce-a-failed-case) already exports source, commands and reproduction evidence. [Rust regression validation](../../../docs/validation.md#regression-and-corpus) rechecks selected predicates and prepares `bug-report.txt`. Neither path verifies arbitrary languages or failures.

## What Changes

Define one local packet format for supported C, C++, Rust and CLIF predicates. Reuse the current checks. Separate reproducible evidence, controls and unsupported investigations.

## Impact

A reviewer can reproduce a specific observation without compiler-lab internals. The [bisection proposal](../bisect-compiler-regressions/proposal.md) can use the same frozen predicate.

## Out of Scope

No automatic issue creation, network upload, public artifact, compiler culpability claim or universal translation of predicates.
