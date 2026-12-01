# Check floating-point records across the C ABI

## Decisions

Declare `Float4` and `Float5` as records of four and five distinct named `f32` fields. Use the matching C `float` declarations and Rust `repr(C)`. Bind the interface, sizes, alignment, field offsets, target, and compiler identities to the report. Keep the integer manifest unchanged.

Use `carry4(Float4) -> Float4` and `carry5(Float5) -> Float5`. Run C caller to Rust callee and Rust caller to C callee with the ABI Cafe harness. Check the argument and return fields against the profile values. Keep each function result in its direction.

For the labeled wrong-field control, use distinct finite bit patterns and the same ABI on both sides. Exchange two returned fields. Compare the fields by their binary32 encodings and name the first difference. A build or link failure cannot satisfy this control.

## Rejected Alternatives

Another all-integer aggregate does not exercise the homogeneous floating-point classification. Changing a parameter type on only one side would make the control unsuitable.

## Verification

Check both functions in both directions. Both must pass. Reject a missing result. Reject the wrong-field control after execution, with the expected and observed field values.

## Risks and Limits

A passing run shows interoperability for the recorded values and toolchain only. It does not show which registers the callee used.
