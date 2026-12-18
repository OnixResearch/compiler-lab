# Tasks

## Phase 1: Implementation

- [x] [serial] Persist each case once and advance bounded progress counters after its record is available. r[campaigns.incremental_records] r[campaigns.report_publication]
- [x] [serial] Compose and atomically publish the final report. Document the checkpoint and update partial-run consumers. r[campaigns.report_publication]

## Phase 2: Verification

- [x] [serial] Count case-record writes for a fixed campaign. Exclude separate failure bundles from the write count. r[campaigns.incremental_records]
- [x] [serial] Interrupt checkpoint and final publication. Check the readable prefix and absence of a partial final report. r[campaigns.report_publication]
- [x] [serial] Compare final counts, order, failure groups, and bundle references with the existing consumer contract. r[campaigns.report_publication]

The old snapshots contained 20,100 case entries for 200 JavaScript cases. The new journal held 200 entries and supplied one final report.
Both runs reported 199 passes and one failure. The case order, failure groups, signatures, and bundle references matched.

A checkpoint write error left two committed cases and one extra journal record. The nightly driver reported an error and retained only the committed failure.
A file size limit stopped the final write after 42,759 bytes. The checkpoint identified all five cases and the final report did not exist.
