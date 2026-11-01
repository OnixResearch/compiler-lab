//! Fixed switch shapes from Xoranth's GCC switch article and word boundaries.
use crate::case::{Case, MAX_INPUTS, SCHEMA};
use crate::evaluator::Step;
use crate::integer::Op;

pub const SOURCE_URL: &str = "https://xoranth.net/gcc-switch/";

struct Shape {
    name: &'static str,
    labels: &'static [u64],
    targets: usize,
    block_width: usize,
}

const SHAPES: &[Shape] = &[
    Shape {
        name: "compact",
        labels: &[0, 1, 2, 3, 4],
        targets: 5,
        block_width: 1,
    },
    Shape {
        name: "compact_four",
        labels: &[0, 1, 2, 3],
        targets: 4,
        block_width: 1,
    },
    Shape {
        name: "offset",
        labels: &[97, 98, 99, 100, 101],
        targets: 5,
        block_width: 1,
    },
    Shape {
        name: "compact_7",
        labels: &[0, 7, 14, 21, 34],
        targets: 5,
        block_width: 1,
    },
    Shape {
        name: "sparse_8",
        labels: &[0, 8, 16, 24, 40],
        targets: 5,
        block_width: 1,
    },
    Shape {
        name: "size_stride_2",
        labels: &[0, 2, 4, 6, 8],
        targets: 5,
        block_width: 1,
    },
    Shape {
        name: "size_stride_3",
        labels: &[0, 3, 6, 9, 12],
        targets: 5,
        block_width: 1,
    },
    Shape {
        name: "size_stride_4",
        labels: &[0, 4, 8, 12, 16],
        targets: 5,
        block_width: 1,
    },
    Shape {
        name: "outlier",
        labels: &[1, 2, 3, 4, 5, 100],
        targets: 6,
        block_width: 1,
    },
    Shape {
        name: "blocks_2",
        labels: &[
            0, 1, 2, 3, 21, 22, 23, 24, 42, 43, 44, 45, 63, 64, 65, 66, 84, 85, 86, 87,
        ],
        targets: 5,
        block_width: 4,
    },
    Shape {
        name: "bittest",
        labels: &[48, 50, 52, 53, 55, 57, 65, 67, 69],
        targets: 1,
        block_width: 1,
    },
    Shape {
        name: "bittest_one_below",
        labels: &[0, 7],
        targets: 1,
        block_width: 1,
    },
    Shape {
        name: "bittest_one_at",
        labels: &[0, 7, 14],
        targets: 1,
        block_width: 1,
    },
    Shape {
        name: "bittest_two_below",
        labels: &[0, 7, 14, 21],
        targets: 2,
        block_width: 1,
    },
    Shape {
        name: "bittest_two_at",
        labels: &[0, 7, 14, 21, 28],
        targets: 2,
        block_width: 1,
    },
    Shape {
        name: "bittest_three_below",
        labels: &[0, 7, 14, 21, 28],
        targets: 3,
        block_width: 1,
    },
    Shape {
        name: "bittest_three_at",
        labels: &[0, 7, 14, 21, 28, 35],
        targets: 3,
        block_width: 1,
    },
    Shape {
        name: "bittest_span",
        labels: &[0, 21, 42, 63],
        targets: 1,
        block_width: 1,
    },
    Shape {
        name: "i32_cast",
        labels: &[4294967294, 4294967295, 4294967296, 4294967297, 4294967298],
        targets: 5,
        block_width: 1,
    },
    Shape {
        name: "sign_bit",
        labels: &[
            9223372036854775806,
            9223372036854775807,
            9223372036854775808,
            9223372036854775809,
            9223372036854775810,
        ],
        targets: 5,
        block_width: 1,
    },
    Shape {
        name: "word_max",
        labels: &[
            18446744073709551611,
            18446744073709551612,
            18446744073709551613,
            18446744073709551614,
            18446744073709551615,
        ],
        targets: 5,
        block_width: 1,
    },
    Shape {
        name: "word_wrap",
        labels: &[0, 1, 18446744073709551614, 18446744073709551615],
        targets: 4,
        block_width: 1,
    },
    Shape {
        name: "empty",
        labels: &[],
        targets: 1,
        block_width: 1,
    },
    Shape {
        name: "maximum",
        labels: &[
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
            24, 25, 26, 27, 28, 29, 30, 31,
        ],
        targets: 10,
        block_width: 1,
    },
];

