# Use one source for the current package version

## ADDED Requirements

### Requirement: Identify the current delivery
r[package_identity.claims]

Current delivery instructions MUST refer to the Cargo package version. They MUST distinguish it from historical and schema versions.

#### Scenario: Historical heading

- GIVEN the changelog names an older released version.
- WHEN the current-version check inspects the delivery guide.
- THEN the historical heading remains valid and the current claim resolves to the manifest.

### Requirement: Check the packaged executable
r[package_identity.binary]

The release check MUST compare the selected executable version with the package metadata before publication.

#### Scenario: Wrong executable

- GIVEN the executable reports another version.
- WHEN the release check compares identities.
- THEN publication stops and the diagnostic names the executable and both versions.
