# Record HotSpot compilation of the generated method

## Decisions

Freeze the scalar seed 17, size 3 case. Compile once and bind the digest of `Case.class`, the ordered model outputs, JDK identity, class path, and launch flags. Use a fresh process and diagnostic path for each comparison. Keep diagnostic text out of the unsigned decimal result stream.

Use an explicit `-Xint` control and a default launch with diagnostics. For the C2 probe, request synchronous first-use compilation with `-Xcomp -Xbatch -XX:-TieredCompilation`. Restrict compilation to `Case::generated`. Retain the complete [HotSpot compilation log](https://wiki.openjdk.org/spaces/HotSpot/pages/11829268/LogCompilation+overview).

For the scalar profile, match a normal method entry for `Case generated (JJ)J` with compiler `c2`. Do not count a queued task, an on-stack replacement entry, or a library method. Bind runtime trap events and not-entrant events to the same compile ID. Do not confuse a compiler plan to emit a trap with an executed trap.

Compare every result with the model regardless of the log verdict. Absence of a separate entry does not exclude inlining. An installation record does not count compiled invocations. A missing or incomplete log gives no positive tier evidence.

## Rejected Alternatives

Process warmup counts and successful JVM exit do not identify the method that HotSpot compiled. Two builds of the same source do not by themselves establish class file identity.

## Verification

Run all three launches on one class. The reference probe matched all 116 words in each launch. Use an interpreter control, a log with only a queued event, and a log for a different method. Check the not-entrant event separately from semantic agreement.

## Risks and Limits

Diagnostic availability depends on the JDK. Distinguish a backend that lacks C2 diagnostics from a backend that returns a wrong word.
