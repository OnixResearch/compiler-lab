# Store each campaign case once before final publication

## Decisions

Store ordered case records under the run directory. Publish a case record before advancing its committed count. Use a temporary file and rename for the progress record. Keep progress bounded to counts and status. Do not copy the case list or failure groups into each checkpoint.

At completion, compose the existing `campaign.json` from the committed records in case order. Write to a temporary file on the same filesystem and rename it. Document the partial-run path and update consumers that need progress, including `nix/campaign.py`. A write error must leave the last committed checkpoint usable.

## Rejected Alternatives

An atomic rename of the old full snapshot could prevent a partial read. It would not remove repeated serialization. A final-only report without checkpoints would lose access to partial progress.

## Verification

Measure case-record writes or serialized bytes for a fixed campaign. Check N case publications and one final pass. Interrupt publication after a case record but before the next checkpoint. Inspect the committed prefix and the final report separately.

## Risks and Limits

A rename prevents readers from seeing a partial file. It does not guarantee recovery after a power loss. Failure bundles and temporary files still need storage.
