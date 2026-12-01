//! Controlled query work. These counters do not measure native compiler queries.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Control {
    Fixed,
    Seeded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Function {
    id: String,
    name: String,
    signature: String,
    literal: i64,
    dependencies: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    name: String,
    functions: Vec<Function>,
    required: BTreeSet<String>,
    output: i64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Replay {
    schema: u32,
    control: Control,
    compiler_identity: String,
    engine_blake3: String,
    harness_executable_blake3: String,
    sequence: Sequence,
    steps: Vec<Step>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cached {
    key: String,
    value: i64,
}

type Cache = BTreeMap<String, Cached>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Counters {
    schema: u32,
    revision: usize,
    observer_enabled: bool,
    observer_names: BTreeMap<String, String>,
    complete: bool,
    subprocess_invocations: usize,
    query_evaluations: Vec<String>,
    query_reuse: Vec<String>,
    known_functions: BTreeSet<String>,
    result: i64,
}

#[derive(Serialize)]
struct Row {
    revision: usize,
    observer_enabled: bool,
    semantic: Outcome,
    work: Outcome,
    collection: Outcome,
    raw_counters: String,
    elapsed_ms: Vec<u64>,
    detail: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Report {
    schema: u32,
    kind: &'static str,
    selected: bool,
    control: Option<Control>,
    semantic: Outcome,
    work: Outcome,
    collection: Outcome,
    timing: serde_json::Value,
    native: serde_json::Value,
    identity: serde_json::Value,
    rows: Vec<Row>,
    error: Option<String>,
    cleanup: serde_json::Value,
}

fn native_status() -> serde_json::Value {
    serde_json::json!({
        "observer_mode": "unavailable",
        "compiled_functions": "unavailable",
        "query_reuse": "unavailable",
        "backends": ["rustc", "cg-clif", "cg-gcc", "ra-jit", "rustd", "blaze"],
        "detail": "No native adapter has a documented observer control and trustworthy work counter protocol. RaJit and Rustd are not Blaze."
    })
}

impl Report {
    pub(super) fn new(selected: bool) -> Self {
        Self {
            schema: 1,
            kind: "observer-invalidation",
            selected,
            control: None,
            semantic: Outcome::Unavailable,
            work: Outcome::Unavailable,
            collection: Outcome::Unavailable,
            timing: serde_json::json!({
                "verdict": "descriptive-only", "raw_samples": "rows[].elapsed_ms",
                "unit": "milliseconds", "scope": "Timing covers the native compilation subprocesses for each revision.",
                "comparison": "unavailable", "distributions": [],
                "detail": "Each revision has one paired total-time sample. No compatible-host timing comparison or speedup claim is available."
            }),
            native: native_status(),
            identity: serde_json::Value::Null,
            rows: Vec::new(),
            error: None,
            cleanup: serde_json::json!({"daemon_started": false, "private_state_removed": false}),
        }
    }

    /// The first row that did not pass, with its revision and cause.
    pub(super) fn failure_detail(&self) -> Option<String> {
        self.rows.iter().find_map(|row| {
            let failed = row.semantic != Outcome::Pass
                || row.work != Outcome::Pass
                || row.collection != Outcome::Pass;
            if !failed {
                return None;
            }
            let cause = row.detail.clone().unwrap_or_else(|| {
                format!(
                    "The row ended with {} work, {} semantic, and {} collection.",
                    row.work.label(),
                    row.semantic.label(),
                    row.collection.label()
                )
            });
            Some(crate::validation::sentence(format!(
                "Revision {}: {cause}",
                row.revision
            )))
        })
    }

    pub(super) fn passed(&self) -> bool {
        !self.selected
            || (self.semantic == Outcome::Pass
                && self.work == Outcome::Pass
                && self.collection == Outcome::Pass
                && self.cleanup["private_state_removed"] == true)
    }

    pub(super) fn interrupted(&mut self, error: &anyhow::Error) {
        self.error = Some(format!("{error:#}"));
        self.collection = Outcome::from_error(error);
        if self.collection == Outcome::Pass {
            self.collection = Outcome::Unverified;
        }
        self.work = Outcome::Unverified;
    }
}

fn digest<T: Serialize>(value: &T) -> Result<String> {
    Ok(blake3::hash(&serde_json::to_vec(value)?)
        .to_hex()
        .to_string())
}

fn engine_identity() -> String {
    blake3::hash(include_bytes!("observer.rs"))
        .to_hex()
        .to_string()
}

fn fixture() -> (Sequence, Vec<Step>) {
    let function = |id: &str, name: &str, literal, dependencies: &[&str]| Function {
        id: id.into(),
        name: name.into(),
        signature: "i64".into(),
        literal,
        dependencies: dependencies.iter().map(|value| (*value).into()).collect(),
    };
    let initial = vec![
        function("value::value", "value", 7, &[]),
        function("logic::result::nested", "nested", 2, &[]),
        function(
            "logic::result",
            "result",
            0,
            &["value::value", "logic::result::nested"],
        ),
        function("logic::left", "left", 11, &[]),
        function("logic::right", "right", 13, &[]),
        function(
            "probe::main",
            "main",
            0,
            &["logic::result", "logic::left", "logic::right"],
        ),
    ];
    let mut body = initial.clone();
    body[1].literal = 3;
    let mut signature = body.clone();
    signature[1].signature = "i32".into();
    let mut dependency = signature.clone();
    dependency[0].literal = 17;
    let mut insertion = dependency.clone();
    insertion.push(function("logic::unrelated", "unrelated", 99, &[]));
    let all = |functions: &[Function]| {
        functions
            .iter()
            .map(|function| function.id.clone())
            .collect()
    };
    let ids = |values: &[&str]| values.iter().map(|value| (*value).into()).collect();
    // These sets define fixture work before either observer mode executes.
    let steps = vec![
        Step {
            name: "initial".into(),
            required: all(&initial),
            functions: initial.clone(),
            output: 33,
        },
        Step {
            name: "no-op".into(),
            required: BTreeSet::new(),
            functions: initial.clone(),
            output: 33,
        },
        Step {
            name: "body-only-nested-item".into(),
            required: ids(&["logic::result::nested", "logic::result", "probe::main"]),
            functions: body,
            output: 34,
        },
        Step {
            name: "signature".into(),
            required: ids(&["logic::result::nested", "logic::result"]),
            functions: signature,
            output: 34,
        },
        Step {
            name: "dependency".into(),
            required: ids(&["value::value", "logic::result", "probe::main"]),
            functions: dependency.clone(),
            output: 44,
        },
        Step {
            name: "insertion".into(),
            required: ids(&["logic::unrelated"]),
            functions: insertion,
            output: 44,
        },
        Step {
            name: "removal".into(),
            required: BTreeSet::new(),
            functions: dependency,
            output: 44,
        },
        Step {
            name: "revert".into(),
            required: ids(&[
                "value::value",
                "logic::result::nested",
                "logic::result",
                "probe::main",
            ]),
            functions: initial,
            output: 33,
        },
    ];
    let crates = vec![
        CrateSpec {
            name: "value".into(),
            dependencies: vec![],
            binary: false,
        },
        CrateSpec {
            name: "logic".into(),
            dependencies: vec!["value".into()],
            binary: false,
        },
        CrateSpec {
            name: "probe".into(),
            dependencies: vec!["logic".into()],
            binary: true,
        },
    ];
    let revisions = steps.iter().map(|step| {
        let functions: BTreeMap<_, _> = step.functions.iter().map(|function| (function.id.as_str(), function)).collect();
        let nested = functions["logic::result::nested"];
        let extra = if functions.contains_key("logic::unrelated") { "pub fn unrelated() -> i64 { 99 }\n" } else { "" };
        let sources = BTreeMap::from([
            ("value/src/lib.rs".into(), format!("pub fn value() -> i64 {{ {} }}\n", functions["value::value"].literal)),
            ("logic/src/lib.rs".into(), format!("pub fn result() -> i64 {{ fn nested() -> {} {{ {} }} value::value() + i64::from(nested()) }}\npub fn left() -> i64 {{ 11 }}\npub fn right() -> i64 {{ 13 }}\n{extra}", nested.signature, nested.literal)),
            ("probe/src/main.rs".into(), "fn main() { println!(\"{}\", logic::result() + logic::left() + logic::right()); }\n".into()),
        ]);
        Revision { name: step.name.clone(), sources, expected: Expectation::Execution(Expected { stdout: format!("{}\n", step.output), stderr: String::new(), exit_code: 0 }) }
    }).collect();
    (
        Sequence {
            schema: 1,
            crates,
            revisions,
            arguments: vec![],
        },
        steps,
    )
}

/// Evaluate each stable function query. Dependencies use semantic values and signatures.
/// A fixed observer reads names outside these query keys. The seed tracks every body.
fn evaluate(
    step: &Step,
    cache: &mut Cache,
    enabled: bool,
    control: Control,
    revision: usize,
) -> Result<Counters> {
    let functions: BTreeMap<_, _> = step
        .functions
        .iter()
        .map(|function| (function.id.clone(), function))
        .collect();
    ensure!(
        functions.len() == step.functions.len(),
        "Duplicate function identity"
    );
    let observer_names = if enabled {
        functions
            .iter()
            .map(|(id, function)| (id.clone(), function.name.clone()))
            .collect()
    } else {
        BTreeMap::new()
    };
    let observer_dependency = if enabled && control == Control::Seeded {
        Some(digest(&step.functions)?)
    } else {
        None
    };
    let mut done = BTreeMap::<String, (i64, String)>::new();
    let mut evaluations = Vec::new();
    let mut reuse = Vec::new();
    while done.len() < functions.len() {
        let before = done.len();
        for (id, function) in &functions {
            if done.contains_key(id)
                || function
                    .dependencies
                    .iter()
                    .any(|dependency| !done.contains_key(dependency))
            {
                continue;
            }
            let dependencies: Vec<_> = function
                .dependencies
                .iter()
                .map(|dependency| (&done[dependency].0, &done[dependency].1))
                .collect();
            let key = digest(&(function, dependencies, &observer_dependency))?;
            let value = if let Some(entry) = cache.get(id).filter(|entry| entry.key == key) {
                reuse.push(id.clone());
                entry.value
            } else {
                evaluations.push(id.clone());
                let value = function.literal
                    + function
                        .dependencies
                        .iter()
                        .map(|dependency| done[dependency].0)
                        .sum::<i64>();
                cache.insert(id.clone(), Cached { key, value });
                value
            };
            done.insert(id.clone(), (value, function.signature.clone()));
        }
        ensure!(
            done.len() > before,
            "A function dependency is absent or cyclic"
        );
    }
    cache.retain(|id, _| functions.contains_key(id));
    Ok(Counters {
        schema: 1,
        revision,
        observer_enabled: enabled,
        observer_names,
        complete: true,
        subprocess_invocations: 0,
        query_evaluations: evaluations,
        query_reuse: reuse,
        known_functions: functions.keys().cloned().collect(),
        result: done["probe::main"].0,
    })
}

fn parse_counters(
    bytes: &[u8],
    revision: usize,
    enabled: bool,
    step: &Step,
    subprocesses: usize,
) -> Result<Counters> {
    let counters: Counters =
        serde_json::from_slice(bytes).context("Decode complete work counters")?;
    ensure!(
        counters.schema == 1 && counters.complete,
        "Work collection is partial"
    );
    ensure!(
        counters.revision == revision && counters.observer_enabled == enabled,
        "Counter request identity differs"
    );
    ensure!(
        counters.subprocess_invocations == subprocesses && subprocesses > 0,
        "Subprocess count differs from raw process evidence"
    );
    let evaluations: BTreeSet<_> = counters.query_evaluations.iter().cloned().collect();
    let reuse: BTreeSet<_> = counters.query_reuse.iter().cloned().collect();
    let known: BTreeSet<_> = step
        .functions
        .iter()
        .map(|function| function.id.clone())
        .collect();
    let names: BTreeMap<_, _> = if enabled {
        step.functions
            .iter()
            .map(|function| (function.id.clone(), function.name.clone()))
            .collect()
    } else {
        BTreeMap::new()
    };
    ensure!(
        counters.observer_names == names,
        "Observer name records differ from the requested mode"
    );
    ensure!(
        evaluations.len() == counters.query_evaluations.len()
            && reuse.len() == counters.query_reuse.len(),
        "Duplicate work records"
    );
    ensure!(
        evaluations.is_disjoint(&reuse)
            && evaluations.union(&reuse).cloned().collect::<BTreeSet<_>>() == known
            && counters.known_functions == known,
        "Work records omit or invent function identities"
    );
    Ok(counters)
}

fn work_verdict(counters: &Counters, step: &Step) -> Outcome {
    let actual: BTreeSet<_> = counters.query_evaluations.iter().cloned().collect();
    if actual == step.required {
        Outcome::Pass
    } else {
        Outcome::Fail
    }
}

fn same_execution(left: Option<&ProcessOutput>, right: Option<&ProcessOutput>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => {
            left.status == right.status
                && left.exit_code == right.exit_code
                && left.stdout == right.stdout
                && left.stderr == right.stderr
        }
        _ => false,
    }
}

fn replay_inputs(path: &Path, compiler_identity: &str) -> Result<Replay> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "Replay must be a regular file"
    );
    let replay: Replay = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        replay.schema == 1
            && replay.compiler_identity == compiler_identity
            && replay.engine_blake3 == engine_identity()
            && replay.harness_executable_blake3 == hash_file(&std::env::current_exe()?)?,
        "Replay tool identity differs"
    );
    let (sequence, steps) = fixture();
    ensure!(
        digest(&replay.sequence)? == digest(&sequence)? && replay.steps == steps,
        "Replay inputs or expectations differ from the pinned fixture"
    );
    Ok(replay)
}

