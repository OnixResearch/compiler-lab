# Measure LLVM function bytes apart from object size

## Why

The [LLVM pipeline runner](../../../validation/llvm_pipelines/run.py#L127-L147) records whole object sizes. The saved x86-64 O2 objects were smaller, but the code bytes of each function matched across all four pipelines.

## What Changes

Keep the object file size. Add the section size, exact function size, and digest of the function bytes for the named entry in each supported object.

## Impact

Consumers can distinguish a smaller object from a smaller kernel. Record comparable measurements for both the `add` fixture and the held-out `mul` fixture.

## Out of Scope

First profile: named function symbols in the retained relocatable x86-64 ELF objects. No linked-code equivalence, speed estimate, or change to the arm64 runtime profile.
