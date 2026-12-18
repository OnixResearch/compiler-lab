# Use one source for the current package version

## Why

The [README](../../../README.md#contribute-and-deliver) says 0.1.0. The [Cargo manifest](../../../Cargo.toml) and [release guide](../../../docs/releasing.md) identify 0.1.1.

## What Changes

Use the Cargo package version for current delivery claims. Replace unnecessary copies of the current number with a link to the manifest.

## Impact

Readers can distinguish the installed CLI version, the current package version, a historical release, and a report schema.

## Out of Scope

No package version bump. Do not change schema identifiers, historical changelog headings, or external compiler versions.
