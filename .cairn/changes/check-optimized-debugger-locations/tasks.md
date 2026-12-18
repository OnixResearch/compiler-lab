# Tasks

## Phase 1: Implementation

- [x] [serial] Add the opt-in optimized cell and retain module, debug information, resolved locations, live hits, and inline source ancestry. r[debug_locations.attribution]
- [x] [serial] Read locals only from their attributed frames. Preserve distinct details for missing values and incorrect readable values. r[debug_locations.locals]

## Phase 2: Verification

- [x] [serial] Check direct and inline attribution, ambiguous library locations, and a denied launch. Keep the O0 check unchanged. r[debug_locations.attribution]
- [ ] [serial] Check both marked value sets on a capable host. Reject the stale second scalar and distinguish an unreadable local. r[debug_locations.locals]

The [arm64 run](../../../validation/optimized_debugger_locations/receipt.json) retains both sets of static locations. LLDB denied both launches.
On 2026-11-30, the local LLDB failed to launch `/bin/echo` with `error: executable doesn't exist: '(empty)'`.
An earlier Nix LLDB 21.1.8 probe on `/bin/echo` returned process state exited with pid 0. An ad-hoc entitled copy did the same. This retry resolved the fixture and reached the launch permission check.
That host cannot supply the live value check.
The record checks distinguish a stale scalar from an unreadable one. The live value check remains open.

### LLDB 21 retry

On 2026-11-30, the LLDB 21 builds created a target from the O2 fixture. No build started the process.
The fixture was a fresh O2 build. Both requests resolved into `hint.rs:491`, with inline call sites at fixture lines 11 and 14. The live stop count was 0.

- Nix LLDB at `/nix/store/xy2qm9abc24whzjmjwzpnsj903qbp54y-lldb-21.1.8/bin/lldb` reports `lldb version 21.1.8`. The launch failed with `process exited with status -1 (this is a non-interactive debug session, cannot get permission to debug processes.)`.
- Apple Command Line Tools LLDB at `/Library/Developer/CommandLineTools/usr/bin/lldb` reports `lldb-2100.0.17.203`. The launch failed with the same error.
- `xcrun lldb` without `DEVELOPER_DIR` failed with `error: tool 'lldb' not found`. `DEVELOPER_DIR=/Library/Developer/CommandLineTools xcrun --find lldb` selected the Command Line Tools path. The same permission error followed.
- Apple Command Line Tools `lldb-dap` reports LLVM 21.0.0 and liblldb 2100.0.17.203. The DAP `launch` response failed with the same error.
- Nix `lldb-dap` reports LLVM 21.1.8. Without a stub path it failed with `executable doesn't exist: '(empty)'`. With `LLDB_DEBUGSERVER_PATH` set to the Command Line Tools `debugserver`, it failed with the same permission error.

The harness command was:

```sh
env DEVELOPER_DIR=/Library/Developer/CommandLineTools \
  SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk \
  CC=/Library/Developer/CommandLineTools/usr/bin/clang \
  LINKER=/Library/Developer/CommandLineTools/usr/bin/clang \
  RUSTUP_HOME=$PWD/.devenv/state/rustup \
  CARGO_HOME=$PWD/.devenv/state/cargo \
  PATH=$PWD/.devenv/profile/bin:/nix/store/v3r8r9l3qmxm9sb4gsnnrhz4xcz82fl2-rustup-1.29.0/bin:$PATH \
  ./target/debug/compiler-lab validate debugger --optimized \
    --out runs/debugger-o2-lldb21 \
    --debugger /nix/store/xy2qm9abc24whzjmjwzpnsj903qbp54y-lldb-21.1.8/bin/lldb \
    --timeout-ms 60000
```

The command exited 1 and printed `Validation: unavailable`. The report records the two resolved locations, the debugger identity, the launch error, and zero checks.
`cargo test --locked --lib optimized::tests` passed 3 tests. These tests check static attribution and value verdicts. They do not launch a process.

The host denies the task port. The `system.privilege.taskport.debug` right requires interactive user authentication. The right definition sets `authenticate-user` to true and names the `_developer` group. The user is in `_developer`.
`DevToolsSecurity -status` reports `Developer mode is currently disabled`.
`DevToolsSecurity -enable` failed with `Error modifying right definition (system.privilege.taskport.debug): The authorization was denied since no user interaction was possible.`
The authd log shows error -60007 for the same right. `sudo -n true` failed with `sudo: a password is required`.
A direct Command Line Tools `debugserver` launch under a tty failed with `failed to get the task for process <pid>: this likely means the process cannot be debugged, either because it's a system process or because the process is missing the com.apple.security.get-task-allow entitlement.`
`security.mac.amfi.developer_mode_status` is 1. AMFI developer mode is enabled. The taskport right still needs an interactive grant.

Smallest next action: an administrator runs `sudo DevToolsSecurity -enable` in an interactive session. Alternatively, the administrator grants `system.privilege.taskport.debug`. Then rerun the command above.
The task stays open until both live stops and every local check pass.
