# Bisect compiler regressions across versions or commits

## Decisions

Keep `validate regression --bisect`, `--bisect-start`, `--bisect-end` and the existing Rust predicate script. Preserve unavailable and invalid-trial outcomes. Use the Rust adapter for its supported nightly search. Add adapters for ordered C-family releases and explicit source commit paths with pinned build recipes. Record the compiler family, order, source ancestry, build inputs, executable identity and arguments per trial.

Freeze the program, input, expected behavior, target, phase, reference and candidate configuration. Change only the compiler under test. Repeat endpoints and trials in clean directories under declared build, time and trial limits. A good trial must execute the reference contract successfully. Only the selected predicate can mark a trial bad.

Report the last verified good and first verified bad in the supplied order. List skipped entries with reasons. Claim a transition only for adjacent verified entries under the monotonic-search assumption. A release boundary is not a commit boundary. Nonmonotonic evidence invalidates a single-transition claim.

## Rejected Alternatives

Do not treat every nonzero exit as bad or an unsupported flag as good. Do not replace the existing Rust path with generic version string comparison.

## Verification

Use a fixed version sequence with a known transition and verify each trial against an independently specified result. Include incompatible, unstable and resource-limited entries.

## Risks and Limits

Historical toolchains can be unavailable or incompatible with the target. A bounded search can return an interval without identifying a revision.
