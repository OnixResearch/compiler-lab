# Count failures across all selected backends

## Decisions

Use one classification rule for the console, JSON counts, and case verdict. A failure takes precedence over an unresolved observation. Select the diagnostic from the chosen class.

If every non-pass observation is unresolved, count one unverified case. A case passes only when the existing full-pass predicate holds. Keep incomplete campaigns distinct from completed passes.

## Rejected Alternatives

Do not reorder the backends. A different lane or matrix can produce the same mix in another order. Keep the observation order as evidence.

## Verification

Use a missing driver and a driver that returns a nonzero compile status. Check both observation orders. Compare console counts with the stored case and campaign statuses.

## Risks and Limits

A case counts once even when several backends fail. Keep every backend observation so that the summary does not hide the other causes.
