# Check Mantle rebuilds after one dependency changes

## Decisions

Select the baseline and candidate by exact source and executable digests. Bind each to its own setup, original report contract, and any explicit contract correction. Never apply the [historical contract patch](../../../nix/mantle-report-contracts.patch) to another revision by assumption. Keep tool failures and report refusal separate from product differences.

Use the existing validation phase on x86-64 Linux with the documented namespace prerequisites. Use separate run-local stores for the two revisions. In each, build a binary that prints a local dependency value. Let the old library return 41 and the edited library return 42. Change only that source file, not the caller or lockfile.

Rebuild with the original state, then with empty state. Run direct Cargo in a fresh target directory on the same edited sources. Compare exit status and exact output to the frozen expectation for each product. Retain product digests for identity. Do not use executable byte equality across different build recipes as the output check.

## Rejected Alternatives

A valid plan, prefetch, or native build report does not exercise the resulting binary. Two builds from empty state cannot expose stale reuse.

## Verification

Keep the old binary for a negative control. Substitute it for the warm product of the edited workspace and verify that the output check rejects 41. Retain sources, edit, commands, reports, products, and observed outputs for replay.

## Risks and Limits

Missing source objects, unsupported report contracts, and missing namespace support can stop a run. They do not show that the dependency cache works or fails.
