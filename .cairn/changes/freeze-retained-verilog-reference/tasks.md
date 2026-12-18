# Tasks

## Phase 1: Implementation

- [x] [serial] Select input-only transformations for retained Verilog modules. Keep program transformations in generated mode. r[reduction.retained_reference]
- [x] [serial] Bind the final check to the original reference and module. Document the retained transformation set. r[reduction.retained_reference]

## Phase 2: Verification

- [x] [serial] Check the final input against both original programs. Include an input that disagrees only after a reference edit. r[reduction.retained_reference]
- [x] [serial] Check that generated Verilog candidates can still simplify valid program steps. r[reduction.retained_reference]

The old reducer accepted `(0, 0)` after it removed the addition. The original model and all three simulators returned `[1, 0]` for that input.
The input-only search kept `(1, 0)`, the addition, and the input buffer. Replay returned `[2, 0]` from the model and `[3, 0]` from each simulator.

The generated control removed an XOR and kept an addition. With a deliberate arithmetic change on the Icarus path, both Verilator modes still matched the model.
