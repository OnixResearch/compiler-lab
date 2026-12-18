# Render static campaign pages and a local history dashboard

## Why

The [result contract](../../../docs/results.md#campaign-reports) exposes ordered cases but separates failure bundles from campaign counts. The [coverage workflow](../../../docs/coverage.md#export-a-fixed-campaign) records scope and denominators outside that report.

## What Changes

Render a static page for each final campaign. Show lane counts and the reduced source beside both sides of its comparison. Add a separate local history index.

## Impact

The single-run page needs no history database. The trend view depends on [SQLite history](../store-campaign-history-in-sqlite/proposal.md). Both views depend on the [evidence disclosure rules](../../../docs/results.md#share-evidence).

## Out of Scope

No hosted dashboard, JavaScript service, CI publisher, reduction, compiler invocation or automatic disclosure.