pub(super) fn run(
    session: &mut Session,
    options: &Options,
    compiler: &Compiler,
    compiler_identity: &str,
    recordings: &mut Recordings,
    report: &mut Report,
) -> Result<()> {
    let replay = if let Some(path) = &options.observer_replay {
        replay_inputs(path, compiler_identity)?
    } else {
        let (sequence, steps) = fixture();
        Replay {
            schema: 1,
            control: options
                .observer_control
                .context("Select an observer control")?,
            compiler_identity: compiler_identity.into(),
            engine_blake3: engine_identity(),
            harness_executable_blake3: hash_file(&std::env::current_exe()?)?,
            sequence,
            steps,
        }
    };
    report.control = Some(replay.control);
    validate_sequence(&replay.sequence)?;
    session.write("observer/replay.json", &replay)?;
    let empty_cache = digest(&Cache::new())?;
    report.identity = serde_json::json!({
        "backend": "controlled-instrumented-query-engine", "native_backend": options.compiler.backend,
        "compiler_identity": compiler_identity, "engine_blake3": replay.engine_blake3,
        "harness_executable_blake3": replay.harness_executable_blake3,
        "sequence_blake3": digest(&replay.sequence)?, "dependencies_blake3": digest(&replay.sequence.crates)?,
        "initial_cache_blake3": {"observer_off": empty_cache, "observer_on": empty_cache},
        "initial_native_cache": "absent private cache directories for both modes",
        "initial_native_cache_blake3": digest(&serde_json::json!({"exists": false, "files": []}))?,
        "observer_states": [false, true], "platform": {"os": std::env::consts::OS, "arch": std::env::consts::ARCH},
        "observer_scope": "Only the controlled query engine has an observer switch. The native compiler observer state is unavailable.",
        "metrics": {
            "subprocess_invocations": "Count of captured native compiler subprocesses. Not query or function compilation work.",
            "query_evaluations": "Stable fixture function IDs whose controlled integer-expression query executes after a key miss.",
            "query_reuse": "Stable fixture function IDs whose controlled cached integer-expression value is reused.",
            "compiled_functions": "unavailable for native compilers",
            "function_identity": "Explicit lexical fixture IDs. Display names do not identify functions."
        },
        "claim": "The synthetic seed validates the harness. It does not reproduce Blaze or establish native compiler optimality."
    });
    session.write("observer/identity.json", &report.identity)?;
    // The empty, private roots are distinct. Neither mode can read the other cache.
    let state = session.root.join("observer/private");
    fs::create_dir(&state)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700))?;
    }
    let result = collect(
        session,
        compiler,
        compiler_identity,
        recordings,
        &replay,
        report,
        &state,
    );
    // No observer daemon exists. Session capture owns and reaps each child process.
    // Raw counters, snapshots, and cache copies remain outside the disposable state.
    let cleanup = crate::storage::remove_owned_tree(&session.root, &state);
    report.cleanup = serde_json::json!({
        "daemon_started": false, "shutdown": "not-applicable",
        "private_state_removed": cleanup.is_ok() && !state.exists(),
        "error": cleanup.as_ref().err().map(|error| format!("{error:#}")),
        "retained": ["observer/replay.json", "observer/raw", "observer/cache-evidence", "observer/results", "commands"],
    });
    session.write("observer/cleanup.json", &report.cleanup)?;
    if let Err(error) = result {
        report.interrupted(&error);
        return Err(error);
    }
    cleanup?;
    session.write("observer/report.json", report)?;
    Ok(())
}

