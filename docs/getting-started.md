# Setup and first run

[Documentation index](index.md) · [Project overview](../README.md)

This guide builds compiler-lab, compares its compiler lanes, and checks successful and failed runs.
Run all commands from the repository root in the same shell.
Use a new output directory for each command.

## Contents

- [Requirements](#requirements)
- [Build with Nix](#build-with-nix)
- [Build with devenv](#build-with-devenv)
- [Build without Nix](#build-without-nix)
- [Run a first comparison](#run-a-first-comparison)
- [Generate and replay one case](#generate-and-replay-one-case).
- [Exercise a failure control](#exercise-a-failure-control).
- [Reduce a deliberate wrong result](#reduce-a-deliberate-wrong-result).
- [Select an optional environment](#select-an-optional-environment)
- [Resolve setup failures](#resolve-setup-failures)

## Requirements

| Requirement | Purpose |
| --- | --- |
| Linux or macOS | Native execution and Unix process-group control |
| Rust 1.99.0 | Build the CLI and compile Rust reference programs |
| A C compiler and linker | Link native code and execute the C comparison lane |
| Swift | Compile with `swiftc`. |
| Kotlin/JVM and Java | Compile with `kotlinc`. Execute with `java`. |
| Other language tools | Use C++, Zig 0.14, Go, javac, OCaml, GHC, or Node.js for the selected lane. |
| Network access during setup | Get pinned toolchains and Cargo dependencies |
| Free disk space | Store build products, reports, and optional toolchains |

[`rust-toolchain.toml`](../rust-toolchain.toml) selects Rust 1.99.0 with `rustfmt`, `clippy`, `rust-src`, and `llvm-tools-preview`.
[`Cargo.lock`](../Cargo.lock) fixes Rust dependency versions.
Nix and devenv offer pinned development environments, but the core CLI needs neither tool.

The flake declares AArch64 and x86-64 outputs for Linux and Darwin.
An exported output does not establish support for every optional tool on that platform.
Windows lacks the Unix process-group implementation that the CLI needs.

## Build with Nix

Use Nix with flakes support:

```sh
nix develop
cargo build --locked
```

The default shell supplies the language compilers, Bend, Rocq, F*, Git, `cargo-llvm-cov`, and `nixfmt`.
It uses the shared configuration in [`nix/dev-environment.nix`](../nix/dev-environment.nix).
The Linux shell also supplies Swift's dispatch library through `LD_LIBRARY_PATH`.

For a package build instead of an editable development build:

```sh
nix build
./result/bin/compiler-lab --help
```

You can also execute the package directly:

```sh
nix run . -- run --lane clif --cases 4
```

Package builds vendor dependencies from the lockfile and run the library tests.
The package source excludes local tools, caches, and run artifacts.

## Build with devenv

Use devenv 2.4.0 with the pinned inputs:

```sh
devenv shell
cargo build --locked
```

Both Nix shell paths store Cargo and Rustup state under `.devenv/state`.
They leave `~/.cargo` and `~/.rustup` unchanged.
The shells clear compiler wrappers and the host `LIBRARY_PATH`.
They add `.tools/bin` to `PATH`, but do not download optional daemon binaries.

For automatic shell entry, inspect [`.envrc`](../.envrc), then authorize it:

```sh
direnv allow
```

## Build without Nix

Install [rustup](https://rustup.rs/) and a C compiler with a native linker.
Then build the selected toolchain and locked dependencies:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --locked
```

Rustup reads the toolchain file from the repository.
Keep that file and `Cargo.lock` with the source.
Install each selected language compiler or runtime for comparisons without Nix.
The [tool option table](cli-reference.md#campaign-options) lists executable names and selectors.
The pinned shell supplies the supported language tools.


For the next offline build, first get the dependencies:

```sh
cargo fetch --locked
cargo build --locked --offline
```

Offline mode does not install missing compiler components or external validation tools.

## Run a first comparison

After the development build, create a unique parent directory and execute all twenty-one lanes.

```sh
mkdir -p runs
RUN_DIR="$(mktemp -d "$PWD/runs/first-comparison.XXXXXX")"
./target/debug/compiler-lab run \
  --lane all --cases 4 --seed 1 --size 24 \
  --timeout-ms 120000 --out "$RUN_DIR/comparison"
```

Success returns exit code `0` and writes `$RUN_DIR/comparison/campaign.json`.
The terminal summary ends with `Cases: 4 pass, 0 fail`.
The report records each reference and candidate result.
A default generated case contains 128 input pairs.
A four-case campaign therefore checks 512 input pairs in each selected execution mode.

The `all` lane needs Rust, C, Swift, Kotlin/JVM, and Java.
Compiler options select alternate executable paths.
Use `--lane clif` for a comparison that needs no external candidate compiler after the CLI build.

The CLI creates the child output directory.
The parent directory from `mktemp` can already exist.
Repeat the complete example to create a new parent without changes to previous evidence.
Run the next commands in the same shell so `RUN_DIR` remains available.

Read [results and evidence](results.md) for report fields, outcome classes, and failure diagnosis.

## Generate and replay one case

Create a separate bundle in the same parent directory:

```sh
./target/debug/compiler-lab generate \
  --seed 42 --size 24 --out "$RUN_DIR/case-42"
./target/debug/compiler-lab replay \
  "$RUN_DIR/case-42" --out "$RUN_DIR/replay-42"
```

Generation preserves Rust, CLIF, C, Wasm, Swift, Kotlin, input data, and configuration without execution.
Generated bundles select the CLIF lane.
Replay executes that configuration and writes new observations without changes to the original bundle.
A successful replay prints `Replay seed 42: pass`.

Continue with [backend selection, reduction, self-tests, and storage controls](workflows.md).

## Exercise a failure control

Use an intentionally absent C compiler to check failure retention without a real compiler defect.
The unique parent directory makes this control repeatable.
The CLI must return `1` and preserve a failure bundle:

```sh
mkdir -p runs
CONTROL_DIR="$(mktemp -d "$PWD/runs/unavailable-control.XXXXXX")"
control_status=0
./target/debug/compiler-lab run \
  --lane c --c-compiler "$CONTROL_DIR/missing-cc" \
  --cases 1 --seed 1 --size 3 \
  --out "$CONTROL_DIR/campaign" || control_status=$?
printf 'Control exit code: %s\n' "$control_status"
test "$control_status" -eq 1
```

The case summary includes `Cases: 0 pass, 1 fail`.
`campaign/campaign.json` records an `unavailable` observation for `c-o0`.
The lab does not execute the O2 candidate without a valid O0 reference.
The shell check accepts only the expected exit code.

Replay the preserved bundle with the same unavailable compiler configuration:

```sh
replay_status=0
./target/debug/compiler-lab replay \
  "$CONTROL_DIR/campaign/failures/case-000000-seed-1" \
  --out "$CONTROL_DIR/replay" || replay_status=$?
printf 'Replay exit code: %s\n' "$replay_status"
test "$replay_status" -eq 1
```

Replay must also return `1` and record `unavailable` in `replay/report.json`.
Both reports remain available under `CONTROL_DIR`.
This result checks environment-failure handling, not compiler correctness.
An unavailable tool is not a supported reduction target.
Read [results and evidence](results.md#triage-a-failure) before a defect report.

## Reduce a deliberate wrong result

Use the development build, Python 3, and a working native C compiler and linker.
The control uses the same C compiler in both modes. It changes the generated result only in the `-O2` path.
This is a test of the lab. It is not a compiler defect.

```sh
mkdir -p runs
CONTROL_DIR="$(mktemp -d "$PWD/runs/reduced-control.XXXXXX")"
export COMPILER_LAB_CONTROL_CC="$(command -v cc)"
LAB=./target/debug/compiler-lab
control_status=0
"$LAB" run --lane c --cases 1 --seed 1 --size 3 \
  --c-compiler "$PWD/nix/tutorial-wrong-result-cc.py" \
  --out "$CONTROL_DIR/campaign" || control_status=$?
test "$control_status" -eq 1
```

Open `campaign/failures/case-000000-seed-1/report.json` in the new directory.
The `c-o0` reference matches `expected`. The `c-o2` candidate exits successfully but returns `1` where the first expected word is `0`.
An `unavailable` result does not meet this predicate. Check [the absent compiler control](#exercise-a-failure-control) separately.

```sh
"$LAB" reduce "$CONTROL_DIR/campaign/failures/case-000000-seed-1" \
  --max-evaluations 32 --out "$CONTROL_DIR/reduced"
replay_status=0
"$LAB" replay "$CONTROL_DIR/reduced" --out "$CONTROL_DIR/replay" || replay_status=$?
test "$replay_status" -eq 1
```

The reducer keeps one input row and the same disagreement. Open `reduced/export/case.c` for the standalone source.
`reduced/export/reproduction.json` must report `verified`, with expected `[0]` and observed `[1]`.
`replay/report.json` must name `c-o0` as `pass` and `c-o2` as `mismatch`.

The [reduction reference](workflows.md#reduce-a-failed-case) lists supported predicates and the retained files.
Use [the upstream defect record](upstream-defects.md) and [failure diagnosis](results.md#triage-a-failure) to distinguish this control from a reportable compiler defect.

## Select an optional environment

| Shell | Additional purpose |
| --- | --- |
| `nix develop .#codegen` | Pinned nightly and Cranelift preview backend |
| `nix develop .#gcc` | GCC Rust backend, matching sysroot, and patched libgccjit on Linux |
| `nix develop .#validation` | Nightly compiler checks and memory tools |
| `nix develop .#build-system` | Setup dependencies for optional build-system adapters |
| `nix develop .#statement-audit` | Isolated statement-audit setup dependencies |
| `nix develop .#relax` | The pinned Relax host in `COMPILER_LAB_RELAX_HOST` on x86-64 Linux |

The `gcc` shell exists only on Linux hosts, and the `relax` shell only on x86-64 Linux.
These shells do not replace each lane's setup procedure.
See [compiler validation](validation.md), [build systems](build-systems.md), and [formal verification](formal-verification.md) for exact prerequisites.

## Resolve setup failures

| Symptom | Action |
| --- | --- |
| Output directory already exists | Select a new path. The CLI preserves existing evidence. |
| Output path is a file | Select a directory path. The error says it is not a directory at that path. |
| Output parent is a file | Select a path below a directory. The error names the parent path. |
| Offline build cannot find a dependency | Execute `cargo fetch --locked` with network access, then repeat the build. |
| Compiler result is `unavailable` | Install the requested tool and verify its selected path and toolchain. A PATH search that finds nothing names that case. So does an absent explicit path. |
| Daemon result is `unverified` | Inspect backend markers and command archives. An ordinary Cargo build does not prove daemon execution. |
| A cold compiler build exceeds its deadline | Increase `--timeout-ms` within the command's accepted range. |
| A Rust build fails while linking with lane-tool arguments | Remove lane tool directories from `PATH`. Start the development shell again. |
| Verilator reports `tool 'make' not found` | Add GNU Make to `PATH`. The `verilog-verilator-O0` and `verilog-verilator-O3` candidates then report `compiler_failure`. |
| Darwin reports `install_name_tool` not found | Check `xcrun -f install_name_tool`. Point `DEVELOPER_DIR` at a tool set that has the tool. Until then, the `chicken` lane and its native C candidates report `compiler_failure`. |
| A storage limit stops the command | Inspect the report and [storage limits](workflows.md#control-run-storage). Preserve the original evidence. |
| A storage stop names a small `free` value | Free disk space, or lower `--min-free-mib` to a value for this host. |
| An optional check is `unsupported` | Inspect its platform and proof limits. Do not treat the result as a pass. |
| A compiler option has no effect | Select the lane for that compiler. Each lane uses only its own tool options. |

For compiler defect reports, preserve the complete bundle and its recorded tool identities.
See the [development guide](development.md#report-a-defect).
