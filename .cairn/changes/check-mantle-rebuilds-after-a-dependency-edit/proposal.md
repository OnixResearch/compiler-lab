# Check Mantle rebuilds after one dependency changes

## Why

The [Mantle adapter](../../../docs/build-systems.md#mantle) tests a pinned producer. Mantle maintainers need the same independent output check for the revision under review. A successful build can still return a product from before a dependency edit.

## What Changes

Add a candidate-revision profile to the existing adapter. Run a small workspace with one local library edit. Compare the retained-state build, a clean build, and direct Cargo after that edit.

## Impact

The lab supplies the workspace, tool identities, output checks, and replay instructions. Mantle owns the cache policy and any upstream regression fix. The existing pinned profile keeps its original meaning.

## Out of Scope

One Linux workspace and one dependency edit. No general cache proof, remote store, change to the default Mantle pins, or shared cache removal.
