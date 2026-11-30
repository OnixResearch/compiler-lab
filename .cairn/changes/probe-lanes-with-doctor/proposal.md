# Probe lanes with doctor

## Why

[Capability discovery](../../../src/capability.rs) checks PATH. It does not execute a tool or verify a lane.

## What Changes

Add doctor as a separate host diagnostic. Keep capabilities schema 1 passive. See the [contract](specs/probe-lanes-with-doctor/spec.md), [design](design.md), and [tasks](tasks.md).

## Impact

Users and schedulers can distinguish a missing tool from a broken compiler or runtime.

## Out of Scope

No installs, upgrades, benchmark campaigns, or proof claims.
