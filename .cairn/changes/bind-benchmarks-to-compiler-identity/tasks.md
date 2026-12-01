# Tasks

## Phase 1: Implementation

- [x] [serial] Map each measured external compiler target to its captured driver identity. r[benchmarks.tool_identity]
- [x] [serial] Check identities before calculating percentages. Expose and document the explicit cross-compiler choice. r[benchmarks.tool_identity] r[benchmarks.cross_compiler]

## Phase 2: Verification

- [x] [serial] Check equal drivers, changed resolution, and an absent digest in baseline reports. r[benchmarks.tool_identity]
- [x] [serial] Run the C++ comparison with Clang and GCC. Check the default refusal and the bounded explicit comparison. r[benchmarks.cross_compiler]

The cold C++ repeat with Clang 21.1.8 compared O0 and O2. Both rows had a percentage, and the command exited 0.
When `c++` selected GCC 15.2.0, both measurements passed. The default comparison withheld both percentages and exited 1.
With `--allow-cross-compiler`, both rows had a percentage and the report retained both executable identities.

The option did not accept an absent baseline digest or a different cache selection. Both controls exited 1 without a percentage.
The regression tests also checked a path change alone, a digest change alone, and an absent Java runtime digest.
