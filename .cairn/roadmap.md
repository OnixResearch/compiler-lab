# Compiler-lab roadmap changes

This roadmap describes planned work, not shipped capabilities. Each change has a proposal, design, specification, and open implementation and verification tasks.

## First three changes

1. [Export verified upstream reports](changes/export-verified-upstream-reports/proposal.md). Reuse standalone reductions. Share only reviewed evidence that reproduces the selected failure.
2. [Isolate native candidates on Linux hosts](changes/isolate-linux-native-candidates/proposal.md). Establish this boundary before CI executes untrusted Linux candidates.
3. [Generate floating-point cases](changes/generate-floating-point-cases/proposal.md). Start with seeded binary32 cases, an independent oracle, replay, and reduction. Keep fusion and NaN policies explicit.

## Core, delivery, and operations

- [Separate core and validation profiles](changes/separate-core-and-validation-profiles/proposal.md). Measure build cost and distinguish runnable commands from blocked gate records.
- [Publish verified CLI deliveries](changes/publish-verified-cli-deliveries/proposal.md). Test stable Rust and the declared minimum. Verify native archives and a common-lane Linux image.
- [Probe lanes with doctor](changes/probe-lanes-with-doctor/proposal.md). Distinguish tool discovery from a successful local comparison.
- [Isolate Linux campaign workers](changes/isolate-linux-campaign-workers/proposal.md). Cover compilation and execution under a worker policy distinct from candidate admission.
- [Protect CI bootstrap and publication](changes/harden-ci-bootstrap-and-publication/proposal.md). Pin Actions, authenticate the installer, and limit write access to trusted jobs.
- [Audit and update dependencies](changes/audit-and-update-dependencies/proposal.md). Check locked dependencies and review updates and exceptions.
- [Keep package version claims consistent](changes/keep-package-version-claims-consistent/proposal.md). Bind current delivery claims to the Cargo package version.
- [Review unsafe boundary invariants](changes/review-unsafe-boundary-invariants/proposal.md). Check the assumptions at owned JIT, FFI, process, and coverage boundaries.
- [Teach a first reduced miscompile](changes/teach-first-reduced-miscompile/proposal.md). Use a named control and keep detailed lane contracts in the reference.

## Program generation and execution

- [Generate explicit SIMD cases](changes/generate-explicit-simd-cases/proposal.md). Compare vector results with a scalar oracle. Keep auto-vectorization evidence separate.
- [Generate calls and ABI cases](changes/generate-call-and-abi-cases/proposal.md). Exercise actual function boundaries, aggregate values, and register pressure.
- [Generate defined alias cases](changes/generate-defined-alias-cases/proposal.md). Check overlapping accesses without undefined language behavior.
- [Extend integer width coverage](changes/extend-integer-width-coverage/proposal.md). Preserve narrow operations and distinguish full 128-bit state from wide intermediate arithmetic.
- [Execute target cases with QEMU](changes/execute-target-cases-with-qemu/proposal.md). Record real cross-target execution, including a big-endian witness.
- [Vary operation sets by campaign](changes/vary-operation-sets-by-campaign/proposal.md). Preserve each swarm mask in generation, replay, and reduction.

## Results and upstream triage

- [Export campaign CI reports](changes/export-campaign-ci-reports/proposal.md). Project completed results into JUnit and SARIF without turning incomplete evidence into a pass.
- [Bisect compiler regressions](changes/bisect-compiler-regressions/proposal.md). Establish the same predicate at the endpoints before a revision search.
- [Group reduced failures across runs](changes/group-reduced-failures-across-runs/proposal.md). Treat clusters as evidence for triage, not proof of a common cause.
- [Store campaign history in SQLite](changes/store-campaign-history-in-sqlite/proposal.md). Import versioned report evidence without replacing it.
- [Render the campaign dashboard](changes/render-campaign-dashboard/proposal.md). Show lane outcomes, reduced witnesses, and trends only for comparable runs.

## Research and integrations

- [Export standard training datasets](changes/export-standard-training-datasets/proposal.md). Preserve structural splits and keep private score inputs outside public exports.
- [Benchmark held-out model candidates](changes/benchmark-held-out-model-candidates/proposal.md). Check correctness before cost and compare matched baselines with variation.
- [Admit Linux model targets](changes/admit-linux-model-targets/proposal.md). Distinguish teacher export, mnemonic round trips, artifact admission, and isolated execution.
- [Return reduced public counterexamples](changes/return-reduced-public-counterexamples/proposal.md). Preserve attempt budgets and private final scores.
- [Publish a downstream campaign Action](changes/publish-downstream-campaign-action/proposal.md). Separate read-only campaigns from trusted issue publication.
- [Exercise Case semantics with libFuzzer](changes/exercise-case-semantics-with-libfuzzer/proposal.md). Verify the local target and OSS-Fuzz acceptance separately.
- [Serve local research requests](changes/serve-local-research-requests/proposal.md). Use a versioned local JSON-RPC contract and a Python client.