fn collect(
    session: &mut Session,
    compiler: &Compiler,
    compiler_identity: &str,
    recordings: &mut Recordings,
    replay: &Replay,
    report: &mut Report,
    state: &Path,
) -> Result<()> {
    report.semantic = Outcome::Pass;
    report.work = Outcome::Unverified;
    report.collection = Outcome::Unverified;
    let reference_workspace = state.join("reference");
    fs::create_dir(&reference_workspace)?;
    write_manifests(&reference_workspace, &replay.sequence)?;
    let mut references = Vec::new();
    let mut previous = BTreeMap::new();
    for (index, revision) in replay.sequence.revisions.iter().enumerate() {
        apply_snapshot(&reference_workspace, &previous, &revision.sources)?;
        previous.clone_from(&revision.sources);
        let reference = compile_revision(
            session,
            compiler,
            compiler_identity,
            recordings,
            &replay.sequence,
            revision,
            index,
            "non-incremental",
            &reference_workspace,
            &state.join(format!("reference-target-{index}")),
        )?;
        session.write(
            &format!("observer/results/{index:04}-reference.json"),
            &reference,
        )?;
        references.push(reference);
    }
    let mut work = Outcome::Pass;
    let mut collection = Outcome::Pass;
    for enabled in [false, true] {
        let mode = if enabled {
            "observer-on"
        } else {
            "observer-off"
        };
        let workspace = state.join(mode);
        fs::create_dir(&workspace)?;
        write_manifests(&workspace, &replay.sequence)?;
        let mut cache = Cache::new();
        session.write(
            &format!("observer/cache-evidence/{mode}-initial.json"),
            &cache,
        )?;
        ensure!(
            !workspace.join("target").exists(),
            "Native initial cache must be absent"
        );
        session.write(
            &format!("observer/cache-evidence/{mode}-native-initial.json"),
            &serde_json::json!({"exists": false, "files": []}),
        )?;
        let mut previous = BTreeMap::new();
        for (index, (revision, step)) in replay
            .sequence
            .revisions
            .iter()
            .zip(&replay.steps)
            .enumerate()
        {
            apply_snapshot(&workspace, &previous, &revision.sources)?;
            previous.clone_from(&revision.sources);
            let raw = format!("observer/raw/{index:04}-{mode}.json");
            // A durable partial record precedes every collection attempt.
            session.write(&raw, &serde_json::json!({"schema": 1, "revision": index, "observer_enabled": enabled, "complete": false}))?;
            let observation = compile_revision(
                session,
                compiler,
                compiler_identity,
                recordings,
                &replay.sequence,
                revision,
                index,
                mode,
                &workspace,
                &workspace.join("target"),
            )?;
            session.write(
                &format!("observer/results/{index:04}-{mode}.json"),
                &observation,
            )?;
            let mut semantic = if references[index].outcome == Outcome::Pass
                && observation.outcome == Outcome::Pass
                && same_execution(
                    observation.execution.as_ref(),
                    references[index].execution.as_ref(),
                ) {
                Outcome::Pass
            } else {
                Outcome::Fail
            };
            let mut row_work = Outcome::Unverified;
            let row_collection;
            let mut detail = None;
            let mut query_elapsed_ns = None;
            if observation.outcome == Outcome::Pass && references[index].outcome == Outcome::Pass {
                let started = Instant::now();
                let mut counters = evaluate(step, &mut cache, enabled, replay.control, index)?;
                query_elapsed_ns = Some(
                    u64::try_from(started.elapsed().as_nanos())
                        .context("The query duration exceeds u64")?,
                );
                counters.subprocess_invocations = observation.builds.len();
                session.write(&raw, &counters)?;
                let parsed = parse_counters(
                    &fs::read(session.root.join(&raw))?,
                    index,
                    enabled,
                    step,
                    observation.builds.len(),
                );
                match parsed {
                    Ok(counters) => {
                        row_work = work_verdict(&counters, step);
                        row_collection = Outcome::Pass;
                        if counters.result != step.output
                            || observation
                                .execution
                                .as_ref()
                                .map(|output| output.stdout.as_str())
                                != Some(format!("{}\n", counters.result).as_str())
                        {
                            semantic = Outcome::Fail;
                        }
                        if row_work == Outcome::Fail {
                            detail = Some(crate::validation::sentence(
                                "Query evaluation identities differ from the declared fixture work set"
                                    .into(),
                            ));
                        }
                    }
                    Err(error) => {
                        row_collection = Outcome::HarnessError;
                        detail = Some(format!("{error:#}"));
                    }
                }
                session.write(
                    &format!("observer/cache-evidence/{index:04}-{mode}.json"),
                    &cache,
                )?;
            } else {
                row_collection = if observation.outcome != Outcome::Pass {
                    observation.outcome
                } else {
                    references[index].outcome
                };
                detail = Some("A build or reference failed. Work collection is incomplete".into());
            }
            if semantic != Outcome::Pass {
                report.semantic = Outcome::Fail;
            }
            if row_work == Outcome::Fail {
                work = Outcome::Fail;
            }
            if row_collection != Outcome::Pass && collection == Outcome::Pass {
                collection = row_collection;
            }
            report.rows.push(Row {
                revision: index,
                observer_enabled: enabled,
                semantic,
                work: row_work,
                collection: row_collection,
                raw_counters: raw,
                elapsed_ms: observation
                    .builds
                    .iter()
                    .map(|output| output.elapsed_ms)
                    .collect(),
                detail,
            });
            let sample: u64 = observation
                .builds
                .iter()
                .map(|output| output.elapsed_ms)
                .sum();
            report.timing["distributions"].as_array_mut().context("Timing distributions are absent")?.push(serde_json::json!({
                "revision": index, "observer_enabled": enabled, "samples_ms": [sample],
                "count": 1, "min_ms": sample, "median_ms": sample, "max_ms": sample,
                "complete": observation.outcome == Outcome::Pass,
                "controlled_query_samples_ns": query_elapsed_ns.map(|sample| vec![sample]),
                "comparison": "unavailable", "detail": "One sample does not establish a timing difference."
            }));
            session.write("observer/partial-report.json", report)?;
        }
    }
    report.collection = collection;
    report.work = if collection == Outcome::Pass {
        work
    } else {
        Outcome::Unverified
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failed row supplies the top-level cause, and a pass supplies none.
    #[test]
    fn a_failed_row_supplies_the_top_level_cause() {
        let mut report = Report::new(true);
        report.rows.push(Row {
            revision: 2,
            observer_enabled: true,
            semantic: Outcome::Pass,
            work: Outcome::Fail,
            collection: Outcome::Pass,
            raw_counters: "observer/raw/0002-observer-on.json".to_owned(),
            elapsed_ms: vec![1],
            detail: Some(
                "Query evaluation identities differ from the declared fixture work set".to_owned(),
            ),
        });
        assert_eq!(
            report.failure_detail().as_deref(),
            Some(
                "Revision 2: Query evaluation identities differ from the declared fixture work set."
            )
        );
        let mut uncaused = Report::new(true);
        uncaused.rows.push(Row {
            revision: 3,
            observer_enabled: true,
            semantic: Outcome::Fail,
            work: Outcome::Pass,
            collection: Outcome::Pass,
            raw_counters: String::new(),
            elapsed_ms: vec![],
            detail: None,
        });
        let detail = uncaused
            .failure_detail()
            .expect("A failed row names itself");
        assert!(detail.contains("Revision 3"), "{detail}");
        assert!(detail.ends_with('.'), "{detail}");
        assert_eq!(Report::new(true).failure_detail(), None);
    }

    fn raw(step: &Step) -> Counters {
        let mut counters = evaluate(step, &mut Cache::new(), false, Control::Fixed, 0).unwrap();
        counters.subprocess_invocations = 3;
        counters
    }

    #[test]
    fn fixed_controls_match_declared_work_and_runtime_values() {
        let (sequence, steps) = fixture();
        validate_sequence(&sequence).unwrap();
        for enabled in [false, true] {
            let mut cache = Cache::new();
            for (index, step) in steps.iter().enumerate() {
                let mut counters =
                    evaluate(step, &mut cache, enabled, Control::Fixed, index).unwrap();
                counters.subprocess_invocations = 3;
                let counters = parse_counters(
                    &serde_json::to_vec(&counters).unwrap(),
                    index,
                    enabled,
                    step,
                    3,
                )
                .unwrap();
                assert_eq!(counters.result, step.output);
                assert_eq!(
                    work_verdict(&counters, step),
                    Outcome::Pass,
                    "{}",
                    step.name
                );
                assert_eq!(
                    cache.keys().cloned().collect::<BTreeSet<_>>(),
                    counters.known_functions
                );
            }
        }
    }

    #[test]
    fn seed_detects_excess_nested_body_work_with_equal_results() {
        let (_, steps) = fixture();
        let mut off = Cache::new();
        let mut on = Cache::new();
        for (index, step) in steps.iter().enumerate() {
            let left = evaluate(step, &mut off, false, Control::Seeded, index).unwrap();
            let right = evaluate(step, &mut on, true, Control::Seeded, index).unwrap();
            assert_eq!(left.result, right.result);
            assert_eq!(left.result, step.output);
            assert_eq!(work_verdict(&left, step), Outcome::Pass);
            if step.name == "body-only-nested-item" {
                assert_eq!(work_verdict(&right, step), Outcome::Fail);
                assert!(right.query_evaluations.len() > left.query_evaluations.len());
            }
            if step.name == "no-op" {
                assert!(right.query_evaluations.is_empty());
            }
        }
    }

    #[test]
    fn corrupt_missing_partial_duplicate_and_wrong_identity_counters_do_not_pass() {
        let (_, steps) = fixture();
        let step = &steps[0];
        let counters = raw(step);
        for bytes in [b"{".to_vec(), b"{}".to_vec(), b"null".to_vec()] {
            assert!(parse_counters(&bytes, 0, false, step, 3).is_err());
        }
        let mut cases = Vec::new();
        let mut partial = counters.clone();
        partial.complete = false;
        cases.push(partial);
        let mut missing = counters.clone();
        missing.query_evaluations.pop();
        cases.push(missing);
        let mut duplicate = counters.clone();
        duplicate
            .query_evaluations
            .push(duplicate.query_evaluations[0].clone());
        cases.push(duplicate);
        let mut wrong = counters.clone();
        wrong.observer_enabled = true;
        cases.push(wrong);
        let mut count = counters.clone();
        count.subprocess_invocations = 0;
        cases.push(count);
        for case in cases {
            assert!(
                parse_counters(&serde_json::to_vec(&case).unwrap(), 0, false, step, 3).is_err()
            );
        }
        let mut value = serde_json::to_value(counters).unwrap();
        value["unknown"] = true.into();
        assert!(parse_counters(&serde_json::to_vec(&value).unwrap(), 0, false, step, 3).is_err());
    }

    #[test]
    fn necessary_work_cannot_disappear_even_when_values_are_equal() {
        let (_, steps) = fixture();
        for step in steps.iter().filter(|step| !step.required.is_empty()) {
            let mut counters = raw(step);
            counters.query_evaluations.clear();
            counters.query_reuse = counters.known_functions.iter().cloned().collect();
            assert_eq!(
                work_verdict(&counters, step),
                Outcome::Fail,
                "{}",
                step.name
            );
        }
    }

    #[test]
    fn interrupted_collection_and_missing_native_metrics_cannot_pass() {
        let mut report = Report::new(true);
        assert!(!report.passed());
        report.semantic = Outcome::Pass;
        report.work = Outcome::Pass;
        report.interrupted(&anyhow::anyhow!("Collection was interrupted"));
        assert!(!report.passed());
        assert_ne!(report.work, Outcome::Pass);
        assert_eq!(report.native["observer_mode"], "unavailable");
    }

    #[test]
    fn retained_replay_preserves_inputs_expectations_and_tool_identity() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("replay.json");
        let (sequence, steps) = fixture();
        let replay = Replay {
            schema: 1,
            control: Control::Seeded,
            compiler_identity: "pinned".into(),
            engine_blake3: engine_identity(),
            harness_executable_blake3: hash_file(&std::env::current_exe().unwrap()).unwrap(),
            sequence,
            steps,
        };
        fs::write(&path, serde_json::to_vec(&replay).unwrap()).unwrap();
        let loaded = replay_inputs(&path, "pinned").unwrap();
        assert_eq!(
            digest(&loaded.sequence).unwrap(),
            digest(&replay.sequence).unwrap()
        );
        assert_eq!(loaded.steps, replay.steps);
        for enabled in [false, true] {
            let mut original_cache = Cache::new();
            let mut replay_cache = Cache::new();
            for (index, (original, retained)) in replay.steps.iter().zip(&loaded.steps).enumerate()
            {
                let original = evaluate(
                    original,
                    &mut original_cache,
                    enabled,
                    replay.control,
                    index,
                )
                .unwrap();
                let retained =
                    evaluate(retained, &mut replay_cache, enabled, loaded.control, index).unwrap();
                assert_eq!(digest(&original).unwrap(), digest(&retained).unwrap());
            }
        }
        assert!(replay_inputs(&path, "different").is_err());
        let mut changed = loaded;
        changed.steps[2].required.clear();
        fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert!(replay_inputs(&path, "pinned").is_err());
    }

    #[test]
    fn private_cleanup_retains_replay_and_raw_evidence() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir(root.join("private")).unwrap();
        fs::write(root.join("private/cache"), b"state").unwrap();
        fs::write(root.join("replay.json"), b"retained").unwrap();
        fs::write(root.join("raw.json"), b"retained").unwrap();
        crate::storage::remove_owned_tree(root, &root.join("private")).unwrap();
        assert!(!root.join("private").exists());
        assert_eq!(fs::read(root.join("replay.json")).unwrap(), b"retained");
        assert_eq!(fs::read(root.join("raw.json")).unwrap(), b"retained");
    }
    #[cfg(unix)]
    fn script(path: &Path, source: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, source).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[cfg(unix)]
    fn common(out: PathBuf) -> CommonOptions {
        CommonOptions {
            out,
            toolchain: "test-only".into(),
            // Parallel test load can delay a fast script past a short deadline.
            timeout_ms: 500,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
    }

    #[cfg(unix)]
    fn fake_toolchain(path: &Path) -> Toolchain {
        Toolchain {
            name: "test-only".into(),
            rustc: path.into(),
            cargo: path.into(),
            sysroot: path.parent().unwrap().into(),
            host: "test-only".into(),
            version: "rustc 1.99.0 test-only".into(),
            rustc_blake3: hash_file(path).unwrap(),
            cargo_blake3: hash_file(path).unwrap(),
            cc: std::path::PathBuf::from("/usr/bin/cc"),
            linker: std::path::PathBuf::from("/usr/bin/cc"),
            tool_paths: vec![
                std::path::PathBuf::from("/usr/bin"),
                std::path::PathBuf::from("/bin"),
            ],
        }
    }

    #[cfg(unix)]
    #[test]
    fn failed_and_timed_out_native_collection_keep_partial_counters_and_cleanup() {
        let temporary = tempfile::tempdir().unwrap();
        for (name, body) in [
            ("failed", "#!/bin/sh\nexit 9\n"),
            ("interrupted", "#!/bin/sh\nsleep 2\n"),
        ] {
            let executable = temporary.path().join(format!("{name}-compiler"));
            script(&executable, body);
            let mut common = common(temporary.path().join(name));
            // The failing script needs a deadline that host load cannot exceed.
            if name == "failed" {
                common.timeout_ms = 10_000;
            }
            let mut session = common.session().unwrap();
            let compiler_options = CompilerOptions {
                backend: Backend::Rustc,
                gcc_backend: None,
                gcc_sysroot: None,
                gcc_library: None,
            };
            let compiler = Compiler {
                toolchain: fake_toolchain(&executable),
                backend: Backend::Rustc,
                selection: None,
            };
            let options = Options {
                common,
                compiler: compiler_options,
                sequence: None,
                daemon: vec![],
                daemon_tools: PathBuf::new(),
                internal_toolchain: None,
                alternate_toolchain: None,
                restart_daemons: false,
                observer_control: Some(Control::Fixed),
                observer_replay: None,
            };
            let mut report = Report::new(true);
            run(
                &mut session,
                &options,
                &compiler,
                &compiler.toolchain.rustc_blake3,
                &mut Recordings::default(),
                &mut report,
            )
            .unwrap();
            assert!(!report.passed());
            assert_eq!(report.work, Outcome::Unverified);
            assert_eq!(report.cleanup["private_state_removed"], true);
            assert!(!session.root.join("observer/private").exists());
            assert_eq!(report.rows.len(), 16);
            assert!(report.rows.iter().all(|row| row.work != Outcome::Pass));
            let raw: serde_json::Value = serde_json::from_slice(
                &fs::read(session.root.join(&report.rows[0].raw_counters)).unwrap(),
            )
            .unwrap();
            assert_eq!(raw["complete"], false);
            let observation: serde_json::Value = serde_json::from_slice(
                &fs::read(session.root.join("observer/results/0000-observer-off.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(
                observation["outcome"],
                if name == "failed" { "fail" } else { "timeout" }
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn collection_io_error_retains_replay_and_removes_private_state() {
        let temporary = tempfile::tempdir().unwrap();
        let executable = temporary.path().join("compiler");
        script(&executable, "#!/bin/sh\nexit 0\n");
        let mut toolchain = fake_toolchain(&executable);
        toolchain.rustc = temporary.path().join("absent");
        let compiler = Compiler {
            toolchain,
            backend: Backend::Rustc,
            selection: None,
        };
        let common = common(temporary.path().join("out"));
        let mut session = common.session().unwrap();
        let options = Options {
            common,
            compiler: CompilerOptions {
                backend: Backend::Rustc,
                gcc_backend: None,
                gcc_sysroot: None,
                gcc_library: None,
            },
            sequence: None,
            daemon: vec![],
            daemon_tools: PathBuf::new(),
            internal_toolchain: None,
            alternate_toolchain: None,
            restart_daemons: false,
            observer_control: Some(Control::Fixed),
            observer_replay: None,
        };
        let mut report = Report::new(true);
        assert!(
            run(
                &mut session,
                &options,
                &compiler,
                &compiler.toolchain.rustc_blake3,
                &mut Recordings::default(),
                &mut report
            )
            .is_err()
        );
        assert!(!report.passed());
        assert_eq!(report.work, Outcome::Unverified);
        assert!(report.error.is_some());
        assert_eq!(report.cleanup["private_state_removed"], true);
        assert!(session.root.join("observer/replay.json").is_file());
        assert!(session.root.join("observer/cleanup.json").is_file());
        assert!(!session.root.join("observer/private").exists());
    }

    #[cfg(unix)]
    #[test]
    fn private_daemon_cleanup_preserves_shutdown_evidence_and_other_state() {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;
        let temporary = tempfile::tempdir_in("/tmp").unwrap();
        let tools = temporary.path().join("tools");
        fs::create_dir(&tools).unwrap();
        for name in ["cargo-ra-jit", "ra-jit", "ra-jit-rustc"] {
            script(&tools.join(name), "#!/bin/sh\nexit 0\n");
        }
        let cargo = tools.join("cargo");
        script(
            &cargo,
            "#!/bin/sh\ncase \"$2\" in\nstatus) exit 0 ;;\nstop) rm -- \"$RA_JIT_HOME/daemon.sock\" ;;\n*) exit 1 ;;\nesac\n",
        );
        let mut common = common(temporary.path().join("o"));
        common.timeout_ms = 10_000;
        let mut session = common.session().unwrap();
        let unrelated = temporary.path().join("user-daemon");
        fs::create_dir(&unrelated).unwrap();
        fs::write(unrelated.join("keep"), b"user-state").unwrap();
        let daemon = IsolatedDaemon::create(&mut session, DaemonKind::RaJit, &tools).unwrap();
        let socket = daemon.home.join("daemon.sock");
        let _listener = UnixListener::bind(&socket).unwrap();
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
        let workspace = session.root.join("workspace");
        fs::create_dir(&workspace).unwrap();
        assert!(
            daemon
                .finish(&mut session, &fake_toolchain(&cargo), &workspace)
                .unwrap(),
            "{}",
            fs::read_to_string(session.root.join("ra-jit-shutdown.json")).unwrap()
        );
        assert!(!daemon.root.exists());
        assert_eq!(fs::read(unrelated.join("keep")).unwrap(), b"user-state");
        let cleanup: serde_json::Value =
            serde_json::from_slice(&fs::read(session.root.join("ra-jit-shutdown.json")).unwrap())
                .unwrap();
        assert_eq!(cleanup["passed"], true);
        assert_eq!(cleanup["socket_removed"], true);
    }
}
