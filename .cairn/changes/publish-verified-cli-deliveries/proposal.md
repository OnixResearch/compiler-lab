# Publish verified CLI deliveries

## Why

[Release guidance](../../../docs/releasing.md) describes local builds. Existing flake packages are not public native releases.

## What Changes

Publish only target artifacts that pass their own delivery checks. See the [contract](specs/publish-verified-cli-deliveries/spec.md), [design](design.md), and [tasks](tasks.md).

## Impact

Users can select an archive or a Linux image by platform and digest.

## Out of Scope

No universal binary or compiler portability claim.
