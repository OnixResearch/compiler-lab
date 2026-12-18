# Compare frozen candidates on a held-out leaderboard

## Decisions

1. Lock one ordered held-out corpus before submissions. Include semantic and structural identities, split rule, training inventory, teacher configurations, and byte overlap counts. Disclose the counts of seen, unseen, and unknown rows. A held-out group is not necessarily byte-unseen.
2. Keep one evaluator-owned copy of each entropy-derived score partition. Bind ordered public and private identities without distributing private inputs. Give each entrant a separate ledger under the same locked policy. Do not export new partitions per entrant.
3. Lock prompt template, model revision, decoding settings, generation limits, declared seeds, attempt budget, feedback budget, and resource limits. Record model metadata as declared, not checker evidence. Lock target triple, ABI, CPU features, OS, CPU, isolation profile, checker, tool digests, flags, wrapper, and baseline source. A changed identity starts a different cell.
4. Use the existing attempt rules. Each feedback submission costs an attempt and a call, but final submission can reuse the last source. Seal all final selections before any private result can influence another submission. Score first and final against the same private inputs. A single source can occupy both positions. Preserve all failures in the declared denominator.
5. For each position report private passes over all scheduled cases and replicates. Confirm expected returns, all buffer outputs, ABI, isolation, and any declared proof policy. Each ranked entry needs valid replay evidence. Show partial coverage and rejection reasons outside that table. Do not infer success from a feedback pass.
6. Name the baseline `clang-O2` and record the actual [Clang tool identity](../../../src/source_backend.rs). Emit a standalone C function from the same case semantics. Do not benchmark the [C program driver](../../../src/case.rs). Exclude test inputs from the function body. Use the same entry ABI, target features, private checks, artifact policy, and workload for both sides.
7. Count the admitted callable image in bytes, including in-image literals and padding. Exclude object headers, debug records, harness, and wrapper on both sides. Reject unresolved helpers or external data instead of comparing a partial function with a complete one. Retain both byte digests.
8. Do not rank the existing [runner timer](../../../src/native_candidate/runner.rs). Its `kernel_batch_cost` includes clock reads, register save and restore, and ABI comparison. Candidate code shares that process. `execution_cost` also includes launch and setup. Neither is an independent kernel clock.
9. Use a separate trusted supervisor with its own monotonic clock and protected call counter. The supervisor dispatches one call at a time and validates completion at its own return boundary. Its state, clock records, and completion channel must be inaccessible to the candidate. Check every output and ABI state against evaluator data outside candidate memory. A claimed sample or completion from candidate output cannot advance the counter. If the host cannot enforce that boundary, omit the timing rank.
10. Time identical supervised batches on the same physical host and pinned CPU. Record reset policy, batch size, clock scope, boundary costs, host load policy, and frequency settings. Name the metric supervised batch latency, not bare kernel time. Alternate baseline-first and candidate-first order across five untimed pairs and thirty timed pairs per case and replicate. Lock the input order, repetition counts, and timeout before admission. Keep all paired samples in evaluator storage.
11. Report paired baseline/candidate ratios, medians, quartiles, and replicate variation. Aggregate the median ratios with equal weight per case by geometric mean. Publish a paired 95% bootstrap interval with fixed seed and resample count in the lock. Resample complete case groups, then pairs within groups. If the interval includes one, claim no resolved baseline advantage. Reject incomplete pairs, changed hosts, or invalid telemetry without substituting zeros.
12. Each first-attempt or final performance rank needs full private correctness on the locked schedule. For size, sort by total admitted bytes on that schedule. For time, sort by decreasing aggregate baseline/candidate ratio. Show shared ranks for equal point estimates and intervals for all ranks. Retain lock, candidate sources, bytes, comparison snapshots, baseline, and raw evidence for evaluator-only replay. Replay verifies identities and recomputes the summary without new selection or generation.

## Rejected Alternatives

A best-of-many submission changes the budget after results are known. Ranking only successful cases changes the workload. Candidate-reported clocks, the minimum observed duration, and teacher byte length are not a supervised comparison with Clang.

## Verification

Use fixture assemblies and synthetic sample records for protocol tests. Exercise first-fail/final-pass, public overfit, changed partition, invalid ABI, and mismatched baseline cases. Check replay, size boundaries, interval calculation, and refusal of forged or incomplete timing. No proposal test needs a provider.

## Risks and Limits

Isolation alone does not make an in-process clock trustworthy. The new timing path needs a qualified supervisor on each host. Its overhead can dominate short functions. Keep size-only and correctness-only results available when timing is unavailable.
