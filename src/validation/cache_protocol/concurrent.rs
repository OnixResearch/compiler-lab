//! Finite BuildCache operations with per-key locks and one global lock.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use stateright::{Checker, HasDiscoveries, Model, Property};
use std::collections::BTreeSet;

pub(super) const UNSEALED_PROPERTY: &str = "interruption cannot publish an unsealed entry";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub actors: u8,
    pub keys: u8,
    pub unsealed_control: bool,
}

impl Config {
    pub fn validate(self) -> Result<Self> {
        ensure!((2..=3).contains(&self.actors), "Actor count must be 2 or 3");
        ensure!((2..=3).contains(&self.keys), "Key count must be 2 or 3");
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Operation {
    Publish,
    Copy,
    Evict,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Choose,
    Key,
    Global,
    Start,
    Installed,
    Sealed,
    Renamed,
    Binary,
    Mapping,
    Release,
    RecoverKey,
    RecoverGlobal,
    Recover,
    Done,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
struct Actor {
    phase: Phase,
    key: u8,
    operation: Operation,
    interrupted: bool,
    temporary: bool,
    sealed: bool,
    observed: u8,
    binary: u8,
    mapping: u8,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
struct Entry {
    identity: u8,
    sealed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct State {
    actors: [Actor; 3],
    entries: [Entry; 3],
    key_locks: [Option<u8>; 3],
    global: Option<u8>,
    partial_read: bool,
    interrupted_copy: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Action {
    Choose {
        actor: u8,
        key: u8,
        operation: Operation,
    },
    Key {
        actor: u8,
    },
    Global {
        actor: u8,
    },
    Install {
        actor: u8,
    },
    Seal {
        actor: u8,
    },
    Rename {
        actor: u8,
    },
    Lookup {
        actor: u8,
    },
    CopyBinary {
        actor: u8,
    },
    CopyMapping {
        actor: u8,
    },
    Evict {
        actor: u8,
        key: u8,
    },
    Interrupt {
        actor: u8,
    },
    Recover {
        actor: u8,
    },
    Release {
        actor: u8,
    },
}

pub(super) struct Protocol {
    config: Config,
}

impl Protocol {
    pub fn new(config: Config) -> Result<Self> {
        Ok(Self {
            config: config.validate()?,
        })
    }

    fn initial(&self, populated: bool) -> State {
        self.initial_mask(u8::from(populated))
    }

    fn initial_mask(&self, populated: u8) -> State {
        State {
            actors: std::array::from_fn(|actor| Actor {
                phase: if actor < self.config.actors as usize {
                    Phase::Choose
                } else {
                    Phase::Done
                },
                key: 0,
                operation: Operation::Publish,
                interrupted: false,
                temporary: false,
                sealed: false,
                observed: 0,
                binary: 0,
                mapping: 0,
            }),
            entries: std::array::from_fn(|key| Entry {
                identity: if populated & (1 << key) != 0 {
                    4 + key as u8
                } else {
                    0
                },
                sealed: populated & (1 << key) != 0,
            }),
            key_locks: [None; 3],
            global: None,
            partial_read: false,
            interrupted_copy: false,
        }
    }

    pub fn step(&self, state: &State, action: &Action) -> Option<State> {
        let actor = match *action {
            Action::Choose { actor, .. }
            | Action::Key { actor }
            | Action::Global { actor }
            | Action::Install { actor }
            | Action::Seal { actor }
            | Action::Rename { actor }
            | Action::Lookup { actor }
            | Action::CopyBinary { actor }
            | Action::CopyMapping { actor }
            | Action::Evict { actor, .. }
            | Action::Interrupt { actor }
            | Action::Recover { actor }
            | Action::Release { actor } => actor,
        };
        if actor >= self.config.actors {
            return None;
        }
        let old = state.actors.get(actor as usize)?;
        let key = old.key as usize;
        let mut next = *state;
        let current = &mut next.actors[actor as usize];
        match *action {
            Action::Choose { key, operation, .. }
                if old.phase == Phase::Choose && key < self.config.keys =>
            {
                current.key = key;
                current.operation = operation;
                current.phase = Phase::Key;
            }
            Action::Key { .. }
                if matches!(old.phase, Phase::Key | Phase::RecoverKey)
                    && state.key_locks[key].is_none() =>
            {
                next.key_locks[key] = Some(actor);
                current.phase = if old.phase == Phase::Key {
                    Phase::Global
                } else {
                    Phase::RecoverGlobal
                };
            }
            Action::Global { .. }
                if matches!(old.phase, Phase::Global | Phase::RecoverGlobal)
                    && state.global.is_none() =>
            {
                next.global = Some(actor);
                current.phase = if old.phase == Phase::Global {
                    Phase::Start
                } else {
                    Phase::Recover
                };
            }
            Action::Install { .. }
                if old.phase == Phase::Start && old.operation == Operation::Publish =>
            {
                if state.entries[key].identity != 0 {
                    current.phase = Phase::Release;
                } else {
                    current.temporary = true;
                    current.phase = Phase::Installed;
                }
            }
            Action::Seal { .. } if old.phase == Phase::Installed => {
                current.sealed = true;
                current.phase = Phase::Sealed;
            }
            Action::Rename { .. }
                if old.phase == Phase::Sealed
                    || (self.config.unsealed_control && old.phase == Phase::Installed) =>
            {
                next.entries[key] = Entry {
                    identity: actor + 1,
                    sealed: old.sealed,
                };
                current.temporary = false;
                current.phase = Phase::Renamed;
            }
            Action::Lookup { .. }
                if old.phase == Phase::Start && old.operation == Operation::Copy =>
            {
                // Lookup removes abandoned installations under the global lock.
                for other in &mut next.actors {
                    other.temporary = false;
                }
                let current = &mut next.actors[actor as usize];
                current.observed = state.entries[key].identity;
                next.partial_read |= current.observed != 0 && !state.entries[key].sealed;
                current.phase = if current.observed == 0 {
                    Phase::Release
                } else {
                    Phase::Binary
                };
            }
            Action::CopyBinary { .. } if old.phase == Phase::Binary => {
                current.binary = state.entries[key].identity;
                next.interrupted_copy |= current.binary != old.observed;
                current.phase = Phase::Mapping;
            }
            Action::CopyMapping { .. } if old.phase == Phase::Mapping => {
                current.mapping = state.entries[key].identity;
                next.interrupted_copy |= current.mapping != old.observed;
                current.phase = Phase::Release;
            }
            Action::Evict { key: target, .. }
                if old.phase == Phase::Start
                    && old.operation == Operation::Evict
                    && target < self.config.keys =>
            {
                next.entries[target as usize] = Entry::default();
                current.phase = Phase::Release;
            }
            Action::Interrupt { .. }
                if matches!(old.phase, Phase::Installed | Phase::Sealed | Phase::Renamed)
                    && !old.interrupted =>
            {
                current.interrupted = true;
                current.phase = Phase::RecoverKey;
                next.global = None;
                next.key_locks[key] = None;
            }
            Action::Recover { .. } if old.phase == Phase::Recover => {
                for other in &mut next.actors {
                    other.temporary = false;
                }
                let current = &mut next.actors[actor as usize];
                current.sealed = false;
                current.phase = Phase::Start;
            }
            Action::Release { .. } if matches!(old.phase, Phase::Release | Phase::Renamed) => {
                next.global = None;
                next.key_locks[key] = None;
                current.phase = Phase::Done;
            }
            _ => return None,
        }
        Some(next)
    }
}

impl Model for Protocol {
    type State = State;
    type Action = Action;
    fn init_states(&self) -> Vec<State> {
        (0..(1 << self.config.keys))
            .map(|mask| self.initial_mask(mask))
            .collect()
    }
    fn actions(&self, state: &State, actions: &mut Vec<Action>) {
        for actor in 0..self.config.actors {
            let current = &state.actors[actor as usize];
            match current.phase {
                Phase::Choose => {
                    for key in 0..self.config.keys {
                        for operation in [Operation::Publish, Operation::Copy, Operation::Evict] {
                            actions.push(Action::Choose {
                                actor,
                                key,
                                operation,
                            });
                        }
                    }
                }
                Phase::Key | Phase::RecoverKey
                    if state.key_locks[current.key as usize].is_none() =>
                {
                    actions.push(Action::Key { actor })
                }
                Phase::Global | Phase::RecoverGlobal if state.global.is_none() => {
                    actions.push(Action::Global { actor })
                }
                Phase::Start => match current.operation {
                    Operation::Publish => actions.push(Action::Install { actor }),
                    Operation::Copy => actions.push(Action::Lookup { actor }),
                    Operation::Evict => actions
                        .extend((0..self.config.keys).map(|key| Action::Evict { actor, key })),
                },
                Phase::Installed | Phase::Sealed | Phase::Renamed => {
                    if current.phase == Phase::Installed {
                        actions.push(Action::Seal { actor });
                    }
                    if current.phase == Phase::Sealed
                        || (self.config.unsealed_control && current.phase == Phase::Installed)
                    {
                        actions.push(Action::Rename { actor });
                    }
                    if current.phase == Phase::Renamed {
                        actions.push(Action::Release { actor });
                    }
                    if !current.interrupted {
                        actions.push(Action::Interrupt { actor });
                    }
                }
                Phase::Binary => actions.push(Action::CopyBinary { actor }),
                Phase::Mapping => actions.push(Action::CopyMapping { actor }),
                Phase::Recover => actions.push(Action::Recover { actor }),
                Phase::Release => actions.push(Action::Release { actor }),
                _ => {}
            }
        }
    }
    fn next_state(&self, state: &State, action: Action) -> Option<State> {
        self.step(state, &action)
    }
    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::<Self>::always("no partial entry reaches a reader", |_, state| {
                !state.partial_read
            }),
            Property::<Self>::always("copied binary and mapping identities agree", |_, state| {
                state.actors.iter().all(|actor| {
                    actor.mapping == 0
                        || (actor.binary == actor.mapping && actor.mapping == actor.observed)
                })
            }),
            Property::<Self>::always("eviction cannot interrupt a protected copy", |_, state| {
                !state.interrupted_copy
            }),
            Property::<Self>::always(UNSEALED_PROPERTY, |_, state| {
                state
                    .entries
                    .iter()
                    .all(|entry| entry.identity == 0 || entry.sealed)
            }),
            Property::<Self>::eventually(
                "bounded operations complete after at most one interruption per actor",
                |_, state| state.actors.iter().all(|actor| actor.phase == Phase::Done),
            ),
        ]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Counterexample {
    pub config: Config,
    pub property: String,
    pub steps: Vec<(State, Option<Action>)>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Check {
    pub config: Config,
    pub completed: bool,
    pub valid: bool,
    pub distinct_states: usize,
    pub generated_states: usize,
    pub properties: Vec<String>,
    pub counterexample: Option<Counterexample>,
}

pub(super) fn check(config: Config) -> Result<Check> {
    let checker = Protocol::new(config)?
        .checker()
        .finish_when(HasDiscoveries::AnyOf(BTreeSet::new()))
        .spawn_bfs()
        .join();
    let properties = checker.model().properties();
    let mut discoveries = checker.discoveries();
    let failed = properties
        .iter()
        .find(|property| {
            config.unsealed_control
                && property.name == UNSEALED_PROPERTY
                && discoveries.contains_key(property.name)
        })
        .or_else(|| {
            properties
                .iter()
                .find(|property| discoveries.contains_key(property.name))
        });
    let counterexample = failed.map(|property| Counterexample {
        config,
        property: property.name.into(),
        steps: discoveries.remove(property.name).unwrap().into_vec(),
    });
    Ok(Check {
        config,
        completed: checker.is_done(),
        valid: counterexample.is_none(),
        distinct_states: checker.unique_state_count(),
        generated_states: checker.state_count(),
        properties: properties
            .iter()
            .map(|property| property.name.to_owned())
            .collect(),
        counterexample,
    })
}

pub(super) fn replay(saved: Counterexample) -> Result<Check> {
    ensure!(
        saved.config.unsealed_control,
        "The schedule is not an invalid control"
    );
    ensure!(
        !saved.steps.is_empty() && saved.steps.len() <= 128,
        "The schedule length is invalid"
    );
    let model = Protocol::new(saved.config)?;
    let mut state = saved.steps[0].0;
    ensure!(
        model.init_states().contains(&state),
        "The initial state differs"
    );
    for (index, (recorded, action)) in saved.steps.iter().enumerate() {
        ensure!(*recorded == state, "The state differs at step {index}");
        match action {
            Some(action) => {
                ensure!(
                    index + 1 < saved.steps.len(),
                    "The final state has an action"
                );
                state = model
                    .step(&state, action)
                    .context("The schedule action is invalid")?;
            }
            None => ensure!(
                index + 1 == saved.steps.len(),
                "The schedule action is absent"
            ),
        }
    }
    let property = model
        .properties()
        .into_iter()
        .find(|property| property.name == saved.property)
        .context("The schedule property is absent")?;
    ensure!(
        matches!(property.expectation, stateright::Expectation::Always)
            && !(property.condition)(&model, &state),
        "The schedule does not reproduce its safety failure"
    );
    Ok(Check {
        config: saved.config,
        completed: true,
        valid: false,
        distinct_states: saved.steps.len(),
        generated_states: saved.steps.len(),
        properties: vec![saved.property.clone()],
        counterexample: Some(saved),
    })
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Schedule {
    pub config: Config,
    pub scenario: String,
    pub properties: Vec<String>,
    pub model_outcome: String,
    pub negative_control: Option<super::trace::Artifact>,
    pub steps: Vec<(State, Option<Action>)>,
}

pub(super) fn representative(
    config: Config,
    scenario: &str,
    negative_control: Option<super::trace::Artifact>,
) -> Result<Schedule> {
    ensure!(
        !config.unsealed_control,
        "A native schedule must use the correct protocol"
    );
    let model = Protocol::new(config)?;
    let mut actions = Vec::new();
    let populated = scenario == "protected-copy-eviction";
    let first = if populated {
        Operation::Copy
    } else {
        Operation::Publish
    };
    actions.push(Action::Choose {
        actor: 0,
        key: 0,
        operation: first,
    });
    actions.push(Action::Choose {
        actor: 1,
        key: if populated { 1 } else { 0 },
        operation: if populated {
            Operation::Evict
        } else {
            Operation::Copy
        },
    });
    actions.extend([Action::Key { actor: 0 }, Action::Global { actor: 0 }]);
    if populated {
        actions.extend([
            Action::Lookup { actor: 0 },
            Action::CopyBinary { actor: 0 },
            Action::CopyMapping { actor: 0 },
            Action::Release { actor: 0 },
            Action::Key { actor: 1 },
            Action::Global { actor: 1 },
            Action::Evict { actor: 1, key: 0 },
            Action::Release { actor: 1 },
        ]);
    } else {
        actions.push(Action::Install { actor: 0 });
        if scenario == "interrupted-publication-recovery" {
            actions.extend([
                Action::Interrupt { actor: 0 },
                Action::Key { actor: 0 },
                Action::Global { actor: 0 },
                Action::Recover { actor: 0 },
                Action::Install { actor: 0 },
            ]);
        } else {
            ensure!(
                scenario == "publication-visibility",
                "The native scenario is unknown"
            );
        }
        actions.extend([
            Action::Seal { actor: 0 },
            Action::Rename { actor: 0 },
            Action::Release { actor: 0 },
            Action::Key { actor: 1 },
            Action::Global { actor: 1 },
            Action::Lookup { actor: 1 },
            Action::CopyBinary { actor: 1 },
            Action::CopyMapping { actor: 1 },
            Action::Release { actor: 1 },
        ]);
    }
    let mut state = model.initial(populated);
    let mut steps = Vec::new();
    let properties: Vec<_> = model
        .properties()
        .into_iter()
        .filter(|property| matches!(property.expectation, stateright::Expectation::Always))
        .collect();
    for action in actions {
        let next = model
            .step(&state, &action)
            .context("The native model schedule is invalid")?;
        ensure!(
            properties
                .iter()
                .all(|property| (property.condition)(&model, &state)
                    && (property.condition)(&model, &next)),
            "The native model schedule violates a safety property"
        );
        steps.push((state, Some(action)));
        state = next;
    }
    steps.push((state, None));
    Ok(Schedule {
        config,
        scenario: scenario.into(),
        properties: properties
            .iter()
            .map(|property| property.name.to_owned())
            .collect(),
        model_outcome: "safe_model_schedule_prefix".into(),
        negative_control,
        steps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsealed_rename_is_an_invalid_control_but_not_a_real_transition() {
        let correct = Protocol::new(Config {
            actors: 2,
            keys: 2,
            unsealed_control: false,
        })
        .unwrap();
        let broken = Protocol::new(Config {
            unsealed_control: true,
            ..correct.config
        })
        .unwrap();
        let mut state = correct.initial(false);
        for action in [
            Action::Choose {
                actor: 0,
                key: 0,
                operation: Operation::Publish,
            },
            Action::Key { actor: 0 },
            Action::Global { actor: 0 },
            Action::Install { actor: 0 },
        ] {
            state = correct.step(&state, &action).unwrap();
        }
        assert!(correct.step(&state, &Action::Rename { actor: 0 }).is_none());
        let bad = broken.step(&state, &Action::Rename { actor: 0 }).unwrap();
        assert!(!bad.entries[0].sealed);
        state = correct
            .step(&state, &Action::Interrupt { actor: 0 })
            .unwrap();
        assert_eq!(state.entries[0].identity, 0);
        assert!(state.global.is_none());
        assert!(state.key_locks[0].is_none());
    }

    #[test]
    fn an_interruption_after_rename_preserves_the_sealed_entry() {
        let model = Protocol::new(Config {
            actors: 2,
            keys: 2,
            unsealed_control: false,
        })
        .unwrap();
        let mut state = model.initial(false);
        for action in [
            Action::Choose {
                actor: 0,
                key: 0,
                operation: Operation::Publish,
            },
            Action::Key { actor: 0 },
            Action::Global { actor: 0 },
            Action::Install { actor: 0 },
            Action::Seal { actor: 0 },
            Action::Rename { actor: 0 },
            Action::Interrupt { actor: 0 },
            Action::Key { actor: 0 },
            Action::Global { actor: 0 },
            Action::Recover { actor: 0 },
            Action::Install { actor: 0 },
            Action::Release { actor: 0 },
        ] {
            state = model.step(&state, &action).unwrap();
        }
        assert!(state.entries[0].sealed);
        assert_eq!(state.entries[0].identity, 1);
        assert_eq!(state.actors[0].phase, Phase::Done);
        assert!(state.global.is_none());
        assert!(state.key_locks[0].is_none());
    }
}
