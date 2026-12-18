# Export campaign results as JUnit XML and SARIF

## Decisions

Validate the report schema, final outcome, result count and counter totals before output. Use report order and case index for stable names. Use one JUnit testcase per case. Use recorded case precedence for its terminal element. Include each observation in the case detail.

Use SARIF 2.1.0 rules for recorded finding classes. Emit separate results for failed observations and invocation notifications for unresolved observations and tool errors. Preserve case-only outcomes too. Keep all case totals, including passes, in run properties. An empty result array alone does not mean success.

Use typed integer input. Write full decimal strings for seeds and output words in portable properties. Use format serializers, not string interpolation. Encode XML-forbidden control characters reversibly and mark the encoding.

## Rejected Alternatives

Do not tail `campaign-cases.jsonl` or infer finality from its length. Do not derive a source line from a seed, bundle path or diagnostic cluster.

## Verification

Parse each output with its own reader. Check case totals against the input. Test valid and invalid locations, unresolved cases and a mixed case.

## Risks and Limits

CI viewers differ in their treatment of skips and notifications. Preserve the original outcome name independently of the viewer category. Apply the [disclosure policy](../../../docs/results.md#share-evidence) before distribution.
