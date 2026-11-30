# Group reduced failures across campaigns

## Why

The [existing failure groups and signatures](../../../docs/results.md#campaign-reports) summarize observations within one campaign. They can help find similar reports but cannot identify a common compiler defect.

## What Changes

Build an advisory cross-run index over reproduced reductions. Compare reduced program structure and measured optimization modes. Add a pass-specific subgroup only for a witnessed optimization pass.

## Impact

Reviewers can compare members, see why they match and inspect the original evidence. The [history index](../store-campaign-history-in-sqlite/proposal.md) can reference these groups without changing campaign JSON.

## Out of Scope

No bug IDs, unique defect counts, automatic issue matching, changes to current signature digests or mandatory optimizer instrumentation.
