# Publish a reusable nightly compiler campaign Action

## Decisions

Pin the lab and action identities. Use the downstream repository and compiler revision in the run evidence. Store the seed, budgets, tool identities, and final report as artifacts.

Keep issue publication in a separate, trusted job. Use [cross-run failure groups](../group-reduced-failures-across-runs/proposal.md) or a recorded stable signature. An ambiguous match needs review. A partial campaign or an unavailable tool is not a new compiler defect.

## Rejected Alternatives

Copying the current operating-system issue title into another repository would collapse unrelated failures. A scheduler does not need an issue token to run compilers.

## Verification

Test a sample consumer workflow on a read-only event and a trusted scheduled event. Repeat the same verified group twice and submit a distinct group. Check the resulting issue decisions.

## Risks and Limits

Repository owners supply the schedule and permissions. Retention expiry or a missing group index must not establish a new defect.
