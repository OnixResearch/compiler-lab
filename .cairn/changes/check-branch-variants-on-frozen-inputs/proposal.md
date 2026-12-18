# Check branch variants on a frozen input set

## Why

The lab records [which arms the reference evaluator takes](../../../docs/validation.md#semantic-trace-and-input-witnesses). [Equivalence modulo inputs](https://people.inf.ethz.ch/suz/emi/index.html) uses that information to test two different programs that must agree on specified inputs. It does not need a general rewrite theorem.

## What Changes

Freeze the inputs before mutation. Change the operation or immediate in one branch arm that no frozen row takes. Compare the original and variant on the same backends and retain any disagreement.

## Impact

A program pair tests compiler behavior under a source change without a change to the expected observation on the frozen rows. A separate report distinguishes invalid mutations from compiler discrepancies.

## Out of Scope

One branch arm per variant. No equivalence claim for other inputs, no arbitrary source edits, no step deletion, and no change to the default generator.
