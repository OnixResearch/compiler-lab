# Run documentation contracts against the current CLI

## Decisions

Move the checks that launch the CLI into a named target under `tests/`. Use `env!("CARGO_BIN_EXE_compiler-lab")` there. Update `.github/workflows/docs.yml` to run that target and the remaining in-process documentation checks.

## Rejected Alternatives

An extra debug build would serve the default target directory. It would still leave local subprocess tests dependent on that path and on the order of earlier commands.

## Verification

Run the docs commands from a clean checkout with a new `CARGO_TARGET_DIR`. Then repeat with an unusable old CLI in the default target directory. Both runs must use the Cargo-selected binary.

## Risks and Limits

An integration test cannot access private CLI parser types. Leave those assertions in the unit suite. Preserve test selection when the workflow filter changes.
