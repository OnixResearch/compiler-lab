# Frozen specification audits

This extension adds a local CLI and a composite action contract for issue 26.
It uses the existing `validate statement-audit` command.
It does not add an equivalence checker, change repair acceptance, or publish evidence.

## Supported proof profile

`compiler-lab-fixed-statements-v1` selects the frozen `isolated-shadow-v1` statement profile.
Its pins are:

| Component | Identity |
| --- | --- |
| Lean | `leanprover/lean4:v4.30.0-rc1` |
| SemantEq | `f92767000e14d11744580946980cf874324f5d19` |
| Mathlib | `0c154d67103f74be3a0f2c509f72ccbf5be9f2a7` |
| Imports | `Mathlib.Data.Nat.Basic`, `Mathlib.Data.Int.Basic` |

The local `.tools/semanteq/setup.json` records this runtime and its complete artifact set.
The Lean 4.33 corpus profile remains unsupported.
Other toolchains and arbitrary repository declarations remain unsupported.
The current CLI accepts fixed statement pairs, not arbitrary source paths.

Each obligation file must match the entire source that the auditor actually elaborates.
This includes imports, declaration name, proposition, and the controlled placeholder body.
The base declaration name is `reference`.
The candidate name is `candidate`.
The placeholder represents the assumed statement, not an accepted repository proof.

The wrapper compares both repository files with the complete native source evidence.
It also checks both elaborated role records, strict checker verdicts, and the loaded module closure.
A source hash alone cannot establish equivalence.
Extra declarations, assumptions, imports, commands, or different propositions cannot pass.
The CLI interface needs a separate change before other source forms can receive support.

Equivalence does not establish natural-language intent, executable behavior, native machine code, or hardware correctness.
Contract and harness hashes bind those inputs to the result.
They do not establish that the inputs express user intent.

## Manifest and reference review

Each revision contains `.spec-audit.json`:

```json
{
  "schema": 1,
  "profile": "compiler-lab-fixed-statements-v1",
  "base_revision": "self",
  "obligations": [{
    "id": "contract.result",
    "base_id": "contract.result",
    "path": "Result.lean",
    "declaration": "reference",
    "contract": "contract.json",
    "harness": "harness.json",
    "claim": "equivalent",
    "fixture": "logical-rearrangement"
  }]
}
```

The base manifest uses `self` to avoid a recursive commit identity.
The candidate manifest must name the complete base commit and the `candidate` declaration.
Every Lean file in the Git tree must have exactly one obligation entry.
The profile does not support extra Lean libraries in the candidate tree.

Missing files, duplicate identities, unmapped Lean files, and empty maps cause non-success.
Git symlinks, executable source files, and mutable branch names cannot replace exact object identities.
A trusted maintainer executes `freeze` before candidate execution.
The maintainer must get the base commit from a trusted event or local review.

The maintainer must review the base inventory, references, contract files, and harness files.
The maintainer must also review the compiler binary, fixture catalog, driver, runtime receipt, and action source.
Freeze stores those identities outside the candidate repository.
The audit checks them again before and after the formal subprocess.
The compiler also checks the complete pinned runtime artifact set.

Candidate input can select an existing fixed pair.
It cannot change the checker command, disable strict audits, supply checker arguments, or replace frozen reference bytes.
The exact selected pair must contain the frozen reference and candidate source.
An unsupported map receives non-success, not a fallback proof.

## Real isolation boundary

Use a fresh, token-free, ephemeral worker for each audit.
The worker must contain no repository tokens, service credentials, secrets, credential agents, or secret files.
Do not mount a developer home directory or a host credential socket.
Get public Git objects and pinned tools before the worker starts.

Do not execute candidate scripts, package hooks, actions, or build configuration.
The wrapper reads Git objects without checkout hooks, replacement objects, global Git configuration, or credential helpers.
The existing formal lane uses macOS `sandbox-exec` or Linux `bwrap`.
It denies network access and allows writes only to case evidence and temporary directories.

The Linux profile mounts the host filesystem read-only except for those directories.
The macOS profile also allows host file reads.
Neither profile hides secrets on the host.
A clean process environment alone is not the real credential boundary.
The token-free worker is therefore mandatory.

`--worker-boundary token-free-ephemeral-worker-v1` records the operator assertion.
The wrapper cannot prove that the host has no secret files.
The wrapper removes inherited environment variables and uses a temporary home for the CLI.
The candidate cannot change trusted artifacts through the formal subprocess.
Do not run a concurrent candidate process with write access to trusted paths.

## Reproduction

Use Python 3.11 or later, Git, the compiler-lab binary, and the pinned SemantEq runtime.
The formal lane also needs `sandbox-exec` or `bwrap`.
The lane also needs the independent Lean checker profiles at `.tools/lean-recheck/profiles.json`.
Provision them with the pinned producer toolchains and the fixed Lean 4.33.1 replay:

```sh
python3 src/validation/lean_recheck/provision.py \
  --lean4331 <lean-4.33.1-root> \
  --replay-archive <lean-4.33.1-archive.zip> \
  --lean429 <lean-4.29.0-root> --lean430 <lean-4.30.0-rc1-root> \
  --lean433 <lean-4.33.0-root> --lean434 <lean-4.34.0-root> --lean435 <lean-4.35.0-root> \
  --root .tools/lean-recheck
```

The profiles file must use schema 2 and name the fixed Lean toolchain.
`freeze` records its absolute path and SHA-256 in the trusted policy.
`audit` refuses a changed or absent profiles file before it starts a checker.
The wrapper passes the path as `COMPILER_LAB_LEAN_RECHECK` and no other inherited variable.
A schema 1 profiles file is unsupported.

Existing tool setup remains:

