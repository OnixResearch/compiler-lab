# Keep the reference program fixed during retained Verilog reduction

## Decisions

Select the transformation set from the witness mode. In retained mode, derive every candidate from the original case with only its input pairs replaced. Keep its schema, steps, buffers, and candidate module bytes. Generate a fresh testbench for each input set.

For the final attempt, compute expected words from the unchanged reference on the reduced inputs. Check the same backend relation. Describe only the transformations that this mode actually searched.

## Rejected Alternatives

Checking only the module hash does not bind the reference program. Re-emitting the module would instead discard the external candidate under investigation.

## Verification

Use a retained module that differs from the model on one input but agrees elsewhere. Check that removing an operation cannot make a formerly agreeing input eligible. Replay the final witness against the original model and exact retained module.

## Risks and Limits

If the witness budget expires, report the existing limit. Do not certify a local minimum beyond the input transformations that the search completed.
