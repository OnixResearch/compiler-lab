# Isolate native candidate checks on Linux hosts

## Why

The [candidate runner](../../../src/native_candidate/isolation.rs) offers Darwin isolation and an Apple-hosted ARM64 Linux guest. Neither choice provides a boundary on a Linux host.

## What Changes

Add an explicit Linux host mode for assembly, inspection, and execution. Start with AArch64 Linux ELF and the existing candidate ABI.

## Impact

CI can evaluate an external candidate on a supported Linux host. The report identifies the actual boundary, target, limits, and admission result.

## Out of Scope

No other instruction set, general compiler sandbox, or claim that process timeouts provide isolation.
