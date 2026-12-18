//! Check a finite process network against a compiled net under bounded channels.
//!
//! The first fixture has two deterministic processes and two ordered channels.
//! The reference and the net engine explore the same finite domain.
//! Capacity one must reach a deadlock, and capacity two must complete.
//! This is a finite conformance result, not a translation theorem.

use super::{CommonOptions, Outcome, Session, hash_file};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

const SCHEMA: u32 = 1;
const PROFILE: &str = "process-net-v1";
const VOCABULARY: &str = "process-net-rules-v1";
const TRUST: &str = concat!(
    "A finite interpreter and a versioned rule engine explored the declared process and channel bounds. ",
    "This is a bounded conformance result. ",
    "It is not a general process-to-net translation proof, a concurrency proof, or a hardware claim."
);
const DISTINCT: &str = r#"{
  "schema": 1,
  "name": "two-process-distinct",
  "processes": [
    {"role": "p", "sends": [7, 11]},
    {"role": "q", "sends": [13, 17]}
  ],
  "channels": [
    {"from": "p", "to": "q", "capacity": null},
    {"from": "q", "to": "p", "capacity": null}
  ]
}"#;

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[arg(long, default_value_t = 4096, value_parser = clap::value_parser!(u64).range(1..))]
    pub max_states: u64,
    #[arg(long)]
    pub replay: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Role {
    P,
    Q,
}

impl Role {
    const ALL: [Self; 2] = [Self::P, Self::Q];

