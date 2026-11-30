# Audit and update dependencies

## Decisions

Use a pinned cargo-audit release. Refresh RustSec on pull requests and daily even without source changes. Record database commit and successful upstream refresh time.

Let Dependabot propose weekly Cargo and GitHub Actions pull requests on the default branch. Keep one human approval, the dependency checks, and no auto-merge. Store the exact settings in [.github/ci/branch-protection.json](../../../.github/ci/branch-protection.json). Check the settings and the update schedule with `nix/check-dependency-advisories.py policy`.

## Rejected Alternatives

A cached scan without refresh evidence cannot establish current advisory status. An auto-merge rule would let an unattended update bypass review. An app bypass list would let a bot approve its own proposal.

## Verification

Use controlled advisory, stale database, expired exception, and mutable Actions pin cases. Use the policy controls for a daily schedule, an unattended merge, a missing approval, an app bypass, and a missing required check.

## Risks and Limits

Audit results cover known advisories, not all defects. A lockfile update can raise the minimum compiler version.