fn shape_step(shape: &Shape) -> Step {
    const OPERATIONS: [Op; 10] = [
        Op::Add,
        Op::Sub,
        Op::Mul,
        Op::Xor,
        Op::And,
        Op::Or,
        Op::Shl,
        Op::Shr,
        Op::SignedShr,
        Op::RotateLeft,
    ];
    let cases = shape
        .labels
        .iter()
        .enumerate()
        .map(|(index, &value)| {
            let target = (index / shape.block_width) % shape.targets;
            (value, OPERATIONS[target], 11 + target as u64 * 17)
        })
        .collect();
    Step::Switch {
        cases,
        default: (Op::Xor, 0xfedc_ba98_7654_3210),
    }
}

/// Select a fixed shape. Seed 48 selects the compact shape.
pub fn step(seed: u64) -> Step {
    shape_step(&SHAPES[(seed % SHAPES.len() as u64) as usize])
}

/// Place label boundaries before the normal scalar inputs.
pub fn inputs(step: &Step, scalar_inputs: &[[u64; 2]]) -> Vec<[u64; 2]> {
    let Step::Switch { cases, .. } = step else {
        return scalar_inputs.to_vec();
    };
    let mut result = Vec::with_capacity(MAX_INPUTS);
    for &(label, _, _) in cases {
        for value in [label, label.wrapping_sub(1), label.wrapping_add(1)] {
            let input = [value, 0x8000_0000_0000_003f];
            if !result.contains(&input) {
                result.push(input);
            }
        }
    }
    for input in [[0, 0], [u64::MAX, u64::MAX], [1 << 63, 63]]
        .iter()
        .chain(scalar_inputs)
    {
        if result.len() == MAX_INPUTS {
            break;
        }
        if !result.contains(input) {
            result.push(*input);
        }
    }
    result
}

/// Return the credited fixed corpus with exact-match and default inputs.
pub fn corpus() -> Vec<(&'static str, Case)> {
    SHAPES
        .iter()
        .enumerate()
        .map(|(index, shape)| {
            let step = shape_step(shape);
            let case = Case {
                schema: SCHEMA,
                seed: 48 + index as u64,
                inputs: inputs(&step, &[]),
                steps: vec![step],
                buffers: None,
                contract: None,
            };
            (shape.name, case)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::{MAX_SWITCH_ARMS, generate};

    #[test]
    fn switch_selects_exact_words_and_the_default() {
        let mut case = generate(1, 3);
        case.inputs = vec![[0, 0], [1 << 63, 0], [u64::MAX, 0], [1, 0], [0, 3]];
        case.steps = vec![Step::Switch {
            cases: vec![
                (0, Op::Add, 1),
                (1 << 63, Op::SignedShr, 63),
                (u64::MAX, Op::Sub, 1),
            ],
            default: (Op::Mul, 2),
        }];
        assert_eq!(
            case.expected(),
            vec![1, u64::MAX, u64::MAX - 1, 2, 2 ^ (3 << 17)]
        );
        case.inputs = vec![[0, 0]];
        case.steps = vec![
            Step::Scalar {
                op: Op::Add,
                immediate: 1,
            },
            Step::Switch {
                cases: vec![(1, Op::Sub, 21)],
                default: (Op::Add, 0),
            },
        ];
        assert_eq!(case.expected(), vec![u64::MAX - 19]);
    }

    #[test]
    fn switch_bounds_reject_duplicate_labels_and_excess_arms() {
        let mut case = corpus()
            .into_iter()
            .find(|entry| entry.0 == "maximum")
            .unwrap()
            .1;
        case.validate().unwrap();
        if let Step::Switch { cases, .. } = &mut case.steps[0] {
            assert_eq!(cases.len(), MAX_SWITCH_ARMS);
            cases.push((32, Op::Add, 0));
        }
        assert!(case.validate().is_err());
        case.steps = vec![Step::Switch {
            cases: vec![(u64::MAX, Op::Add, 1), (u64::MAX, Op::Sub, 2)],
            default: (Op::Xor, 0),
        }];
        assert!(case.validate().is_err());
        case.steps = vec![Step::Switch {
            cases: vec![],
            default: (Op::Add, 1),
        }];
        case.inputs = vec![[u64::MAX, 0]];
        assert_eq!(case.expected(), vec![0]);
    }
}
