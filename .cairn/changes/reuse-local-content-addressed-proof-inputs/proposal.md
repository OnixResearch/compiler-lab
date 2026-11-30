# Reuse local proof inputs without reusing a verdict

## Why

[Unison](https://www.unison-lang.org/docs/language-reference/hashes/) separates a definition from its human name. The lab can use that distinction for proof artifacts. `validation/lean_reuse` already distinguishes reuse of an export from fresh kernel acceptance.

## What Changes

Store immutable local artifacts by content and logical names separately. Index proof evidence by the exact ordered subjects and the check contract. Reuse valid inputs, not a historical pass.

## Impact

Start with emitted LLVM pairs and their retained checker evidence. Preserve the existing fresh-check policy for Lean exports. A lookup returns artifacts and provenance, not new proof authority.

## Out of Scope

No network registry, shared mutable namespace, or repository-wide hash migration. Exclude benchmark samples and process failures from pure-result reuse.
