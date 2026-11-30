# Probe lanes with doctor

## Decisions

Default to passive discovery. Use --probe with a named lane to select a fixed repository fixture. Use a private temporary directory and no network setup.

## Rejected Alternatives

A successful version command does not test compilation, linkage, or execution.

## Verification

Compare plain output and JSON for the same probe. Exercise a broken linker and a hanging child.

## Risks and Limits

Results describe only this host, tool path, version, and fixture.
