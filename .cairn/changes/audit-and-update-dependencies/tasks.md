# Tasks

## Phase 1: Implementation

- [x] [serial] Schedule daily scans and run the same locked gate on pull requests. Verify a fresh remote sync even when the database commit stays unchanged. r[deps.audit]
- [x] [serial] Store exceptions in a reviewed policy file. Reject wildcards and silent renewal. r[deps.exceptions]
- [x] [serial] Configure both update ecosystems. Keep reviewer approval and mandatory checks on the protected branch. r[deps.updates]

## Phase 2: Verification

- [x] [serial] Test stale refresh evidence, network failure, lock drift, and an affected transitive crate. r[deps.audit]
- [x] [serial] Test expiry at the exact UTC boundary and verify unrelated advisories still fail. r[deps.exceptions]
- [x] [serial] Inspect sample Cargo and Actions update diffs. Reject stale lockfiles, mutable pins, and unattended merges. r[deps.updates]

Twelve local controls passed, including sample Cargo and Actions update diffs.
The branch settings file is ready. A maintainer must apply it. The hosted audit did not run.

## Local update policy

`.github/dependabot.yml` configures the cargo and github-actions ecosystems.
Both entries run weekly at the repository root with a bounded open pull request count.
The configuration sets no merge key and no external code execution.

`.github/ci/branch-protection.json` holds the exact `main` settings and the two `gh api` commands that apply them.
The settings need one approving review, dismiss a stale review, and need the last push approval.
The bypass lists for users, teams, and apps are empty.
Admins do not bypass the rules. Auto-merge stays off.

The required checks are the five job names of the dependency workflow.
`nix/check-dependency-advisories.py policy` derives those names from the workflow and compares them with the file.
The same command rejects a mutable `target-branch`, a non-weekly schedule, and an allowed external code execution.

The `pins` check keeps immutable Git revisions and full Actions SHAs.
It runs on every pull request, including an update proposal.
A mutable ref fails that required check, so the branch rule blocks the merge.
The `policy` check is also a required check.
A change that weakens a rule fails the check on its own pull request.

## Local verification

`python3 nix/check-dependency-advisories.py policy --controls` passed.
It accepted ten refusals.
The cases are one ecosystem, a daily schedule, an unattended merge, and external code execution.
The other cases are no approval, a stale approval, an app bypass, an admin bypass, auto-merge, and a missing check.
`python3 nix/check-dependency-advisories.py pins` passed.
`python3 .github/ci/check_policy.py` passed for ten workflows and three action definitions.

Later checks:

```sh
python3 -m unittest tests.test_dependency_advisories
```

The twelve-test suite passed. It covers sample Cargo and Actions update diffs.
No Dependabot pull request arrived for inspection. No hosted audit ran.
