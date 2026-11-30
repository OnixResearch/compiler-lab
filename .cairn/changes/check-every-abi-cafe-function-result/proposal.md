# Check each ABI Cafe function result

## Why

The [checker](../../../validation/abi_cafe/run.py#L29-L68) accepted an incomplete copy of a successful report. Both result lists were absent. The eight function names and the summary still showed success.

## What Changes

Check one result for each function in each declared call direction. Derive the verdict from the individual results. Compare that verdict with the upstream summary.

## Impact

An incomplete receipt cannot establish C and Rust interoperability. The existing [integer profile](../../../validation/abi_cafe/profile.json) and its wrong-value control stay unchanged.

## Out of Scope

Do not change ABI Cafe, the compiler pair, or the interface. Missing evidence does not establish an ABI disagreement.
