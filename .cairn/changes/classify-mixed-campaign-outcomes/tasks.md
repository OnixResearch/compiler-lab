# Tasks

## Phase 1: Implementation

- [x] [serial] Derive the case class from every observation and select the diagnostic from that class. r[campaigns.case_classification]
- [x] [serial] Use the class for summary counts, status, and console output. Preserve backend evidence. r[campaigns.case_classification]

## Phase 2: Verification

- [x] [serial] Check both orders of a mixed failure and unavailable result. Check an unresolved-only case and a full pass. r[campaigns.case_classification]
- [x] [serial] Run the deliberate C matrix failure control and compare console totals with campaign.json. r[campaigns.case_classification]

Each mixed C matrix control reported one failed case and zero unverified cases. The control driver returned exit code 1.
The missing-driver control reported one unverified case. The CLIF control reported one pass.
