# Record HotSpot compilation of the generated method

## Why

The [Java lane](../../../src/source_backend.rs#L268-L275) identifies a launch mode. In a local HotSpot 21.0.11 probe, all three launches matched the same 116 model words. The default log contained no compiled entry for `Case.generated`. Forced C2 installed an entry and later marked it not entrant.

## What Changes

Add an opt-in diagnostic profile for one scalar Java case. Use one retained class file for interpreter, default, and forced-C2 launches. Report method compilation separately from result agreement.

## Impact

A consumer can distinguish correct outputs, C2 installation for the kernel, and a later change to that entry. Existing `java-default` observations keep their meaning.

## Out of Scope

C2-capable HotSpot only. No latency benchmark, JavaScript tier change, claim that every row used compiled code, or change to the ordinary campaign.
