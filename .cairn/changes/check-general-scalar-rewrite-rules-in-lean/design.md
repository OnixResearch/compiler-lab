# Check general scalar rewrite theorems in Lean

## Decisions

Bind the rule identifier to its formal operations, width, binders, side conditions, and observation contract. For the first rule, state that XOR of x with y twice equals x for all BitVec 64 inputs. Freeze the elaborated proposition and its import closure before receiving a proof.

Check the proof of that exact declaration with pinned Lean. Enforce the declared axiom allowlist and reject sorryAx or new axioms. Run the official export and independent replay when the selected proof profile calls for both. Record each tool and export digest. A cached receipt does not replace a fresh check.

## Rejected Alternatives

A matching theorem name or successful tactic search does not establish that the theorem has the frozen type. Random input tests do not quantify over all words.

## Verification

Accept a proof of the frozen cancellation rule. Refuse a theorem with an extra hypothesis that y is zero. Refuse a proof with an admitted axiom. Report a missing mandatory checker separately from a logical refutation.

## Risks and Limits

The theorem proves the specified source model. Applying it to a program needs matching side conditions and observations. The formalization itself remains part of the trust boundary.
