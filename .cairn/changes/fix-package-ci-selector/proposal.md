# Build the exported package in CI

## Why

The package job in `.github/workflows/protocols.yml` selects `.#packages.default`. An offline dry run rejected that attribute. The same dry run resolved `.#compiler-lab`.

## What Changes

Select `.#compiler-lab` in the package job. Keep the sandbox build, its library tests, and the existing Linux and macOS matrix.

## Impact

The pull request check reaches the derivation that `flake.nix` exports as `packages.<system>.compiler-lab`.

## Out of Scope

Do not add a flake alias or change package contents, test selection, or runner platforms.
