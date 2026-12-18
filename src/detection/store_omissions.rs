//! Measure one omitted write per static store in bounded-buffer cases.

use crate::case::{Case, GenerationProfile, MAX_BUFFER_WORDS, generate_bounded_buffers};
use crate::evaluator::{Machine, Step, evaluate_with_buffers};
use serde::Serialize;

#[derive(Debug, Default, Serialize)]
struct Counts {
    cases: usize,
    eligible_stores: usize,
    detected: usize,
    overwritten: usize,
    undetected_on_inputs: usize,
    detected_by_return: usize,
    detected_by_output: usize,
}

#[derive(Debug, Serialize)]
struct Difference {
    row: usize,
    /// None identifies the return word. Output indices start at zero.
    output_index: Option<usize>,
    expected: u64,
    observed: u64,
}

#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "kebab-case")]
enum Outcome {
    Detected { first_difference: Difference },
    Overwritten { by_step: usize },
    UndetectedOnInputs,
}

#[derive(Debug, Serialize)]
struct Site {
    step: usize,
    output_index: usize,
    return_rows_changed: usize,
    output_words_changed: usize,
    #[serde(flatten)]
    outcome: Outcome,
}

impl Site {
    fn compare_word(
        &mut self,
        row: usize,
        output_index: Option<usize>,
        expected: u64,
        observed: u64,
    ) {
        if observed == expected {
            return;
        }
        if output_index.is_some() {
            self.output_words_changed += 1;
        } else {
            self.return_rows_changed += 1;
        }
        if !matches!(self.outcome, Outcome::Detected { .. }) {
            self.outcome = Outcome::Detected {
                first_difference: Difference {
                    row,
                    output_index,
                    expected,
                    observed,
                },
            };
        }
    }
}

#[derive(Debug, Serialize)]
struct CaseReport {
    seed: u64,
    case_schema: u32,
    input_rows: usize,
    output_words_per_row: usize,
    eligible_stores: usize,
    detection_rate: Option<f64>,
    sites: Vec<Site>,
}

/// Site counts and witnesses for the bounded-buffer generator only.
#[derive(Debug, Serialize)]
pub struct Report {
    schema: &'static str,
    profile: &'static str,
    size: usize,
    counts: Counts,
    detection_rate: Option<f64>,
    cases: Vec<CaseReport>,
}

fn rate(detected: usize, eligible: usize) -> Option<f64> {
    (eligible != 0).then(|| detected as f64 / eligible as f64)
}

// r[impl buffer_faults.full_observation]
fn measure_case(case: &Case, totals: &mut Counts) -> CaseReport {
    let buffers = case.buffers.as_ref().expect("a bounded-buffer case");
    let mut sites: Vec<_> = case
        .steps
        .iter()
        .enumerate()
        .filter_map(|(step, instruction)| {
            let Step::Store { index } = *instruction else {
                return None;
            };
            Some(Site {
                step,
                output_index: index,
                return_rows_changed: 0,
                output_words_changed: 0,
                outcome: Outcome::UndetectedOnInputs,
            })
        })
        .collect();
    if !sites.is_empty() {
        let observation = case.observation();
        let expected = &mut [0u64; MAX_BUFFER_WORDS][..buffers.output_len];
        let output = &mut [0u64; MAX_BUFFER_WORDS][..buffers.output_len];
        for (row, &[a, b]) in case.inputs.iter().enumerate() {
            // The canonical model resets its output before each row.
            let returned =
                evaluate_with_buffers(&case.steps, observation, a, b, &buffers.input, expected);
            let mut prefix = Machine::new(a, b);
            let prior_output = &mut [0u64; MAX_BUFFER_WORDS][..buffers.output_len];
            let mut start = 0;
            for site in &mut sites {
                for instruction in &case.steps[start..site.step] {
                    prefix.execute(instruction, &buffers.input, prior_output);
                }
                // The next prefix must include this store without the fault.
                start = site.step;
                let mut mutant = prefix;
                output.copy_from_slice(prior_output);
                // A Store leaves x unchanged but still commits it to the checksum.
                mutant.commit(mutant.x);
                for instruction in &case.steps[site.step + 1..] {
                    mutant.execute(instruction, &buffers.input, output);
                }
                site.compare_word(row, None, returned, mutant.result(observation));
                for (index, (&word, &observed)) in expected.iter().zip(output.iter()).enumerate() {
                    site.compare_word(row, Some(index), word, observed);
                }
            }
        }
    }

    // r[impl buffer_faults.outcomes]
    let mut next_store = [None; MAX_BUFFER_WORDS];
    let mut detected = 0;
    for site in sites.iter_mut().rev() {
        let later = next_store[site.output_index].replace(site.step);
        if matches!(site.outcome, Outcome::Detected { .. }) {
            detected += 1;
            totals.detected_by_return += usize::from(site.return_rows_changed != 0);
            totals.detected_by_output += usize::from(site.output_words_changed != 0);
        } else if let Some(by_step) = later {
            site.outcome = Outcome::Overwritten { by_step };
            totals.overwritten += 1;
        } else {
            totals.undetected_on_inputs += 1;
        }
    }
    totals.cases += 1;
    totals.eligible_stores += sites.len();
    totals.detected += detected;
    CaseReport {
        seed: case.seed,
        case_schema: case.schema,
        input_rows: case.inputs.len(),
        output_words_per_row: buffers.output_len,
        eligible_stores: sites.len(),
        detection_rate: rate(detected, sites.len()),
        sites,
    }
}

