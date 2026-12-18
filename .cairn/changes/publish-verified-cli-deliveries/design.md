# Publish verified CLI deliveries

## Decisions

Start with Ubuntu 22.04 x86_64 GNU and macOS 15 arm64. Document libc or system library floors and optional host compiler needs separately.

## Rejected Alternatives

Do not equate a cross-build with execution on the named host.

## Verification

Keep build and clean-host receipts with release checksums. Use the [doctor contract](../probe-lanes-with-doctor/proposal.md) for image lanes.

## Risks and Limits

A newer stable compiler or base image can invalidate previous evidence.
