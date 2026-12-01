# Export campaign results as JUnit XML and SARIF

## Why

The [campaign report](../../../docs/results.md#campaign-reports) records complete case results. The [scheduled wrapper](../../../nix/campaign.py) writes Markdown, not JUnit or SARIF.

## What Changes

Add two independent local projections of the same final `campaign.json`. Keep the recorded verdicts, ordered observations and evidence identities.

## Impact

CI consumers can read either file without a database, compiler or network connection. The JSON remains authoritative.

## Out of Scope

No CI publisher, workflow edits, issue creation, source scan or campaign rerun. An export does not confirm a compiler defect.
