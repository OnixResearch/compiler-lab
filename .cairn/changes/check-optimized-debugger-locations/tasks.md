# Tasks

## Phase 1: Implementation

- [x] [serial] Add the opt-in optimized cell and retain module, debug information, resolved locations, live hits, and inline source ancestry. r[debug_locations.attribution]
- [x] [serial] Read locals only from their attributed frames. Preserve distinct details for missing values and incorrect readable values. r[debug_locations.locals]

## Phase 2: Verification

- [x] [serial] Check direct and inline attribution, ambiguous library locations, and a denied launch. Keep the O0 check unchanged. r[debug_locations.attribution]
- [ ] [serial] Check both marked value sets on a capable host. Reject the stale second scalar and distinguish an unreadable local. r[debug_locations.locals]

The [arm64 run](../../../validation/optimized_debugger_locations/receipt.json) retains both sets of static locations. LLDB denied both launches.
On 2026-11-30, the local LLDB failed to launch `/bin/echo` with `error: executable doesn't exist: '(empty)'`.
A Nix LLDB 21.1.8 and an ad-hoc entitled copy return process state exited with pid 0 for `/bin/echo`.
That host cannot supply the live value check.
The record checks distinguish a stale scalar from an unreadable one. The live value check remains open.
