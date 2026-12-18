# Check Mantle rebuilds after one dependency changes

## ADDED Requirements

### Requirement: Check the actual candidate with isolated state
r[mantle_dep.candidate]

Each run MUST identify the selected Mantle source, executable, report contract, workspace, and toolchain. Baseline and candidate state MUST remain separate.

#### Scenario: Candidate producer

- GIVEN a supported candidate and its setup match their recorded identities.
- WHEN the adapter starts validation.
- THEN it uses that candidate executable and a fresh private state directory.

#### Scenario: Wrong executable

- GIVEN the candidate setup resolves to a different executable digest.
- WHEN the runner checks setup.
- THEN it refuses that run without substituting the baseline.

#### Scenario: Prefetch only

- GIVEN prefetch succeeds but realization cannot run.
- WHEN the report records the stages.
- THEN it names the missing prerequisite and does not report a successful rebuild.

### Requirement: Compare executed products after the edit
r[mantle_dep.edited_product]

The warm Mantle build, clean Mantle build, and fresh Cargo build MUST run the edited input and match its expected output and exit status.

#### Scenario: Dependency change

- GIVEN the initial binary prints 41.
- WHEN only the dependency changes to return 42.
- THEN all three edited products must exit successfully and print 42.

#### Scenario: Stale warm product

- GIVEN the clean and Cargo products print 42 but the warm product prints 41.
- WHEN the runner compares the observations.
- THEN it reports the stale result and retains the workspace, edit, and commands for replay.
