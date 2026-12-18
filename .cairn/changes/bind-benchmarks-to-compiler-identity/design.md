# Bind benchmark comparisons to the selected compiler

## Decisions

Bind each external compiler row to the identity of its selected driver. Use the resolved path and BLAKE3 digest, not the command name or version banner. Exclude probe times from the identity.

If identity evidence is absent or differs, withhold the percentage and name the reason. An explicit cross-compiler option may accept different known identities. Record that choice and both identities in the report. The option must not excuse absent evidence or other incompatibilities.

## Rejected Alternatives

A command name identifies a lookup, not its result. Comparing every identity in the report would also reject a row when only an unrelated tool changes.

## Verification

Repeat a cold C++ comparison with the same compiler. Then change only the PATH resolution of `c++` from Clang to GCC. Check the report, percentages, and exit status with and without the explicit option.

## Risks and Limits

A wrapper hash identifies the observed executable, not its entire toolchain. Do not claim that all dependencies or build inputs match.
