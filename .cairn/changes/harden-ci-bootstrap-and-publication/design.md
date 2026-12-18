# Harden CI bootstrap and publication

## Decisions

Default workflow permissions to none. Use fresh runners across trust boundaries. Pass data, not executable scripts, across jobs.

## Rejected Alternatives

Step conditions cannot reduce the job token. A digest from the installer download endpoint does not establish independent trust.

## Verification

Exercise tampered installer bytes, mutable action tags, untrusted events, and altered evidence manifests.

## Risks and Limits

A reviewed SHA identifies code. It does not eliminate the need to review upstream changes.
