# Audit and update dependencies

## Decisions

Use a pinned cargo-audit release. Refresh RustSec on pull requests and daily even without source changes. Record database commit and successful upstream refresh time.

## Rejected Alternatives

A cached scan without refresh evidence cannot establish current advisory status.

## Verification

Use controlled advisory, stale database, expired exception, and mutable Actions pin cases.

## Risks and Limits

Audit results cover known advisories, not all defects. A lockfile update can raise the minimum compiler version.
