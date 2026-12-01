# Compare Noble rewrite strategies on held-out graphs

## Decisions

Use the split and budgets from [rewrite discovery](../evaluate-inferred-rewrites-on-held-out-cases/proposal.md). That change scores scalar terms. This change scores real Noble graph bundles and final machine code. Freeze the training and held-out graph families, rule sets, greedy version, source digests, target, tools, and workload before either strategy sees a scored graph.

Use the [optimization pilot](../../../docs/validation.md#retained-optimization-pilot) on its supported x86-64 Linux target. Use a new contract identity for the new graphs. Keep the original graph, both candidate graphs, certificates, and LLVM modules. Check only rules that Noble can certify. Record other proposals as unsupported.

Replay each graph certificate. Bind the producer lowering claim to each exact module. Check LLVM equivalence in both directions with pinned Alive2. Keep optimized-module checks and native observations separate.

Compare eligible machine-code bytes under identical build settings. Use the frozen timing rule only for different code. Retain ties, rejected candidates, timeouts, and search costs.

## Rejected Alternatives

The original pilot binds its graph digests. Replacing those digests in place would change the meaning of its recorded result. Fewer graph nodes do not establish faster code.

## Verification

Keep the original identity and wrong-fold controls. Exercise disjoint and overlapping families, an uncertified rule, identical code, and overlapping timing samples. Replay the same bundles without another search.

## Risks and Limits

The native stage tests concrete inputs. It cannot replace a missing LLVM relation or graph certificate. Timing evidence applies only to the recorded host and workload.
