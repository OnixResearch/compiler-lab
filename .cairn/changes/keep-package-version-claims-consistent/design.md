# Use one source for the current package version

## Decisions

Check the Cargo-built executable with `--version`. Compare its package name and version with Cargo metadata. Document how to read the version of an installed executable.

Keep a limited list of current-version claims that cannot use links. Check those values at release time. Historical examples must identify their release.

## Rejected Alternatives

A global text replacement would corrupt historical evidence and independent schema versions.

## Verification

Exercise the release check against a matching executable and an identified stale version. Open the release instructions from the README.

## Risks and Limits

An older installed binary can report a different version from the checkout. The check must identify which artifact it inspected.
