# Compare inferred scalar rewrites on held-out cases

## Decisions

Start with add, multiply, and XOR over two word inputs. Pin Ruler, the grammar, the emitter, and both corpora. Split by structural family before discovery. Keep the two inspected examples as regression cases, not new held-out evidence.

Use the same term-node cost, tie order, extraction limits, and checker budget for the competing strategies. Compare learned and fixed rules with the same egglog schedule. Record discovery cost separately. For an equivalence claim, check both directions on the exact emitted modules with pinned Alive2.

## Rejected Alternatives

Counting a successful extraction or pair check alone would reward an unchanged term. Changing the rule set after inspecting a scored case would invalidate the split.

## Verification

Retain each source, candidate, rule set, cost, and checker receipt. Run a sound cancellation and a deliberately wrong rule through the same pipeline. A completed experiment with no checked wins is a valid result.

## Risks and Limits

The LLVM emitter remains trusted. Model agreement on sampled inputs can reject bad candidates, but cannot certify them. A missing tool or an exhausted budget gives no win.
