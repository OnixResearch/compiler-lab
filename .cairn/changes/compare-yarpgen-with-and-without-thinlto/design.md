# Compare retained C++ programs with and without ThinLTO

## Decisions

Verify the retained bytes of `driver.cpp`, `func.cpp`, and `init.h` for each seed. Freeze the expected decimal checksum before compilation. Bind the actual compiler driver, linker, SDK, target, and build flags to the new report.

Use separate fresh directories for each seed and mode. Compile each source with `-O2 -std=c++17` and the same warning flags. Use `-fno-lto` for the ordinary compile and link. Use `-flto=thin` for both ThinLTO compiles and the link. Keep the ordered object digests and check for bitcode in both ThinLTO objects. Bitcode alone does not show that the link succeeded.

Execute each freshly linked binary. Compare its single decimal output with the saved checksum, not just with the other mode. Retain exact commands, input identities, exit status, and observed output. Replay from the retained sources without YARPGen. A rejected flag or missing linker cannot trigger an ordinary-build fallback.

## Rejected Alternatives

A comparison of object sizes does not test behavior. Accepting two equal outputs without the frozen checksum would miss the same wrong value in both builds.

## Verification

Run all eight seeds in both modes. Apply the existing labeled wrong-output control to each mode. Test refusal of a substituted object and an unavailable ThinLTO linker separately.

## Risks and Limits

Agreement covers the printed checksum on one target. It does not establish equality of all program state or prove that any particular cross-module transform ran.
