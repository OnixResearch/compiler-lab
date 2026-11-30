# Check tensor rewrites under explicit shape and layout rules

## Decisions

Represent each tensor with its element type, logical dimensions, physical strides, and ownership. Freeze the existing dimension, stride, and work limits. Refuse invalid shapes or unsupported layouts before adding an equality.

Start with double transpose elimination and `(AB)^T = B^T A^T`. A transpose must map indices, not just rename dimensions. For the product rule, prove the bounded index map and match every contribution to each output modulo 2^32.

Check the extracted plan independently of the e-graph. Compare against the wide-integer oracle, retain output padding sentinels, and report scratch and copy costs separately from correctness.

## Rejected Alternatives

Square contiguous fixtures conceal index-order errors. Extending a scalar identity to floats would introduce rounding, NaN, and signed-zero obligations outside this contract.

## Verification

Multiply a 2-by-3 matrix by a 3-by-4 matrix with padded strides. Check the transposed 4-by-2 output and every padding word. Try an incorrect transpose map, an incompatible inner dimension, and a floating-point request.

## Risks and Limits

A valid graph can have a higher execution cost. Report ties and losses. The finite schedule check does not establish universal tensor compiler correctness.
