# Contribute to compiler-lab

[Project overview](README.md) · [Documentation](docs/index.md) · [Development checks](docs/development.md)

Contributions must preserve reproducible compiler comparisons and explicit evidence boundaries.
Keep changes focused on one problem.
Separate compiler observations, model results, proof acceptance, and resource failures.

## Prepare the environment

Follow [setup and first run](docs/getting-started.md).
Use the pinned Rust toolchain and keep dependency lockfiles with the source.
Read the [architecture guide](docs/architecture.md) before changes to evaluation, compiler adapters, process control, or evidence formats.

Optional tools need their own setup.
A missing tool or unsupported platform does not count as successful verification.
Do not replace a requested compiler or checker with a different tool to get a pass.

## Report a defect

First follow [failure diagnosis](docs/results.md#triage-a-failure).
For a reproducible report, include:

- The exact command, exit code, source revision, OS, architecture, and toolchain.
- The expected behavior and observed result.
- The complete replay bundle or validation output, with its compiler and checker identities.
- Reference outcomes and the relevant failure classification.
- A reproduction command that writes a new output directory.
- A reduced bundle when the [reducer supports the failure](docs/workflows.md#reduce-a-failed-case).

State whether the result comes from a deliberate control, an imported trace, or an actual compiler execution.
A mismatch is not automatically a confirmed upstream compiler defect.
Review source, paths, and logs before public distribution.
Use the [evidence privacy guidance](docs/results.md#share-evidence) for sensitive inputs.

## Submit a focused change

1. Describe the problem, current behavior, and intended result.
2. Reuse existing module boundaries and error classifications.
3. Update affected callers when an interface changes.
4. Add tests for observable behavior, boundaries, transitions, or error handling when needed.
5. Execute the changed CLI path and inspect its structured report.
6. Update the relevant guide and the `Unreleased` section in [CHANGELOG.md](CHANGELOG.md).

Keep unrelated refactors and dependency updates separate.
Do not suppress failures or weaken reference checks to make a comparison pass.
Controls must retain their declared expected outcomes.
Saved source, configuration, compiler, and proof identities must remain consistent.

Defer new lanes until the generator audit gates pass and the CI checks on `main` are green.
Batch wording-only changes separately from generator and harness work.

## Verify the change

Use the combined development checks:

```sh
devenv tasks run lab:check
devenv tasks run lab:smoke
```

The [development guide](docs/development.md#run-project-checks) lists individual commands and optional checks.
Tests alone do not show an operational CLI workflow.
Retain the command, selected inputs, output path, exit code, and relevant report outcome from an actual run.

For documentation changes, check local links, heading anchors, shell syntax, and CLI option placement.
Execute any changed setup or tutorial path that your environment supports.
State optional checks that did not execute and their missing prerequisites.
Do not describe an ignored test or absent workflow as a pass.

## Provide review evidence

A change description must identify:

- The user-visible behavior or documentation that changes.
- The commands and scenarios that you actually execute.
- The report outcomes and expected negative controls.
- Any platform, resource, private-input, or external-tool limits.
- The documentation and changelog updates.

Keep build caches, local tools, credentials, and run artifacts outside source-only changes.
Preserve third-party notices and explain redistribution conditions for new external inputs.
This project does not define a separate contributor agreement in this document.
Read the [MIT](LICENSE-MIT) and [Apache-2.0](LICENSE-APACHE) license terms before a contribution.
For project delivery, follow the [handoff and release guide](docs/releasing.md).