/// Measure the complete observations of generated cases without a compiler.
pub fn measure(size: usize, seeds: impl IntoIterator<Item = u64>) -> Report {
    let mut counts = Counts::default();
    let cases = seeds
        .into_iter()
        .map(|seed| measure_case(&generate_bounded_buffers(seed, size), &mut counts))
        .collect();
    Report {
        schema: "compiler-lab.store-omissions/v1",
        profile: GenerationProfile::BoundedBuffers.id(),
        size,
        detection_rate: rate(counts.detected, counts.eligible_stores),
        counts,
        cases,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::{Buffers, OBSERVED_SCHEMA};

    fn fixture(steps: Vec<Step>, output_len: usize) -> Case {
        let case = Case {
            schema: OBSERVED_SCHEMA,
            seed: 0,
            inputs: vec![[0, 1], [9, 2], [0, 3]],
            steps,
            buffers: Some(Buffers {
                input: vec![0],
                output_len,
            }),
            contract: None,
        };
        case.validate().unwrap();
        case
    }

    // r[verify buffer_faults.full_observation]
    #[test]
    fn omission_changes_the_buffer_but_preserves_the_step_checksum() {
        let case = fixture(vec![Step::Store { index: 1 }], 2);
        let mut counts = Counts::default();
        let report = measure_case(&case, &mut counts);
        let site = &report.sites[0];
        assert_eq!(
            (site.return_rows_changed, site.output_words_changed),
            (0, 1)
        );
        assert!(matches!(
            site.outcome,
            Outcome::Detected {
                first_difference: Difference {
                    row: 1,
                    output_index: Some(1),
                    expected: 9,
                    observed: 0
                }
            }
        ));
        assert_eq!(
            (
                counts.eligible_stores,
                counts.detected,
                counts.detected_by_return,
                counts.detected_by_output
            ),
            (1, 1, 0, 1)
        );
    }

    // r[verify buffer_faults.outcomes]
    #[test]
    fn no_store_and_an_undetected_final_write_are_distinct() {
        let mut counts = Counts::default();
        let empty = measure_case(&fixture(vec![Step::Load { index: 0 }], 0), &mut counts);
        assert_eq!((empty.eligible_stores, empty.detection_rate), (0, None));
        let zero = fixture(
            vec![
                Step::Load { index: 0 },
                Step::Store { index: 0 },
                Step::Store { index: 1 },
            ],
            2,
        );
        let report = measure_case(&zero, &mut counts);
        assert_eq!(report.detection_rate, Some(0.0));
        assert!(
            report
                .sites
                .iter()
                .all(|site| matches!(site.outcome, Outcome::UndetectedOnInputs))
        );
        assert_eq!((counts.undetected_on_inputs, counts.overwritten), (2, 0));
    }

    #[test]
    fn a_later_omission_keeps_the_earlier_write() {
        let case = fixture(
            vec![
                Step::Store { index: 1 },
                Step::Load { index: 0 },
                Step::Store { index: 1 },
            ],
            2,
        );
        let report = measure_case(&case, &mut Counts::default());
        assert!(matches!(
            report.sites[0].outcome,
            Outcome::Overwritten { by_step: 2 }
        ));
        assert!(matches!(
            report.sites[1].outcome,
            Outcome::Detected {
                first_difference: Difference {
                    row: 1,
                    output_index: Some(1),
                    expected: 0,
                    observed: 9
                }
            }
        ));
    }
}
