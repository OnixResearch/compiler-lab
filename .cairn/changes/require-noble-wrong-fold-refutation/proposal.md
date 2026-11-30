# Accept only a checker refutation for the Noble wrong fold

## Why

`validation/egglog_noble/run.py` accepts the wrong fold when the pair outcome differs from `pass`. An absent report gives `None`. Neither an absent report nor an `unverified` result establishes a refutation.

## What Changes

Read the structured checker verdict for the wrong pair. Accept the negative control only when the pair report records failure and its checker records a refutation.

## Impact

The Noble pilot receipt and exit status distinguish a rejected fold from a checker that did not decide the relation.

## Out of Scope

Keep the existing positive pair checks, graph comparisons, and trust limits. This change does not extend the rules or the Alive2 input domain.
