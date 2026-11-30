# Tasks

## Phase 1: Implementation

- [x] [serial] Publish a versioned Action interface and a read-only downstream workflow example. r[downstream_action.contract]
- [x] [serial] Separate issue publication and stable group lookup from compiler execution. r[downstream_action.triage]

## Phase 2: Verification

- [x] [serial] Run the example with a correct compiler and an unavailable lane. r[downstream_action.contract]
- [x] [serial] Check repeat, new, partial, unavailable, and read-only event outcomes. r[downstream_action.triage]

Four local Action tests passed. The hosted issue publisher did not run, and no issue left the checkout.

## Triage rules

The example workflow holds three jobs: `campaign`, `triage`, and `publish`.
The `campaign` job runs the pinned lab and compilers. It holds only the `contents: read` permission.
The `triage` job maps the result to one class. It holds no permission and no `uses` step.

| Class | Condition | Publication |
| --- | --- | --- |
| `read-only` | The event is not a schedule | None |
| `partial` | The schema is absent, the result is incomplete, or the group list is invalid | None |
| `unavailable` | A lane or tool is absent | None |
| `none` | The result is a pass | None |
| `publish` | The result is a mismatch with one to one hundred verified unique groups | The publisher decides for each group |

The `publish` job runs only for the `publish` class.
It needs the `issues: write` permission. It creates one issue for a new group and comments on an existing group.
An ambiguous index stops publication. An absent marker in the index also stops publication.

The group identity binds the consumer repository, the lab revision, the compiler family, and the lane.
It also binds the generation profile, the size, the seed, the backend, the phase, and both value lists.
A different compiler revision with the same case signature keeps the same group.

## Local verification

These four tests passed with a debug executable:

```sh
python3 -m unittest examples.downstream_campaign.test_campaign.CampaignTest.test_triage_decisions_for_each_outcome examples.downstream_campaign.test_campaign.CampaignTest.test_hosted_example_permissions examples.downstream_campaign.test_campaign.CampaignTest.test_verified_groups_and_publication_decisions \
  examples.downstream_campaign.test_campaign.CampaignTest.test_local_compiler_and_unavailable_lane
```

They cover the five triage classes, the new and repeat decisions, the ambiguous index, the permission split, and the fixed run URL.

The local execution test uses `CAMPAIGN_TEST_LAB=target/debug/compiler-lab`.
The unavailable lane check needs the same executable.
No hosted consumer run happened here.
