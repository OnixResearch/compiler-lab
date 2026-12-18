# Measure LLVM function bytes apart from object size

## ADDED Requirements

### Requirement: Measure the exact extent of a named function
r[function_bytes.bound_extent]

The runner MUST bind a function measurement to one defined symbol and its retained object. An absent or invalid extent MUST NOT produce a function measurement.

#### Scenario: Valid entry

- GIVEN a relocatable ELF object contains one defined function symbol for the entry.
- WHEN the runner validates its section and extent.
- THEN it records the object, section, and function sizes separately with the digest of the exact function bytes.

#### Scenario: Unknown extent

- GIVEN the function symbol is absent or has no usable extent.
- WHEN the runner measures the object.
- THEN it retains the file size and reports the function measurement as unavailable.

### Requirement: Keep object and function comparisons distinct
r[function_bytes.comparison]

The report MUST compare the same entry under compatible target settings. A change outside its extent MUST NOT count as a change to the function.

#### Scenario: Saved fixtures

- GIVEN the four pipelines produce the retained x86-64 objects.
- WHEN the runner compares the same function across those pipelines.
- THEN the object sizes differ but the function size and digest match within each fixture.

#### Scenario: Section-only change

- GIVEN a control adds data outside the entry’s executable section.
- WHEN the runner repeats the measurement.
- THEN the file size can change but the function size and digest stay fixed.

#### Scenario: Equal size with different code

- GIVEN two comparable entries have equal extents but different bytes.
- WHEN the runner compares them.
- THEN it reports equal function size and different function digests.
