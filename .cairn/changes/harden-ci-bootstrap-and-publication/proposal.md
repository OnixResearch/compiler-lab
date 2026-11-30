# Harden CI bootstrap and publication

## Why

[Build-system CI](../../../.github/workflows/build-system.yml) executes a downloaded installer. Its build matrix also holds release write permission.

## What Changes

Separate bootstrap integrity, action identity, release authority, and issue authority. See the [contract](specs/harden-ci-bootstrap-and-publication/spec.md), [design](design.md), and [tasks](tasks.md).

## Impact

[Campaign jobs](../../../.github/workflows/campaign.yml) lose issue authority during builds. Private evidence remains private.

## Out of Scope

Do not publish private sources or raw private evidence as public release assets.
