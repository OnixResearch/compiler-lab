# Run ordinary comparison workers inside a Linux boundary

## Decisions

Reuse the policy probe from [Linux candidate isolation](../isolate-linux-native-candidates/proposal.md). Use a separate worker policy for compilers, linkers, interpreters, and generated executables.

Mount only declared read-only toolchains and inputs. Keep writable temporary build roots distinct from retained evidence. Deny access to credentials and the network. The parent owns deadlines, capture, result parsing, and bundle publication.

Record the requested and effective policy and the executable identities in campaign and replay evidence. Retain support for trusted historical bundles without a policy field.

## Rejected Alternatives

An unwrapped compiler or interpreter would invalidate the isolated campaign claim. An ordinary Docker image alone is not evidence of an effective boundary.

## Verification

Compare a frozen CLIF and C case in trusted and isolated modes. Use a deliberately unavailable boundary and a synthetic read-denial control. Check replay after a timeout.

## Risks and Limits

A toolchain can need files outside its declared closure. Report the incomplete lane or policy. Do not expand access to the host root to get a pass.
