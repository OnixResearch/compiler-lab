# Tasks

## Phase 1: Implementation

- [x] [serial] Replace the selector in the package job. Keep the existing build flags and matrix. r[ci.package_target]

## Phase 2: Verification

- [x] [serial] Check that a dry run resolves the documented package name. r[ci.package_target]
- [ ] [serial] Run the package job on both native runners. Confirm that the job uses the Nix build exit status. r[ci.package_target]

The offline dry runs selected `compiler-lab-0.1.1` for `aarch64-darwin` and `x86_64-linux`.
The local macOS sandbox built the current package sources, including the new modules outside the Git index.
Nix exited 0. The library suite reported 1040 passed, 0 failed, and 17 ignored.

The package step runs the Nix command directly. Neither hosted runner ran in this check.
The Linux dry run listed 2537 derivations. Direct SSH access to the configured Linux builder failed authentication.

## Workflow text check

The package job in `.github/workflows/protocols.yml` selects `.#compiler-lab`.
The step name names the matrix value: `Build .#compiler-lab on ${{ matrix.os }} with its library tests`.
The matrix holds `ubuntu-24.04` and `macos-15`. Both runners are native.
A comment states the selector, both native runner conditions, and the Nix exit status.

The job has no later step that can mask a failed build.
The job holds no write permission. The timeout is 60 minutes.

## Later verification

```sh
nix build .#compiler-lab --no-link --print-out-paths
```

Run that command on each native runner.
The hosted package job in `.github/workflows/protocols.yml` remains the acceptance check.

## Hosted attempt

[PR 286](https://github.com/OnixResearch/compiler-lab/pull/286) holds the delivery branch.
The package jobs for `ubuntu-24.04` and `macos-15` failed before step 1.
The annotation states that recent account payments failed or the spending limit needs an increase.
The run IDs are `46511007963` and `46511027343`.
No hosted package step ran.
