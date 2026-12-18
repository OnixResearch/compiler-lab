# Group reduced failures across campaigns

## Decisions

Use a versioned shape description per supported reduction format. Keep operation kinds, widths, order, control-flow edges and memory effects. Ignore local names, formatting, paths and seed labels. Preserve exact source and predicate separately. Compare full canonical fields after a digest lookup. Unsupported shapes remain unclassified.

Record the compiler, target, backend, effective optimization mode, and predicate outcome for each measured configuration of the reduced input. Do not equate an untested mode with a pass. Compare only compatible profiles. Keep differing versions visible across runs.

A pass receipt must bind the reduced input, compiler build, pipeline, named pass occurrence and predicate. For example, consecutive pipeline cut points can witness a transition on that input. A list of enabled passes, an optimization level or a diagnostic keyword cannot identify the pass. Keep base groups available when pass evidence is absent.

## Rejected Alternatives

Do not merge solely by symptom digest, reduced byte hash, seed or free-text pass name. Do not split an existing campaign or rewrite its groups.

## Verification

Compare independently named reductions from two runs. Vary shape, mode, predicate and pass evidence one at a time and inspect group membership.

## Risks and Limits

Different defects can share structure and behavior. One defect can yield several shapes. A witnessed pass boundary describes the observation, not the root cause.
