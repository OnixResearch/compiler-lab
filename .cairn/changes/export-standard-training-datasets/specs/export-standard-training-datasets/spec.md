# Export Parquet teacher data and public evaluation prompts

## ADDED Requirements

### Requirement: Preserve the frozen tree partition
r[portable_dataset.tree]

The converter MUST use verified tree identities and the existing structural split. It MUST NOT regenerate cases, teacher labels, or private inputs.

#### Scenario: Repeated group

- GIVEN two constants produce distinct programs in one structural group.
- WHEN the converter reads the records in reverse order.
- THEN both semantic identities retain their split and sorted output order.

#### Scenario: Invalid record

- GIVEN a report entry lacks its record or names the wrong group.
- WHEN the converter checks the inventory.
- THEN it refuses publication and identifies the invalid entry locally.

### Requirement: Read the same data with two standard readers
r[portable_dataset.schema]

The release MUST declare typed Parquet schemas and a local Hugging Face Datasets layout. Both readers MUST recover the same identities, unsigned words, and labels.

#### Scenario: Exact values

- GIVEN a training program contains `2^64 - 1` and a retained artifact contains zero and 255 bytes.
- WHEN Arrow and Datasets load the training split offline.
- THEN both preserve the unsigned type, values, byte sequence, and canonical semantic digest.

#### Scenario: Label mismatch

- GIVEN a training record names a byte digest that differs from `final.bin`.
- WHEN the converter prepares the release.
- THEN it refuses the label and publishes no partial release.

### Requirement: Keep public prompts separate from private evidence
r[portable_dataset.disclosure]

The converter MUST publish only approved fields. Prompts MUST exclude sample inputs and teacher labels. Evaluation rows MUST exclude hidden references and links to answers.

#### Scenario: Private markers

- GIVEN a tree contains private scored pairs, checker seeds, evaluator paths, and unknown nested metadata.
- WHEN the converter writes both public configurations.
- THEN no such data occurs in files, columns, prompts, metadata, or the card.

#### Scenario: Crossed boundary

- GIVEN a declared artifact path resolves inside evaluator storage.
- WHEN the converter validates its allowed input paths.
- THEN it refuses the path before it reads private data.

### Requirement: Preserve byte overlap without an answer lookup
r[portable_dataset.overlap]

The converter MUST preserve all three overlap states and their counts without changing group membership. Public evaluation rows MUST NOT identify a matching training answer.

#### Scenario: Known match

- GIVEN the tree records a verified comparable byte match.
- WHEN the converter exports the evaluation annotation.
- THEN the status is `seen` without a matching row ID or byte digest.

#### Scenario: Insufficient evidence

- GIVEN no training configuration matches the evaluation configuration.
- WHEN the converter exports the status.
- THEN the status remains `unknown`, not `unseen`.