```sh
nix develop .#statement-audit --command cargo build --locked
nix develop .#statement-audit --command python3 nix/setup-semanteq.py \
  --root .tools/semanteq --min-free-mib 256
```

Execute these commands only on the worker boundary above.
Use a new output directory.

```sh
python3 extensions/specification_audit_ci/fixture.py \
  --lab "$PWD/target/debug/compiler-lab" \
  --semanteq-root "$PWD/.tools/semanteq" \
  --lean-recheck "$PWD/.tools/lean-recheck/profiles.json" \
  --out /tmp/specification-pr-26
```

This command creates real base and candidate Git commits and a local `refs/pull/1/head` ref.
It records their exact identities in `pull-request.json`.
The candidate changes the contract from a conjunction argument to two curried arguments.
Both directions use the existing pinned proof expressions and auditor.

The fixture is a local pull-request ref fixture, not a hosted pull request or a historical proof receipt.
It executes the auditor and retains current evidence.
It does not substitute a synthetic positive report.

For another local object repository, freeze and audit separately:

```sh
python3 extensions/specification_audit_ci/audit.py freeze \
  --repo /tmp/candidate-objects --base "$BASE_COMMIT" \
  --catalog "$PWD/tests/fixtures/statement-audit/manifest.json" \
  --driver "$PWD/src/validation/statement_audit/Audit.lean" \
  --lab "$PWD/target/debug/compiler-lab" \
  --semanteq-root "$PWD/.tools/semanteq" \
  --lean-recheck "$PWD/.tools/lean-recheck/profiles.json" \
  --out /tmp/trusted-spec-policy
python3 extensions/specification_audit_ci/audit.py audit \
  --repo /tmp/candidate-objects --head "$HEAD_COMMIT" \
  --policy /tmp/trusted-spec-policy/policy.json \
  --worker-boundary token-free-ephemeral-worker-v1 \
  --out /tmp/spec-evidence
```

The policy, tools, and evidence must remain outside the candidate repository.
Use full immutable commit identities for both revisions.
`result.json` binds revision, contract, harness, source, declaration, map, checker, driver, recheck profiles, input, module, and elaborated identities.
`summary.md` gives each obligation identity, change class, result, and a link to complete proof evidence.
The command files retain exact arguments, exit status, stdout, and stderr.

## CI action contract

`action.yml` is a composite action contract, not a hosted workflow.
Install it from a reviewed immutable compiler-lab revision outside the candidate checkout.
Never use an action, wrapper, policy, or compiler from the pull-request head.
The caller must preserve the frozen policy and supply the trusted event head commit.

The caller must set `permissions: {}` and must not pass secrets or repository tokens.
Do not use a privileged `pull_request_target` job to execute candidate code.
Disable checkout credential persistence during the separate acquisition phase.
A fresh worker must not inherit acquisition credentials through files or environment variables.

The action accepts local `repository`, full `head`, trusted `policy`, new `evidence`, and explicit `worker-boundary` inputs.
It starts the wrapper with an empty environment.
Composite actions cannot enforce caller workflow permissions or worker mounts.
The caller must enforce those conditions before invocation.

A separate trusted result step can copy the local summary and evidence into an approved CI result store.
This extension does not upload evidence or grant repository write permission.
No repository token enters the formal worker.

## Review outcomes

The result explicitly reports added, removed, renamed, and intentional obligations.
An obligation rename still needs review, even when its statement audit passes.
An intentional semantic change uses `claim: intentional`.
It does not execute an equivalence proof or receive an equivalence label.

A missing frozen reference appears as an added obligation and a removed base obligation.
Neither outcome can pass the equivalence gate.
An optional trusted `--review` file has this structure:

```json
{
  "schema": 1,
  "policy_sha256": "<exact policy digest>",
  "head_revision": "<complete candidate commit>",
  "map_sha256": "<exact candidate manifest digest>",
  "reviewer": "<trusted reviewer identity>",
  "decisions": [{
    "id": "contract.result",
    "change": "intentional",
    "decision": "approve",
    "reason": "The separate contract review approves this semantic change"
  }]
}
```

Keep this file outside candidate write access.
A stale review, duplicate decision, or decision for failed proof evidence cannot override the audit.
Approval records a separate review decision.
It does not relabel semantic changes as equivalence.

The equivalence command still returns status 2 for all review paths.
A separate protected review gate must decide whether the repository accepts that semantic change.
Only complete restricted equivalence returns status 0.

Dropped postconditions, stronger preconditions, extra assumptions, missing tools, unsupported profiles, timeout, and inconclusive results remain non-success.
A zero process exit cannot replace successful structured audit evidence.
The general schema-1 consumer does not support this proof family.
This extension uses its own pinned statement-audit validator.

## Tests and notices

```sh
python3 -m unittest discover -s tests -p test_specification_audit_ci.py
COMPILER_LAB_REAL_SPECIFICATION_AUDIT=1 \
  python3 -m unittest discover -s tests -p test_specification_audit_ci.py
```

The second command executes real positive, negative, timeout, source, and review controls.
It needs the real worker boundary and pinned tools.
`COMPILER_LAB` and `SEMANTEQ_ROOT` can select local absolute tool paths.
`LEAN_RECHECK_PROFILES` can select another absolute profiles path.
No test converts unavailable proof tools into an equivalence result.

The real positive control needs about seven minutes on the retained macOS AArch64 host.
It runs both strict directions through the pinned SemantEq profile and returns status 0.
Each direction reports `restricted_equivalence` with two elaborated records.
The frozen recheck profiles SHA-256 in that run is `3f8f7c60…`.
This run is retained only in local `runs/` evidence, not published.

SemantEq, Lean, and Mathlib retain their upstream Apache-2.0 notices in the pinned tool closure.
