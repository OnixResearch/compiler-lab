# Generate explicit SIMD cases

## Decisions

### Case and oracle

Store a version, seed, size and profile name. Generate one to 32 straight-line instructions and one to 32 ordered runtime input pairs. Each input vector holds four 32-bit words. Instructions reference an input or an earlier result. Reject forward references and unknown shapes. Use nonuniform lanes, carry boundaries, sign bits and seeded words.

Start with wrapping add, XOR, signed less-than, bit-select and a constant two-vector lane shuffle. Shuffle selectors zero through three read the first vector. Four through seven read the second vector. Repetition is legal. Selectors `[7,0,7,4]` on lanes zero through seven must yield `[7,0,7,4]`.

Write the scalar oracle without SIMD intrinsics and without either emitter's shuffle helper. For add, reduce each sum modulo 2^32. For signed less-than compare after flipping the sign bits, then emit all ones or zero. Bit-select takes bits from A where the mask has ones, and from B elsewhere. It is not a Boolean choice per lane.

Define lane zero as the first word, with bytes in little-endian order within each serialized word. Keep a row for each input, instruction and all four lanes. Store intermediate vectors in distinct bounded output slots. Check the complete shape before comparison. A checksum cannot replace the ordered words.

### Explicit execution

Use the vector type `I32X4` in verified CLIF. Map add to vector `iadd` and signed comparison to `icmp` with the signed less-than condition. Emit vector bitwise operations for XOR and bit-select. Expand each selected lane to four consecutive byte selectors for the CLIF shuffle. Compile and run the verified function with scalar-word buffers instead of a host vector ABI.

Use `v128` locals, `i32x4.add`, `v128.xor`, `i32x4.lt_s`, `v128.bitselect` and `i8x16.shuffle` in Core Wasm. Expand the logical shuffle to byte indices zero through 31. Initialize bounded linear memory from the same input words. Validate exact bytes with standard SIMD enabled, then execute with a pinned SIMD-capable engine. Retain CLIF text, compiled code identity, Wasm bytes, feature switches, target, commands and complete engine output.

Check emitted vector opcodes before execution. An optimizer can lower them to scalar machine instructions. Claim explicit IR coverage, not hardware instruction selection. Use the [disabled-feature control](../../../validation/wasm_fuzz/run.py) as a model. Distinguish unavailable tools, unsupported target features, invalid emission, timeouts and wrong lanes.

### Native auto-vectorization is a separate observation

Generate ordinary unsigned scalar C loops for lane-wise maps only. Flatten independent records into a scalar stream and check it against the corresponding oracle lanes. Do not claim that a scalar map implements a cross-lane shuffle. Use runtime lengths, disjoint arrays, unsigned wrap and a separately compiled harness. Check written words, untouched suffix and both guards for every prefix, including zero and partial tails.

Compile the same generated source for the same target at `-O3` in both builds. Disable vectorizers in the control with `-fno-vectorize -fno-slp-vectorize`. Save Clang YAML optimization records for both compilations. Bind the source digest, resolved path, command, compiler identity, object digest and linked executable digest. Run both binaries. The control must pass the same word checks without a passed remark for the target loop.

Use the complete-stream parser from [the pilot](../../../validation/native_vector_batches/remarks.py). Match exactly one `!Passed` record with pass `loop-vectorize` and name `Vectorized`. Match the function and resolved source file, line and column for the generated loop. Check `VectorizationFactor` greater than one and positive `InterleaveCount`. A remark for another loop, a missed remark or a width of one supplies no credit.

Keep semantic status independent of remark status. Report absent, malformed or ambiguous records without a native vectorization claim. Never infer vectorization from matching results, disassembly elsewhere or elapsed time.

### Replay and reduction

Retain the versioned case, raw inputs, observed lanes, artifact hashes, native source map, remark stream, target features and execution identities. Replay the retained artifacts rather than regenerate from the seed. Reject identity drift. Save separate original and reduced bundles.

Remove unused instructions and input rows, remap references, then simplify lane values and selectors. Preserve the failing operation, lane, comparison class and backend on repeated execution. For native tail defects also preserve the region and vectorization predicate. Rebuild and rebind the exact-loop remark at its new location. Reject reductions that change only the failure mode.

## Rejected Alternatives

An opaque vector checksum can hide a lane swap. A scalar-only emitter cannot test explicit vector lowering. A passed remark for a different loop cannot show that the tested loop changed.

## Verification

Use valid and invalid seed fixtures, distinct-lane and sign-boundary vectors, disabled-feature controls and a planted shuffle fault. Test wrong-loop attribution and bad tails with the same native harness. Keep separate counts by explicit backend, operation and native remark status.

## Risks and Limits

Cranelift and a Wasmtime Cranelift engine can share code generation. Their agreement does not replace the scalar oracle. Backend support can vary by target and feature set. These tests check concrete results and compiler remarks, not speed.
