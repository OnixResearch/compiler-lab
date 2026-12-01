# Store campaign history in a derived SQLite database

## Why

The [final report and partial journal](../../../docs/results.md#campaign-reports) preserve individual runs. Neither file provides queries across compiler builds.

## What Changes

Index immutable evidence in a rebuildable local SQLite database. Supply scoped queries for case rates, coverage and measured run time.

## Impact

The [dashboard](../render-campaign-dashboard/proposal.md) can consume versioned query results. Campaign execution and replay do not depend on SQLite.

## Out of Scope

No replacement for JSON, live write path for campaigns, public service or change to the SQLite validation lane.
