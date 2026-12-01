# Measure the full cost of a learned scalar library

## Why

[Stitch](https://github.com/mlb2251/stitch) learns repeated syntactic forms. [Babble](https://github.com/dcao/babble) also searches modulo equations. The scalar term corpus offers a comparison where the library and its expanded programs can both be inspected.

## What Changes

Compare no library, syntax-only discovery, and equation-aware discovery on the same pure scalar corpus. Freeze each library on training data. Measure its full description cost on unseen structural families.

## Impact

Use the typed expressions and pair checks from `validation/egglog_candidates`. Publish library definitions, calls, expanded terms, and costs for each corpus split.

## Out of Scope

Exclude recursive definitions, effectful terms, neural training, and runtime speed claims. A repeated subterm need not justify a new library function.
