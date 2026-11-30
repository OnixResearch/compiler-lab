# Publish a reusable nightly compiler campaign Action

## Why

The [project workflow](../../../.github/workflows/campaign.yml) runs nightly comparisons and opens local triage issues. It does not give another compiler repository a reusable campaign interface.

## What Changes

Package a versioned GitHub Action for downstream workflows. Accept an explicit compiler artifact, lane, seed policy, and budget. Return a report location and structured outcome.

## Impact

Downstream maintainers can schedule a bounded campaign and detect new failure groups without automatic reports to an upstream compiler project.

## Out of Scope

No token with write access in a compilation job. Do not execute untrusted compiler artifacts without an admitted isolation policy.
