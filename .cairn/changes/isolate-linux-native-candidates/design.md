# Isolate native candidate checks on Linux hosts

## Decisions

Use a dedicated unprivileged Linux runner. Probe the actual namespace and mount policy before candidate work. Deny network access. Expose only named read-only tools, libraries, and inputs.

Use separate stage directories and bounded outputs. Give assembly temporary write access. Admit the exact object bytes before execution. Apply process, memory, time, and storage limits.

The [repair sandbox](../../../src/validation/repair_checker.rs) uses bubblewrap. Its read-only host root is not the candidate policy. Never expose the host home, tokens, or host root.

## Rejected Alternatives

A successful namespace command alone cannot establish read isolation or the correct target. An ordinary subprocess is not a fallback.

## Verification

Use an eligible Linux ARM64 host for the known-good and wrong-result controls. Use synthetic sentinel paths for the access checks. Retain the policy identity and stage verdicts.

## Risks and Limits

A host can disable unprivileged namespaces. Report the missing prerequisite separately from an assembly refusal or a wrong compiler result.