    fn index(self) -> usize {
        match self {
            Self::P => 0,
            Self::Q => 1,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::P => "p",
            Self::Q => "q",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Token {
    from: Role,
    sequence: u8,
    payload: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct State {
    phases: [u8; 2],
    channels: [Vec<Token>; 2],
    outputs: [Vec<Token>; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Program {
    schema: u32,
    name: String,
    processes: Vec<Process>,
    channels: Vec<Channel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Process {
    role: Role,
    sends: [u64; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Channel {
    from: Role,
    to: Role,
    capacity: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Net {
    schema: u32,
    vocabulary: String,
    processes: Vec<Process>,
    channels: Vec<Channel>,
    rules: Vec<Rule>,
    readback: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    id: String,
    kind: EventKind,
    role: Role,
    phase: u8,
    channel: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum EventKind {
    Send,
    Receive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Event {
    role: Role,
    kind: EventKind,
    phase: u8,
    channel: usize,
    token: Token,
    queue_len: usize,
}

#[derive(Debug, Clone)]
struct Step {
    state: State,
    event: Event,
}

#[derive(Debug, Clone)]
struct Route {
    state: State,
    events: Vec<Event>,
}

#[derive(Debug, Clone, Default)]
struct Exploration {
    completion: Option<Route>,
    deadlock: Option<Route>,
    states: usize,
    transitions: usize,
    queue_high_water: usize,
    sends: usize,
    receives: usize,
    limit_hit: bool,
}

#[derive(Debug, Clone, Serialize)]
struct RunReport {
    completion: bool,
    deadlock: bool,
    states: usize,
    transitions: usize,
    limit_hit: bool,
    valid: bool,
    outputs: Option<[Vec<Token>; 2]>,
    events: Vec<Event>,
    deadlock_state: Option<State>,
    detail: String,
}

#[derive(Debug, Clone, Serialize)]
struct CaseTiming {
    construction_us: u64,
    search_us: u64,
    readback_us: u64,
    total_us: u64,
}

#[derive(Debug, Clone, Serialize)]
struct CaseThroughput {
    reference_states: usize,
    net_states: usize,
    reference_transitions: usize,
    net_transitions: usize,
    queue_high_water: usize,
    sends: usize,
    receives: usize,
    states_per_second: f64,
    transitions_per_second: f64,
}

#[derive(Debug, Clone, Serialize)]
struct Continuation {
    decision: &'static str,
    rationale: String,
}

#[derive(Debug, Clone, Serialize)]
struct ControlRecord {
    id: &'static str,
    expected: &'static str,
    observed: String,
    passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Artifact {
    path: String,
    blake3: String,
    bytes: u64,
}

#[derive(Debug, Serialize)]
struct CaseReport {
    name: String,
    program: Artifact,
    net: Artifact,
    unbounded: RunReport,
    capacity_one: RunReport,
    capacity_two: RunReport,
    controls: Vec<ControlRecord>,
    timing: CaseTiming,
    throughput: Option<CaseThroughput>,
    passed: bool,
    detail: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Identity {
    schema: u32,
    profile: String,
    max_states: u64,
    cases: std::collections::BTreeMap<String, CaseIdentity>,
}

#[derive(Debug, Serialize, Deserialize)]
struct CaseIdentity {
    program: Artifact,
    net: Artifact,
}

#[derive(Debug, Clone, Serialize)]
struct ReplayCase {
    name: String,
    identities_match: bool,
    observation_match: bool,
}

#[derive(Debug, Clone, Serialize)]
struct ReplayReport {
    source: String,
    identities_match: bool,
    original_outcome: Option<Outcome>,
    cases: Vec<ReplayCase>,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    outcome: Outcome,
    passed: bool,
    trust: &'static str,
    detail: String,
    max_states: u64,
    cases: Vec<CaseReport>,
    continuation: Continuation,
    replay: Option<ReplayReport>,
}

struct CaseRun {
    unbounded: RunReport,
    capacity_one: RunReport,
    capacity_two: RunReport,
    controls: Vec<ControlRecord>,
    timing: CaseTiming,
    throughput: Option<CaseThroughput>,
    passed: bool,
    detail: String,
    net: Net,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let report = match if let Some(retained) = &options.replay {
        replay(&mut session, &options, retained)
    } else {
        fresh(&mut session, &options)
    } {
        Ok(report) => report,
        Err(error) => Report {
            schema: SCHEMA,
            profile: PROFILE,
            outcome: Outcome::from_error(&error),
            passed: false,
            trust: TRUST,
            detail: super::sentence(format!("The process-net check failed: {error:#}")),
            max_states: options.max_states,
            cases: Vec::new(),
            continuation: Continuation {
                decision: "stop",
                rationale: "The process-net check did not complete.".to_owned(),
            },
            replay: None,
        },
    };
    session.finish(&report, report.passed)
}

fn fresh(session: &mut Session, options: &Options) -> Result<Report> {
    let distinct: Program =
        serde_json::from_str(DISTINCT).context("The embedded program decodes")?;
    validate_program(&distinct)?;
    let mut repeated = distinct.clone();
    repeated.name = "two-process-repeated".to_owned();
    for process in &mut repeated.processes {
        process.sends = [5, 5];
    }
    let programs = [("distinct", distinct), ("repeated", repeated)];
    let mut cases = Vec::new();
    let mut identity = Identity {
        schema: SCHEMA,
        profile: PROFILE.to_owned(),
        max_states: options.max_states,
        cases: std::collections::BTreeMap::new(),
    };
    for (name, program) in programs {
        let run = evaluate_case(&program, options.max_states)?;
        let program_artifact = write_artifact(session, &format!("programs/{name}.json"), &program)?;
        let net_artifact = write_artifact(session, &format!("nets/{name}.json"), &run.net)?;
        identity.cases.insert(
            name.to_owned(),
            CaseIdentity {
                program: program_artifact.clone(),
                net: net_artifact.clone(),
            },
        );
        cases.push(CaseReport {
            name: name.to_owned(),
            program: program_artifact,
            net: net_artifact,
            unbounded: run.unbounded,
            capacity_one: run.capacity_one,
            capacity_two: run.capacity_two,
            controls: run.controls,
            timing: run.timing,
            throughput: run.throughput,
            passed: run.passed,
            detail: run.detail,
        });
    }
    session.write("identity.json", &identity)?;
    let passed = cases.iter().all(|case| case.passed);
    let outcome = if passed {
        Outcome::Pass
    } else if cases.iter().any(|case| {
        case.unbounded.limit_hit || case.capacity_one.limit_hit || case.capacity_two.limit_hit
    }) {
        Outcome::Unsupported
    } else {
        Outcome::Fail
    };
    let detail = if passed {
        "Both payload cases completed with capacity two, deadlocked with capacity one, and kept the net observations equal to the reference.".to_owned()
    } else {
        cases
            .iter()
            .find(|case| !case.passed)
            .map(|case| case.detail.clone())
            .filter(|detail| !detail.is_empty())
            .unwrap_or_else(|| "The process-net comparison is incomplete.".to_owned())
    };
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        outcome,
        passed,
        trust: TRUST,
        detail,
        max_states: options.max_states,
        cases,
        continuation: if passed {
            Continuation {
                decision: "continue",
                rationale: "The first fixture keeps the net observations equal to the reference. More finite streaming fixtures are justified.".to_owned(),
            }
        } else {
            Continuation {
                decision: "stop",
                rationale: "The first fixture did not meet its conformance gate.".to_owned(),
            }
        },
        replay: None,
    })
}

fn evaluate_case(program: &Program, max_states: u64) -> Result<CaseRun> {
    let start = Instant::now();
    let construction = Instant::now();
    let net = compile(program);
    validate_net(&net)?;
    let cap1 = with_capacity(program, 1);
    let cap1_net = compile(&cap1);
    let cap2 = with_capacity(program, 2);
    let cap2_net = compile(&cap2);
    let construction_us = construction.elapsed().as_micros() as u64;
    let search = Instant::now();
    let reference = explore(max_states, |state| reference_steps(program, state));
    let net_unbounded = explore(max_states, |state| net_steps(&net, state));
    let reference_one = explore(max_states, |state| reference_steps(&cap1, state));
    let net_one = explore(max_states, |state| net_steps(&cap1_net, state));
    let reference_two = explore(max_states, |state| reference_steps(&cap2, state));
    let net_two = explore(max_states, |state| net_steps(&cap2_net, state));
    let controls = controls(program, &reference, &reference_one);
    let search_us = search.elapsed().as_micros() as u64;
    let readback = Instant::now();
    let unbounded = run_report(&reference, &net_unbounded, program);
    let capacity_one = run_report(&reference_one, &net_one, &cap1);
    let capacity_two = run_report(&reference_two, &net_two, &cap2);
    let unbounded_match = reference.completion.is_some()
        && net_unbounded.completion.is_some()
        && reference
            .completion
            .as_ref()
            .map(|path| &path.state.outputs)
            == net_unbounded
                .completion
                .as_ref()
                .map(|path| &path.state.outputs)
        && reference.completion.as_ref().map(|path| &path.events)
            == net_unbounded.completion.as_ref().map(|path| &path.events);
    let one_match = reference_one.deadlock.is_some()
        && net_one.deadlock.is_some()
        && reference_one.completion.is_none()
        && net_one.completion.is_none()
        && reference_one.deadlock.as_ref().map(|path| &path.state)
            == net_one.deadlock.as_ref().map(|path| &path.state);
    let two_match = reference_two.completion.is_some()
        && net_two.completion.is_some()
        && reference_two
            .completion
            .as_ref()
            .map(|path| &path.state.outputs)
            == net_two.completion.as_ref().map(|path| &path.state.outputs)
        && reference_two.completion.as_ref().map(|path| &path.events)
            == net_two.completion.as_ref().map(|path| &path.events);
    let controls_ok = controls.iter().all(|control| control.passed);
    let limit = reference.limit_hit
        || net_unbounded.limit_hit
        || reference_one.limit_hit
        || net_one.limit_hit
        || reference_two.limit_hit
        || net_two.limit_hit;
    let passed = unbounded_match && one_match && two_match && controls_ok && !limit;
    let throughput = if unbounded_match && two_match {
        let reference_states = reference.states + reference_two.states;
        let net_states = net_unbounded.states + net_two.states;
        let reference_transitions = reference.transitions + reference_two.transitions;
        let net_transitions = net_unbounded.transitions + net_two.transitions;
        let queue_high_water = [
            reference.queue_high_water,
            net_unbounded.queue_high_water,
            reference_two.queue_high_water,
            net_two.queue_high_water,
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        let sends = reference.sends + net_unbounded.sends + reference_two.sends + net_two.sends;
        let receives =
            reference.receives + net_unbounded.receives + reference_two.receives + net_two.receives;
        let seconds = search_us as f64 / 1_000_000.0;
        let total_states = (reference_states + net_states) as f64;
        let total_transitions = (reference_transitions + net_transitions) as f64;
        Some(CaseThroughput {
            reference_states,
            net_states,
            reference_transitions,
            net_transitions,
            queue_high_water,
            sends,
            receives,
            states_per_second: if seconds > 0.0 {
                total_states / seconds
            } else {
                0.0
            },
            transitions_per_second: if seconds > 0.0 {
                total_transitions / seconds
            } else {
                0.0
            },
        })
    } else {
        None
    };
    let readback_us = readback.elapsed().as_micros() as u64;
    let total_us = start.elapsed().as_micros() as u64;
    let detail = if limit {
        "The finite search hit the state limit.".to_owned()
    } else if !unbounded_match {
        "The unbounded reference and net observations differ.".to_owned()
    } else if !one_match {
        "Capacity one did not produce the same deadlock in both engines.".to_owned()
    } else if !two_match {
        "Capacity two did not produce the same completion in both engines.".to_owned()
    } else if !controls_ok {
        "A declared control did not keep its expected result.".to_owned()
    } else {
        String::new()
    };
    Ok(CaseRun {
        unbounded,
        capacity_one,
        capacity_two,
        controls,
        timing: CaseTiming {
            construction_us,
            search_us,
            readback_us,
            total_us,
        },
        throughput,
        passed,
        detail,
        net,
    })
}

fn run_report(reference: &Exploration, net: &Exploration, program: &Program) -> RunReport {
    let path = reference
        .completion
        .as_ref()
        .or(reference.deadlock.as_ref());
    let valid = path.is_none_or(|path| state_valid(&path.state, program));
    RunReport {
        completion: reference.completion.is_some() && net.completion.is_some(),
        deadlock: reference.deadlock.is_some() && net.deadlock.is_some(),
        states: reference.states,
        transitions: reference.transitions,
        limit_hit: reference.limit_hit || net.limit_hit,
        valid,
        outputs: reference
            .completion
            .as_ref()
            .map(|path| path.state.outputs.clone()),
        events: reference
            .completion
            .as_ref()
            .or(reference.deadlock.as_ref())
            .map(|path| path.events.clone())
            .unwrap_or_default(),
        deadlock_state: reference.deadlock.as_ref().map(|path| path.state.clone()),
        detail: format!(
            "reference states {}, net states {}",
            reference.states, net.states
        ),
    }
}

fn controls(
    program: &Program,
    reference: &Exploration,
    reference_one: &Exploration,
) -> Vec<ControlRecord> {
    let baseline = reference
        .completion
        .as_ref()
        .map(|path| path.state.outputs.clone())
        .unwrap_or_default();
    let swapped = explore(4096, |state| {
        reference_steps_with(program, state, true, false, false)
    });
    let swapped_outputs = swapped
        .completion
        .as_ref()
        .map(|path| path.state.outputs.clone())
        .unwrap_or_default();
    let dropped = explore(4096, |state| {
        reference_steps_with(program, state, false, true, false)
    });
    let dropped_outputs = dropped
        .completion
        .as_ref()
        .map(|path| path.state.outputs.clone())
        .unwrap_or_default();
    let duplicated = explore(4096, |state| {
        reference_steps_with(program, state, false, false, true)
    });
    let duplicated_outputs = duplicated
        .completion
        .as_ref()
        .map(|path| path.state.outputs.clone())
        .unwrap_or_default();
    let off_by_one = explore(4096, |state| {
        reference_steps(&with_capacity(program, 2), state)
    });
    let premature = State {
        phases: [1, 1],
        channels: [vec![], vec![]],
        outputs: [vec![], vec![]],
    };
    let mut spurious = State::initial();
    spurious.channels[0].push(Token {
        from: Role::P,
        sequence: 0,
        payload: 0,
    });
    spurious.channels[0].push(Token {
        from: Role::P,
        sequence: 1,
        payload: 0,
    });
    let spurious_program = with_capacity(program, 1);
    vec![
        ControlRecord {
            id: "swapped-fifo",
            expected: "outputs differ",
            observed: if swapped_outputs == baseline {
                "same"
            } else {
                "differ"
            }
            .to_owned(),
            passed: swapped_outputs != baseline,
        },
        ControlRecord {
            id: "dropped-token",
            expected: "outputs differ",
            observed: if dropped_outputs == baseline {
                "same"
            } else {
                "differ"
            }
            .to_owned(),
            passed: dropped_outputs != baseline,
        },
        ControlRecord {
            id: "duplicated-token",
            expected: "outputs differ",
            observed: if duplicated_outputs == baseline {
                "same"
            } else {
                "differ"
            }
            .to_owned(),
            passed: duplicated_outputs != baseline,
        },
        ControlRecord {
            id: "off-by-one-capacity",
            expected: "completion replaces the deadlock",
            observed: if off_by_one.completion.is_some() && off_by_one.deadlock.is_none() {
                "completion"
            } else {
                "no completion"
            }
            .to_owned(),
            passed: off_by_one.completion.is_some() && off_by_one.deadlock.is_none(),
        },
        ControlRecord {
            id: "premature-completion",
            expected: "completion is rejected",
            observed: if premature.complete() {
                "accepted"
            } else {
                "rejected"
            }
            .to_owned(),
            passed: !premature.complete(),
        },
        ControlRecord {
            id: "spurious-wakeup",
            expected: "overflow state is invalid",
            observed: if state_valid(&spurious, &spurious_program) {
                "valid"
            } else {
                "invalid"
            }
            .to_owned(),
            passed: !state_valid(&spurious, &spurious_program),
        },
        ControlRecord {
            id: "capacity-one-deadlock",
            expected: "no completion",
            observed: if reference_one.completion.is_none() {
                "deadlock"
            } else {
                "completion"
            }
            .to_owned(),
            passed: reference_one.completion.is_none() && reference_one.deadlock.is_some(),
        },
    ]
}

fn reference_steps(program: &Program, state: &State) -> Vec<Step> {
    reference_steps_with(program, state, false, false, false)
}

fn reference_steps_with(
    program: &Program,
    state: &State,
    receive_last: bool,
    drop_output: bool,
    duplicate_output: bool,
) -> Vec<Step> {
    let mut steps = Vec::new();
    for role in Role::ALL {
        let phase = state.phase(role);
        if phase < 2 {
            let channel = program.out_channel(role);
            if capacity_allows(&program.channels[channel], state.channels[channel].len()) {
                let token = Token {
                    from: role,
                    sequence: phase,
                    payload: program.process(role).sends[phase as usize],
                };
                let mut next = state.clone();
                next.channels[channel].push(token.clone());
                next.phases[role.index()] += 1;
                steps.push(Step {
                    state: next,
                    event: Event {
                        role,
                        kind: EventKind::Send,
                        phase,
                        channel,
                        token,
                        queue_len: state.channels[channel].len() + 1,
                    },
                });
            }
        } else if phase < 4 {
            let channel = program.in_channel(role);
            if state.channels[channel].is_empty() {
                continue;
            }
            let token = if receive_last {
                state.channels[channel].last().cloned()
            } else {
                state.channels[channel].first().cloned()
            };
            let Some(token) = token else {
                continue;
            };
            let mut next = state.clone();
            if receive_last {
                next.channels[channel].pop();
            } else {
                next.channels[channel].remove(0);
            }
            if !drop_output {
                next.outputs[role.index()].push(token.clone());
                if duplicate_output {
                    next.outputs[role.index()].push(token.clone());
                }
            }
            next.phases[role.index()] += 1;
            steps.push(Step {
                state: next,
                event: Event {
                    role,
                    kind: EventKind::Receive,
                    phase,
                    channel,
                    token,
                    queue_len: state.channels[channel].len() - 1,
                },
            });
        }
    }
    steps
}

fn net_steps(net: &Net, state: &State) -> Vec<Step> {
    let mut steps = Vec::new();
    for rule in &net.rules {
        if state.phase(rule.role) != rule.phase {
            continue;
        }
        match rule.kind {
            EventKind::Send => {
                if !capacity_allows(
                    &net.channels[rule.channel],
                    state.channels[rule.channel].len(),
                ) {
                    continue;
                }
                let token = Token {
                    from: rule.role,
                    sequence: rule.phase,
                    payload: net
                        .processes
                        .iter()
                        .find(|process| process.role == rule.role)
                        .map(|process| process.sends[rule.phase as usize])
                        .unwrap_or(0),
                };
                let mut next = state.clone();
                next.channels[rule.channel].push(token.clone());
                next.phases[rule.role.index()] += 1;
                steps.push(Step {
                    state: next,
                    event: Event {
                        role: rule.role,
                        kind: EventKind::Send,
                        phase: rule.phase,
                        channel: rule.channel,
                        token,
                        queue_len: state.channels[rule.channel].len() + 1,
                    },
                });
            }
            EventKind::Receive => {
                let Some(token) = state.channels[rule.channel].first().cloned() else {
                    continue;
                };
                let mut next = state.clone();
                next.channels[rule.channel].remove(0);
                next.outputs[rule.role.index()].push(token.clone());
                next.phases[rule.role.index()] += 1;
                steps.push(Step {
                    state: next,
                    event: Event {
                        role: rule.role,
                        kind: EventKind::Receive,
                        phase: rule.phase,
                        channel: rule.channel,
                        token,
                        queue_len: state.channels[rule.channel].len() - 1,
                    },
                });
            }
        }
    }
    steps
}

fn explore<F>(max_states: u64, steps: F) -> Exploration
where
    F: Fn(&State) -> Vec<Step>,
{
    let initial = State::initial();
    let mut visited = BTreeSet::from([initial.clone()]);
    let mut queue = VecDeque::from([(initial, Vec::new())]);
    let mut result = Exploration::default();
    while let Some((state, events)) = queue.pop_front() {
        result.states += 1;
        if state.complete() {
            result.completion = Some(Route { state, events });
            break;
        }
        let next = steps(&state);
        result.transitions += next.len();
        for step in &next {
            result.queue_high_water = result.queue_high_water.max(step.event.queue_len);
            match step.event.kind {
                EventKind::Send => result.sends += 1,
                EventKind::Receive => result.receives += 1,
            }
        }
        if next.is_empty() && result.deadlock.is_none() {
            result.deadlock = Some(Route {
                state: state.clone(),
                events: events.clone(),
            });
        }
        for step in next {
            if !visited.insert(step.state.clone()) {
                continue;
            }
            let mut path = events.clone();
            path.push(step.event);
            queue.push_back((step.state, path));
        }
        if result.states as u64 >= max_states {
            result.limit_hit = true;
            break;
        }
    }
    result
}

fn compile(program: &Program) -> Net {
    let mut rules = Vec::new();
    for process in &program.processes {
        for phase in 0..2 {
            rules.push(Rule {
                id: format!("send-{}-{phase}", process.role.name()),
                kind: EventKind::Send,
                role: process.role,
                phase,
                channel: program.out_channel(process.role),
            });
        }
        for phase in 2..4 {
            rules.push(Rule {
                id: format!("recv-{}-{phase}", process.role.name()),
                kind: EventKind::Receive,
                role: process.role,
                phase,
                channel: program.in_channel(process.role),
            });
        }
    }
    Net {
        schema: SCHEMA,
        vocabulary: VOCABULARY.to_owned(),
        processes: program.processes.clone(),
        channels: program.channels.clone(),
        rules,
        readback: "process outputs in receive order".to_owned(),
    }
}

fn validate_program(program: &Program) -> Result<()> {
    ensure!(
        program.schema == SCHEMA,
        "The program schema is not {SCHEMA}"
    );
    ensure!(
        program.processes.len() == 2,
        "The program needs two processes"
    );
    ensure!(
        program.channels.len() == 2,
        "The program needs two channels"
    );
    for role in Role::ALL {
        ensure!(
            program
                .processes
                .iter()
                .filter(|process| process.role == role)
                .count()
                == 1,
            "The program needs one {} process",
            role.name()
        );
        ensure!(
            program
                .channels
                .iter()
                .filter(|channel| channel.from == role)
                .count()
                == 1,
            "The program needs one outgoing {} channel",
            role.name()
        );
        ensure!(
            program
                .channels
                .iter()
                .filter(|channel| channel.to == role)
                .count()
                == 1,
            "The program needs one incoming {} channel",
            role.name()
        );
    }
    for channel in &program.channels {
        ensure!(
            channel.capacity.is_none_or(|capacity| capacity > 0),
            "The channel capacity must exceed zero"
        );
    }
    Ok(())
}

fn validate_net(net: &Net) -> Result<()> {
    ensure!(net.schema == SCHEMA, "The net schema is not {SCHEMA}");
    ensure!(
        net.vocabulary == VOCABULARY,
        "The net vocabulary is not {VOCABULARY}"
    );
    ensure!(net.rules.len() == 8, "The net needs eight rules");
    let mut ids = BTreeSet::new();
    for rule in &net.rules {
        ensure!(ids.insert(rule.id.clone()), "The rule {} repeats", rule.id);
        ensure!(
            rule.channel < net.channels.len(),
            "The rule {} names an unknown channel",
            rule.id
        );
        match rule.kind {
            EventKind::Send => ensure!(rule.phase < 2, "A send rule uses a receive phase"),
            EventKind::Receive => {
                ensure!(
                    (2..4).contains(&rule.phase),
                    "A receive rule uses a send phase"
                )
            }
        }
    }
    Ok(())
}

impl State {
    fn initial() -> Self {
        Self {
            phases: [0, 0],
            channels: [Vec::new(), Vec::new()],
            outputs: [Vec::new(), Vec::new()],
        }
    }

    fn phase(&self, role: Role) -> u8 {
        self.phases[role.index()]
    }

    fn complete(&self) -> bool {
        self.phases == [4, 4] && self.outputs.iter().all(|output| output.len() == 2)
    }
}

fn state_valid(state: &State, program: &Program) -> bool {
    state.phases.iter().all(|phase| *phase <= 4)
        && state.outputs.iter().all(|output| output.len() <= 2)
        && state.channels.iter().enumerate().all(|(index, channel)| {
            program.channels[index]
                .capacity
                .is_none_or(|capacity| channel.len() as u64 <= capacity)
        })
}

impl Program {
    fn process(&self, role: Role) -> &Process {
        self.processes
            .iter()
            .find(|process| process.role == role)
            .expect("A validated program has both processes")
    }

    fn out_channel(&self, role: Role) -> usize {
        self.channels
            .iter()
            .position(|channel| channel.from == role)
            .expect("A validated program has both outgoing channels")
    }

    fn in_channel(&self, role: Role) -> usize {
        self.channels
            .iter()
            .position(|channel| channel.to == role)
            .expect("A validated program has both incoming channels")
    }
}

fn capacity_allows(channel: &Channel, len: usize) -> bool {
    channel
        .capacity
        .is_none_or(|capacity| (len as u64) < capacity)
}

fn with_capacity(program: &Program, capacity: u64) -> Program {
    let mut program = program.clone();
    for channel in &mut program.channels {
        channel.capacity = Some(capacity);
    }
    program
}

fn write_artifact<T: Serialize>(session: &Session, path: &str, value: &T) -> Result<Artifact> {
    session.write(path, value)?;
    let full = session.root.join(path);
    artifact(&session.root, &full)
}

fn artifact(root: &Path, path: &Path) -> Result<Artifact> {
    let path = fs::canonicalize(path)
        .with_context(|| format!("Resolve the artifact at {}", path.display()))?;
    let relative = path
        .strip_prefix(root)
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().into_owned());
    Ok(Artifact {
        path: relative,
        blake3: hash_file(&path)?,
        bytes: fs::metadata(&path)?.len(),
    })
}

fn matches(root: &Path, artifact: &Artifact) -> bool {
    hash_file(&root.join(&artifact.path)).is_ok_and(|hash| hash == artifact.blake3)
}

fn replay(_session: &mut Session, _options: &Options, source: &Path) -> Result<Report> {
    let identity: Identity = serde_json::from_slice(
        &fs::read(source.join("identity.json"))
            .with_context(|| format!("Read the retained identity at {}", source.display()))?,
    )
    .context("The retained identity does not decode")?;
    ensure!(
        identity.schema == SCHEMA && identity.profile == PROFILE,
        "The retained identity is not a {PROFILE} schema {SCHEMA} identity"
    );
    let original = fs::read(source.join("report.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let original_outcome = original
        .as_ref()
        .and_then(|value| value.get("outcome"))
        .and_then(|value| serde_json::from_value(value.clone()).ok());
    let original_passed = original
        .as_ref()
        .and_then(|value| value.get("passed"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut cases = Vec::new();
    let mut all_match = true;
    for (name, case) in &identity.cases {
        let program_path = source.join(&case.program.path);
        let program: Program =
            serde_json::from_slice(&fs::read(&program_path).with_context(|| {
                format!("Read the retained program at {}", program_path.display())
            })?)
            .context("The retained program does not decode")?;
        let identities_match = matches(source, &case.program) && matches(source, &case.net);
        all_match &= identities_match;
        let run = evaluate_case(&program, identity.max_states)?;
        let net = compile(&program);
        let retained_net: Net = serde_json::from_slice(
            &fs::read(source.join(&case.net.path))
                .with_context(|| format!("Read the retained net at {}", case.net.path))?,
        )
        .context("The retained net does not decode")?;
        let net_match = serde_json::to_value(&net).ok() == serde_json::to_value(&retained_net).ok();
        let original_case = original
            .as_ref()
            .and_then(|value| value.get("cases"))
            .and_then(|value| value.as_array())
            .and_then(|cases| {
                cases
                    .iter()
                    .find(|case| case.get("name").and_then(Value::as_str) == Some(name))
            });
        let observation_match = original_case.is_some_and(|original_case| {
            let unbounded = serde_json::to_value(&run.unbounded).ok();
            let one = serde_json::to_value(&run.capacity_one).ok();
            let two = serde_json::to_value(&run.capacity_two).ok();
            unbounded.as_ref() == original_case.get("unbounded")
                && one.as_ref() == original_case.get("capacity_one")
                && two.as_ref() == original_case.get("capacity_two")
                && run.passed
                    == original_case
                        .get("passed")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
        });
        all_match &= identities_match && net_match && observation_match;
        cases.push(ReplayCase {
            name: name.clone(),
            identities_match: identities_match && net_match,
            observation_match,
        });
    }
    let passed = all_match && original_passed && !identity.cases.is_empty();
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        outcome: if passed { Outcome::Pass } else { Outcome::Fail },
        passed,
        trust: TRUST,
        detail: if passed {
            "The retained programs, nets, and case observations match the replay.".to_owned()
        } else if !all_match {
            "A retained program, net, or case observation differs from the replay.".to_owned()
        } else {
            "The retained report did not pass, so the replay does not pass.".to_owned()
        },
        max_states: identity.max_states,
        cases: Vec::new(),
        continuation: if passed {
            Continuation {
                decision: "continue",
                rationale: "The replay reproduces the first finite streaming fixture.".to_owned(),
            }
        } else {
            Continuation {
                decision: "stop",
                rationale: "The replay did not reproduce the first fixture.".to_owned(),
            }
        },
        replay: Some(ReplayReport {
            source: source.display().to_string(),
            identities_match: all_match,
            original_outcome,
            cases,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program() -> Program {
        serde_json::from_str(DISTINCT).expect("The program decodes")
    }

    #[test]
    fn the_unbounded_reference_completes() {
        let program = program();
        let run = explore(4096, |state| reference_steps(&program, state));
        assert!(run.completion.is_some());
        assert!(run.deadlock.is_none());
        let outputs = run.completion.expect("The run completes").state.outputs;
        assert_eq!(outputs[0].len(), 2);
        assert_eq!(outputs[1].len(), 2);
    }

    #[test]
    fn capacity_one_deadlocks() {
        let program = with_capacity(&program(), 1);
        let run = explore(4096, |state| reference_steps(&program, state));
        assert!(run.completion.is_none());
        assert!(run.deadlock.is_some());
        assert_eq!(
            run.deadlock.expect("The run deadlocks").state.phases,
            [1, 1]
        );
    }

    #[test]
    fn capacity_two_completes() {
        let program = with_capacity(&program(), 2);
        let run = explore(4096, |state| reference_steps(&program, state));
        assert!(run.completion.is_some());
        assert!(run.deadlock.is_none());
    }

    #[test]
    fn the_net_matches_the_reference_unbounded() {
        let program = program();
        let net = compile(&program);
        let reference = explore(4096, |state| reference_steps(&program, state));
        let net = explore(4096, |state| net_steps(&net, state));
        assert_eq!(
            reference
                .completion
                .expect("The reference completes")
                .state
                .outputs,
            net.completion.expect("The net completes").state.outputs
        );
    }

    #[test]
    fn the_exploration_counts_sends_and_queue_depth() {
        let program = program();
        let run = explore(4096, |state| reference_steps(&program, state));
        assert!(run.sends > 0);
        assert!(run.receives > 0);
        assert!(run.queue_high_water >= 1);
    }

    #[test]
    fn a_capacity_one_overflow_is_invalid() {
        let program = with_capacity(&program(), 1);
        let mut state = State::initial();
        state.channels[0].push(Token {
            from: Role::P,
            sequence: 0,
            payload: 0,
        });
        state.channels[0].push(Token {
            from: Role::P,
            sequence: 1,
            payload: 0,
        });
        assert!(!state_valid(&state, &program));
    }
}
