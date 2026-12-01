# Build the exported package in CI

## Decisions

Use `nix build .#compiler-lab --no-link --print-out-paths`. Nix selects the host system. Keep `nix/package.nix` as the owner of package checks.

## Rejected Alternatives

Do not add a nested `packages.default` output to accommodate the incorrect selector. A hard-coded system would also defeat the matrix.

## Verification

Resolve the new selector with `nix build --offline --dry-run --no-link .#compiler-lab` after setup. Build the package on each runner and retain the command status.

## Risks and Limits

A dry run checks attribute selection only. Only the actual build exercises the package checks. A build or test failure must still fail the job.
