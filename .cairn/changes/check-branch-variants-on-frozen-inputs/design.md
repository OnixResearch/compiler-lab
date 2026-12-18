# Check branch variants on a frozen input set

## Decisions

Bind the case schema, source digest, ordered inputs, buffers, observation rule, and tool settings before choosing an edit. Trace every frozen input. Choose the first eligible branch by step index and arm order. If both arms run at every branch, report no eligible variant. Do not drop a row to create an eligible arm.

Change only the operation or immediate in the selected arm. Preserve the branch condition, step count, and step order. This also preserves the number of checksum updates for [schema 2](../../../docs/architecture.md#case-schema-2). Validate both cases. Independently compute the complete model output vector for each row before any compiler comparison.

Run both cases under each selected backend with the same tool identities and flags. Compare each result with its own model result and compare the two compiled observations. Keep both case digests, the edit location, input identities, and the first differing row and word. A failed build or unusable reference is not a wrong-result verdict.

## Rejected Alternatives

Deleting an unused instruction can change the schema 2 checksum. Altering an input after inspecting a variant changes the contract. Agreement between two binaries can also hide the same wrong value.

## Verification

Use an equality branch and the frozen input `[0, 0]`. Change the untaken arm so a separate diagnostic input `[1, 0]` distinguishes the programs. Keep that row outside the equivalence claim. For the negative control, change a taken arm so a frozen output changes. The model must reject that pair before compilation.

## Risks and Limits

Some generated cases exercise both arms. Keep those cases in the total as ineligible. Matching observations establish only the specified relation on the frozen inputs.
