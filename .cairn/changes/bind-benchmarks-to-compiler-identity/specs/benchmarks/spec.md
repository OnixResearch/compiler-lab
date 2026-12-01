# Bind benchmark comparisons to the selected compiler

## ADDED Requirements

### Requirement: Compare like compiler workloads
r[benchmarks.tool_identity]

The default comparison MUST withhold the percentage unless the resolved compiler paths and executable digests match.

#### Scenario: Same driver

- GIVEN both rows use the same resolved compiler and workload.
- WHEN the baseline comparison runs.
- THEN the rows remain eligible for a numerical comparison.

#### Scenario: Same name and different driver

- GIVEN the name c++ selects Clang in the baseline and GCC in the current run.
- WHEN the default comparison runs.
- THEN it reports the compiler difference without a percentage.

#### Scenario: Missing digest

- GIVEN either row lacks the selected compiler digest.
- WHEN the comparison runs.
- THEN it withholds the percentage and identifies the absent evidence.

### Requirement: Declare an intentional compiler change
r[benchmarks.cross_compiler]

A comparison across different known compilers MUST record both identities and proceed only with an explicit user choice.

#### Scenario: Intentional comparison

- GIVEN both compiler identities exist and all other compatibility checks pass.
- WHEN the operator explicitly selects a cross-compiler comparison.
- THEN the report identifies the choice and the two compilers.

#### Scenario: Other incompatibility

- GIVEN the cache policies also differ.
- WHEN the operator selects a cross-compiler comparison.
- THEN the report still withholds the percentage.
