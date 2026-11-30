# Measure omitted stores in bounded-buffer cases

## Why

The [detection metric](../../../src/detection.rs#L368-L375) excludes buffer cases. A model probe suppressed each store in turn for bounded-buffer seeds 1 through 32 at size 24. No omission changed the return word. The final output buffer exposed 45 of the 65 omissions.

## What Changes

Add a separate omitted-store metric for the bounded-buffer profile. Compare every return word and output word. Identify stores that a later store overwrites.

## Impact

The metric measures which store errors the saved inputs expose. It does not change the scalar fault counts or their existing thresholds.

## Out of Scope

One omitted write to a valid fixed output index. No invalid addresses, alias tests, new backend, or claim that a compiler lost a store.
