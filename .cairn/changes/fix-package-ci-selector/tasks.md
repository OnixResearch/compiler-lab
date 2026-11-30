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
