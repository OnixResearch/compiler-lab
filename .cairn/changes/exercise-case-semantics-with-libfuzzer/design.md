# Exercise Case semantics with libFuzzer and OSS-Fuzz

## Decisions

Bound input bytes before decoding. Enforce the normal Case limits before evaluation. On supported cases, compare the evaluator with a second simple reference for the named operations. Reject unsupported operations without claiming coverage.

Start the corpus with small, redistributable scalar, switch, and buffer cases. Record schema, target name, and input bytes for a failure. Support a local replay path outside the fuzz loop.

Keep the fuzz package out of the default CLI dependency graph. Define the OSS-Fuzz build recipe and supported sanitizer configurations separately from the upstream enrollment record.

## Rejected Alternatives

Spawning arbitrary compilers for each input would make the target slow, host-dependent, and unsuitable for a bounded in-process semantic check.

## Verification

Build the target and exercise a fixed corpus within a recorded budget. A controlled wrong output must yield a saved input with a repeatable disagreement. Verify the proposed OSS-Fuzz image locally.

## Risks and Limits

A bounded corpus run is not a proof of correctness. Report configuration acceptance by OSS-Fuzz only after its project registration and first recorded run.
