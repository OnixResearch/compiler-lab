# Check Octet compiler facts across rustc revisions

## Why

[Octet #19](https://github.com/OnixResearch/octet/issues/19) needs a versioned compiler fact exchange. [Octet #23](https://github.com/OnixResearch/octet/issues/23) needs evidence for compiler upgrades. A successful build does not show whether a collector still reports a required call.

## What Changes

Use one retained Cargo fixture for the lab extractor and the Octet collector. Compare a supported baseline and a proposed compiler revision against the same declared facts. Return a small report that isolates each missing or changed observation.

## Impact

Octet owns policy expectations and its upgrade decision. The lab supplies inputs, comparison, and replay evidence. Neither product needs to load compiler objects from the other toolchain.

## Out of Scope

No shared compiler driver, automatic toolchain promotion, proof of purity, or replacement for Octet policy checks.
