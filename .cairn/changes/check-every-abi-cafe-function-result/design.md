# Check each ABI Cafe function result

## Decisions

Read the expected pairs, function names, interface, and options from the pinned manifest. Check that each expected pair occurs once and reaches the check stage.

ABI Cafe supplies two ordered lists: `subtest_names` and `subtest_checks`. A result row does not name its function. Check equal lengths before pairing by position. Match each qualified name to exactly one expected function in that pair. Reject missing, extra, or duplicate names.

Check each paired result. Accept only an explicit successful result for every function and a consistent aggregate verdict. A missing list is not an empty set of successful checks. Distinguish incomplete evidence from a recorded value mismatch. Report the call direction and the missing function or result position where known.

## Rejected Alternatives

A complete list of names describes the planned interface, not the completed comparisons. The aggregate `all_passed` flag cannot supply a missing result.

## Verification

Start with the pinned two-direction report. Remove one result without changing the names or summary. Then remove both result lists. Neither copy may pass. Also check a duplicate name, an explicit failed result, and the complete report.

## Risks and Limits

The adapter relies on the pinned upstream order of names and results. Without identifiers in result rows, it cannot detect an arbitrary permutation of two identical successful results.
