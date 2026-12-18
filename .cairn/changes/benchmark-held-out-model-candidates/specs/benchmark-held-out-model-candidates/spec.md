# Compare frozen candidates on a held-out leaderboard

## ADDED Requirements

### Requirement: Bind entries to one experiment
r[heldout_board.lock]

A cell MUST lock corpus, splits, input identities, target, tools, model conditions, baseline, and budgets before submission. A different lock MUST NOT enter the same comparison.

#### Scenario: Shared partition

- GIVEN two entrants use separate ledgers for the same lock.
- WHEN the scorer checks their score identities and scheduled groups.
- THEN both use the same private workload and denominator.

#### Scenario: Different tool

- GIVEN the baseline compiler digest changes without a new lock.
- WHEN the scorer checks the cell.
- THEN it refuses comparison under that lock.

### Requirement: Gate ranking on frozen private correctness
r[heldout_board.selection]

The scorer MUST freeze first and final selections before private scoring. It MUST retain failures and exclude incomplete or incorrect entries from performance ranks.

#### Scenario: Repair within budget

- GIVEN the first source fails and the final source passes with one public feedback call.
- WHEN the scorer closes the locked schedule.
- THEN it reports both outcomes and the call count without crediting the first source.

#### Scenario: Fast public overfit

- GIVEN a small candidate passes public feedback but fails a private output.
- WHEN the scorer builds the final table.
- THEN the failure counts in the denominator and receives no size or time rank.

### Requirement: Compare complete artifacts on one ABI
r[heldout_board.baseline]

The scorer MUST bind both correct callable images to the same host, ABI, features, and named Clang `-O2` policy. Size MUST cover the same admitted byte boundary.

#### Scenario: Complete pair

- GIVEN both images pass the same private checks and contain all constants in their admitted spans.
- WHEN the scorer compares sizes.
- THEN it counts both complete spans without harness or object headers.

#### Scenario: Incomplete baseline

- GIVEN the Clang artifact refers to an external helper.
- WHEN the scorer checks its span.
- THEN it refuses the baseline comparison instead of omitting helper bytes.

### Requirement: Keep the clock and call count outside the candidate
r[heldout_board.timing]

A timing rank MUST use repeated matched batches under an independent supervisor. It MUST report raw sample variation, interval method, and measured overhead.

#### Scenario: Valid paired samples

- GIVEN both correct images finish every supervised batch.
- WHEN the scorer summarizes the paired samples.
- THEN it records the ratio, dispersion, and interval for the declared host and scope.

#### Scenario: Untrusted timing

- GIVEN only runner telemetry or an unverified completion count is available.
- WHEN the scorer prepares performance results.
- THEN it marks time unavailable and gives no time rank.

### Requirement: Rebuild the decision without a generator
r[heldout_board.replay]

Replay MUST verify the lock and retained artifacts, recheck frozen submissions, and rebuild ranks from bound evidence without generation, feedback, or selection.

#### Scenario: Closed comparison

- GIVEN the complete evaluator-only bundle and matching tools are available.
- WHEN the operator replays the cell.
- THEN the scorer checks the same first and final identities without opening a new attempt.

#### Scenario: Changed source

- GIVEN a retained source differs from its sealed digest.
- WHEN the operator requests replay.
- THEN the scorer reports identity mismatch and withholds the affected rank.
