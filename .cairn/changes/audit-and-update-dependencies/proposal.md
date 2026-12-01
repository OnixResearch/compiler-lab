# Audit and update dependencies

## Why

[Cargo.lock](../../../Cargo.lock) records the dependency set. A fixed resolution does not show whether a new advisory affects it.

## What Changes

Add a locked RustSec advisory gate and weekly update proposals for Cargo and GitHub Actions. See the [contract](specs/audit-and-update-dependencies/spec.md), [design](design.md), and [tasks](tasks.md).

## Impact

Update reviews use the [toolchain matrix](../publish-verified-cli-deliveries/proposal.md) and [Actions pin policy](../harden-ci-bootstrap-and-publication/proposal.md).

## Out of Scope

No unattended merges or automatic advisory suppression.
