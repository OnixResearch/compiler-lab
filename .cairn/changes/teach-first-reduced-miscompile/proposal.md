# Teach a first reproducible compiler disagreement

## Why

The [setup tutorial](../../../docs/getting-started.md) checks an absent compiler. That control explains failure retention but does not show a compiler that produces a wrong result.

## What Changes

Add a short path from a known wrong-result control to its reduced input, passing reference, and verified reproduction. Keep detailed validation profiles in a separate reference.

## Impact

A newcomer can distinguish a compiler disagreement from missing tools, a deliberate fault, and a newly discovered upstream defect.

## Out of Scope

No promise of a new upstream discovery. Do not remove prerequisite, outcome, privacy, or target restrictions to shorten the reference.
