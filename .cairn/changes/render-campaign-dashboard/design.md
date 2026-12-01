# Render static campaign pages and a local history dashboard

## Decisions

Use ordinary HTML tables and relative links. Read a final report without a database. Get each reduced source and output from retained artifacts bound to that case and observation. Keep large or incomplete captures visibly bounded. Never substitute generated source for a missing reduction.

Use static history query results for the index. Show date, run, compiler identity, workload, metric, scope and counts for each comparable series. Do not join coverage maps across revisions by filename. Provide an explicit no-history state.

Treat evidence as text, not markup, paths to trust or commands to run. Limit reads to declared regular files inside the selected evidence root. Use no external assets. A public copy needs a separate review.

## Rejected Alternatives

Do not use CI badges as the source of truth or infer coverage from pass counts.

## Verification

Open static files offline. Compare the tables with hand-counted fixtures. Inspect a missing reduction, two coverage maps and text that contains HTML.

## Risks and Limits

Private evidence can include third-party source, credentials, full paths and output. Escaping prevents markup interpretation but does not remove private data.
