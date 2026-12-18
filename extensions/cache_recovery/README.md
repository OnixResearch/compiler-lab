# External cache fault and recovery

This extension uses the ccache 4.13.6 command interface.
It does not implement a cache or a general adapter framework.
The source commit is `c6f36725ddaa247678ff130cf4349055962ac072`.
The manifest records the source identity, Nix source hash, license, and interface references.
Ccache uses GPL-3.0-or-later.
The Nix package preserves the upstream license files.

## Provision the real service

Use the repository Nixpkgs revision to get the real ccache executable.
This command downloads public dependencies or builds them on the local host.
It does not create hosted infrastructure.
The experiment uses the local ccache backend, not a network backend or daemon.
A C compiler, C++ compiler, Python 3, Nix, and dynamic rename interposition support are necessary.
Use an absolute Clang path.

```sh
CCACHE_PACKAGE=$(nix build --no-link --print-out-paths 'github:NixOS/nixpkgs/f205b5574fd0cb7da5b702a2da51507b7f4fdd1b#ccache')
CCACHE="$CCACHE_PACKAGE/bin/ccache"
COMPILER="$(command -v clang)"
CCACHE_SHA256="$(shasum -a 256 "$CCACHE" | cut -d ' ' -f 1)"
python3 extensions/cache_recovery/run.py run \
  --output runs/cache-recovery-native \
  --ccache "$CCACHE" --ccache-sha256 "$CCACHE_SHA256" \
  --compiler "$COMPILER"
python3 extensions/cache_recovery/run.py validate runs/cache-recovery-native
```

The output directory must not exist.
The adapter never removes an old run or a shared cache.
An existing directory produces an error, not a result from its old report.
Select a new output directory for each experiment.
The executable digest binds each run to its selected binary.
The version check also rejects other ccache releases.

The source pin identifies the provisioned package, not a general source-to-binary proof.

## Revision sequence

The small C product prints one integer and returns zero.
The value is the sum of the source constant, dependency constant, configuration constant, and compiler-driver constant.
Each revision retains source and driver snapshots.
The adapter checks a retained-cache object, a new-cache object, and a direct compiler object.
It checks object hashes, link outcomes, runtime exit status, and exact standard output.
It retains the linked executable hashes separately.

| Revision | Expected output | Required native counter |
| --- | --- | --- |
| Cold | 1111 | Cache miss |
| No-op | 1111 | Direct or preprocessed hit |
| Source | 1211 | Cache miss |
| Dependency header | 1221 | Cache miss |
| Configuration define | 1222 | Cache miss |
| Compiler-driver identity | 2222 | Cache miss |
| Revert | 1111 | Direct or preprocessed hit |
| Recovery | 1333 | Cache miss |
| Cancellation recovery | 1444 | Cache miss |

Compiler identity means the content identity of the compiler driver in this experiment.
The driver inserts a distinct compiler constant and executes the same pinned native compiler.
This case does not claim coverage of two compiler releases.
The `compiler_check = content` option makes the driver content part of the cache identity.
The native compiler version and executable digest remain separate evidence.

The fixture gives its source files old timestamps to let direct-mode dependency checks operate.
The adapter changes source content, not only timestamps.
It does not enable sloppy cache modes.

## Native faults and recovery

The interposer targets result-entry renames within the private cache directory.
It checks the closed temporary file for the `ccac` format-one, type-zero result header.
It supports both libc rename and Darwin libc++ filesystem rename.
The pinned ccache source closes its temporary result before this rename.
The receipt records the process identity, temporary path, destination path, and fault mode.
The adapter retains temporary result bytes when the fault stops publication.
It also records cache counters before and after each fault.

The first fault returns `EIO` from the result rename.
The adapter rejects publication even if ccache returns a usable current compiler object.
It never admits that object as a successful publication.
The second fault stops the owned process at the same rename boundary.
The third fault interrupts the next recovery attempt for identical inputs.
A next normal attempt must match new-cache and direct builds.

A separate cancellation case stops owned work at the result rename boundary.
Another private cache and an independent owned sentinel process represent unrelated state.
Their cache hashes and process liveness must remain unchanged after cancellation.
The adapter stops its own sentinel only after it records the isolation observation.
It never sends a signal to a process that it did not create.
It never clears a shared directory or contacts a shared daemon.

Linux uses `LD_PRELOAD`.
Darwin uses `DYLD_INSERT_LIBRARIES` and a Mach-O interpose section.
A static executable, loader restriction, changed publication interface, or absent receipt produces explicit non-success.
A deadline only bounds the experiment.
It does not determine whether a fault succeeds.
The receipt and retained artifact determine that outcome.

The deliberate stale control substitutes a retained cold object for the final product.
It links and executes that object, then rejects the runtime and hash differences.
The partial control truncates a retained object and submits it to the native linker.
Either link rejection or product comparison rejection must detect this control.
These controls remain separate from native cache observations.

## Evidence and replay

`report.json` uses the `compiler-lab-cache-recovery` family, schema 1.
It is not a campaign, benchmark, bundle, or finite-model report.
Use this extension's pinned validator, not `examples/consume.py`, for this family.
The report separates native observations, deliberate controls, finite models, and imported traces.
The last two categories are empty for this experiment.
A model result cannot replace a native schedule.

The output retains commands, full child environments, process groups, logs, snapshots, cache files, fault receipts, product bytes, and a hash inventory.
The child environment inherits only `PATH`.
The extension sets private home and temporary directories, fixed locale values, and its owned cache and fault settings.

Earlier evidence can contain caller credentials. Keep it private and unchanged.
Review all evidence before a separate distribution decision.
No command in this extension publishes evidence.

`runs/issues-cache-private-environment-20261106/report.json` records all nine native observations and six detected controls after this environment restriction.
The separate process test checks that a parent credential does not enter child state or command evidence.

Every revision records actual `--print-stats` counters and arithmetic deltas.
No-op and revert admission needs at least one native cache hit.
Changed-input admission needs a native miss and matching products.
Counters are observations, not elapsed-time estimates or a synthetic reuse score.
Interrupted processes can omit their final counter update.
The adapter retains that observation instead of inventing an update.

Repeat a scenario with the retained manifest, source snapshots, compiler identities, commands, and environment.
The original compiler installation and dynamic-loader support must remain available.
Generate a new output directory and repeat the complete bounded schedule.
Validation checks retained evidence without a new native execution.
It is not a signature or an independent source-to-binary proof.

Missing tools, absent fault capabilities, incomplete schedules, process deadlines, cancellation signals, and resource limits do not produce success.
The initial report says `incomplete` before any native work starts.
A stopped adapter cannot inherit a previous run because output directories cannot be reused.
The default storage limit is 256 MiB.
The default free-space floor is 64 MiB.
The default per-process deadline is 30 seconds.

This experiment covers selected process-level boundaries only.
It does not establish arbitrary crash schedules, power-loss durability, filesystem correctness, or OS correctness.
The fault interposer deliberately changes native execution and remains a labeled control.
The recovered products and native cache counters remain observed execution evidence.

## Tests

Run unit tests without an installed ccache executable.
The native test remains absent unless both explicit tool paths exist in the environment.
Its fixture tests do not count as real service evidence.

```sh
python3 -m unittest discover -s tests -p test_cache_recovery.py
CACHE_RECOVERY_CCACHE="$CCACHE" CACHE_RECOVERY_COMPILER="$COMPILER" \
  python3 -m unittest discover -s tests -p test_cache_recovery.py
```
