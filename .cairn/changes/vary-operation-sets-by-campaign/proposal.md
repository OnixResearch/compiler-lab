# Vary operation sets by campaign

## Why

The [campaign loop](../../../src/lab.rs#L2454-L2493) varies the case seed within a generation profile. The [schema 2 sampler](../../../src/case.rs#L1379-L1428) selects branch arms and loop operations from fixed tables. Neither setting records an allowed operation set for a whole campaign.

## What Changes

Add an opt-in swarm policy for scalar-v2. Freeze one explicit operation subset before the first trial. Keep the subset with each retained case. Compare several subsets against a full-set control at equal cost.

## Impact

Extend campaign configuration, generation, guided mutation, replay, and reduction. Keep the original sampler and seed streams when the policy is absent. Do not change retained campaign records.

## Out of Scope

Do not equate an allowed operation with an executed operation. Do not promise more defects, greater compiler coverage, or faster runs.
