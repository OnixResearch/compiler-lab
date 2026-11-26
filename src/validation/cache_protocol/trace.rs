//! Bind cache decisions to declared inputs and immutable native command evidence.

use super::model::{Action, Config, Protocol, State, Verdict};
use crate::process::{ProcessOutput, ProcessStatus};
use crate::validation::{hash_file, process_passed};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use stateright::{Expectation, Model, Property};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) const MAX_TRACE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_EVENTS: usize = 4096;
const MAX_REQUESTS: u16 = 255;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Artifact {
    pub path: PathBuf,
    pub blake3: String,
}

pub(crate) fn artifact(path: &Path) -> Result<Artifact> {
    Ok(Artifact {
        path: path.to_owned(),
        blake3: hash_file(path)?,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    pub source_blake3: String,
    pub dependency_blake3: String,
    pub compiler_blake3: String,
    pub configuration_blake3: String,
}

impl Identity {
    pub(crate) fn capture(
        sources: &[PathBuf],
        dependencies: &[PathBuf],
        compiler_blake3: &str,
        command: &Command,
    ) -> Result<Self> {
        valid_hash(compiler_blake3)?;
        let mut configuration = blake3::Hasher::new();
        // Command Debug includes the environment-clear flag, which has no public getter.
        write!(&mut configuration, "{command:?}")?;
        let ambient: BTreeMap<_, _> = std::env::vars_os().collect();
        for (key, value) in ambient {
            hash_bytes(&mut configuration, key.as_encoded_bytes());
            hash_bytes(&mut configuration, value.as_encoded_bytes());
        }
        Ok(Self {
            source_blake3: hash_files(sources)?,
            dependency_blake3: hash_files(dependencies)?,
            compiler_blake3: compiler_blake3.into(),
            configuration_blake3: configuration.finalize().to_hex().to_string(),
        })
    }

    fn validate(&self) -> Result<()> {
        for hash in [
            &self.source_blake3,
            &self.dependency_blake3,
            &self.compiler_blake3,
            &self.configuration_blake3,
        ] {
            valid_hash(hash)?;
        }
        Ok(())
    }
}

fn hash_bytes(hash: &mut blake3::Hasher, bytes: &[u8]) {
    hash.update(&(bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

fn hash_files(paths: &[PathBuf]) -> Result<String> {
    let mut sorted: Vec<_> = paths.iter().collect();
    sorted.sort_unstable();
    let mut hash = blake3::Hasher::new();
    for path in sorted {
        hash_bytes(&mut hash, path.as_os_str().as_encoded_bytes());
        hash_bytes(&mut hash, hash_file(path)?.as_bytes());
    }
    Ok(hash.finalize().to_hex().to_string())
}

fn valid_hash(hash: &str) -> Result<()> {
    ensure!(
        hash.len() == 64
            && hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "A cache identity is not a BLAKE3 digest"
    );
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    pub request: u16,
    pub inputs: Identity,
    pub epoch: String,
    pub artifact: Artifact,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Expected {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Event {
    Begin {
        request: u16,
        inputs: Identity,
        epoch: String,
        cached: Option<Binding>,
    },
    Lookup {
        reuse: bool,
    },
    Build {
        verdict: Verdict,
        compiler_verified: bool,
        command: Artifact,
        process: Artifact,
    },
    Bind {
        binding: Binding,
    },
    Execute {
        expected: Expected,
        command: Artifact,
        process: Artifact,
    },
    Publish {},
    Report {
        success: bool,
    },
    Next {},
    Restart {
        epoch: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Trace {
    pub schema: u32,
    pub scope: PathBuf,
    pub executable: bool,
    pub initial_epoch: String,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TraceCheck {
    pub valid: bool,
    pub events: usize,
    pub requests: usize,
    pub detail: Option<String>,
}

struct Active {
    request: u16,
    inputs: Identity,
    epoch: String,
    cached: Option<Binding>,
    reuse: bool,
    binding: Option<Binding>,
}

struct Walk {
    protocol: Protocol,
    properties: Vec<Property<Protocol>>,
    state: State,
    epoch: String,
    published: Option<Binding>,
    active: Option<Active>,
    requests: u16,
    checked: BTreeMap<PathBuf, String>,
}

impl Walk {
    fn new(executable: bool, epoch: &str, requests: u16) -> Self {
        let protocol = Protocol::new(Config {
            requests,
            needs_execution: executable,
            allow_stale_reuse: false,
        });
        let state = protocol.initial();
        let properties = protocol.properties();
        Self {
            protocol,
            properties,
            state,
            epoch: epoch.into(),
            published: None,
            active: None,
            requests: 0,
            checked: BTreeMap::new(),
        }
    }

    fn evidence(&mut self, evidence: &Artifact) -> Result<()> {
        valid_hash(&evidence.blake3)?;
        if let Some(hash) = self.checked.get(&evidence.path) {
            ensure!(
                hash == &evidence.blake3,
                "One evidence path has two identities"
            );
        } else {
            ensure!(
                hash_file(&evidence.path)? == evidence.blake3,
                "Native cache evidence changed: {}",
                evidence.path.display()
            );
            self.checked
                .insert(evidence.path.clone(), evidence.blake3.clone());
        }
        Ok(())
    }

    fn process(&mut self, command: &Artifact, process: &Artifact) -> Result<ProcessOutput> {
        self.evidence(command)?;
        self.evidence(process)?;
        let mut bytes = Vec::new();
        fs::File::open(&process.path)?
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 16 * 1024 * 1024,
            "Native process evidence exceeds 16 MiB"
        );
        serde_json::from_slice(&bytes).context("Decode native process evidence")
    }

    fn advance(&mut self, action: Action) -> Result<()> {
        self.state = self
            .protocol
            .step(&self.state, &action)
            .with_context(|| format!("The cache event is invalid: {action:?}"))?;
        for property in &self.properties {
            if matches!(property.expectation, Expectation::Always) {
                ensure!(
                    (property.condition)(&self.protocol, &self.state),
                    "The cache trace violates {}",
                    property.name
                );
            }
        }
        Ok(())
    }

    fn apply(&mut self, event: &Event) -> Result<()> {
        match event {
            Event::Begin {
                request,
                inputs,
                epoch,
                cached,
            } => {
                inputs.validate()?;
                valid_hash(epoch)?;
                ensure!(
                    *request == self.requests && *request < MAX_REQUESTS,
                    "The cache request order is invalid"
                );
                ensure!(epoch == &self.epoch, "The request uses an old daemon epoch");
                if let Some(cached) = cached {
                    ensure!(
                        self.published.as_ref() == Some(cached),
                        "A cache result has no matching successful publication"
                    );
                    self.evidence(&cached.artifact)?;
                } else {
                    self.published = None;
                }
                self.advance(Action::Begin {
                    cache_available: cached.is_some(),
                    cache_matches: cached
                        .as_ref()
                        .is_some_and(|binding| binding.inputs == *inputs),
                })?;
                self.active = Some(Active {
                    request: *request,
                    inputs: inputs.clone(),
                    epoch: epoch.clone(),
                    cached: cached.clone(),
                    reuse: false,
                    binding: None,
                });
                self.requests += 1;
            }
            Event::Lookup { reuse } => {
                self.advance(Action::Lookup { reuse: *reuse })?;
                self.active
                    .as_mut()
                    .context("The lookup has no request")?
                    .reuse = *reuse;
            }
            Event::Build {
                verdict,
                compiler_verified,
                command,
                process,
            } => {
                let output = self.process(command, process)?;
                ensure!(
                    *verdict == build_verdict(&output),
                    "The build verdict differs from native process evidence"
                );
                self.advance(Action::Build {
                    verdict: *verdict,
                    compiler_verified: *compiler_verified,
                })?;
            }
            Event::Bind { binding } => {
                binding.inputs.validate()?;
                valid_hash(&binding.epoch)?;
                self.evidence(&binding.artifact)?;
                let active = self
                    .active
                    .as_ref()
                    .context("The artifact has no request")?;
                ensure!(
                    binding.request == active.request,
                    "The artifact belongs to another request"
                );
                let cached_match = !active.reuse
                    || active.cached.as_ref().is_some_and(|cached| {
                        cached.inputs == binding.inputs
                            && cached.artifact.blake3 == binding.artifact.blake3
                    });
                let action = Action::Bind {
                    inputs_match: binding.inputs == active.inputs && cached_match,
                    artifact_match: cached_match,
                    epoch_match: binding.epoch == active.epoch && binding.epoch == self.epoch,
                };
                self.advance(action)?;
                self.active.as_mut().unwrap().binding = Some(binding.clone());
            }
            Event::Execute {
                expected,
                command,
                process,
            } => {
                let output = self.process(command, process)?;
                let matches = matches!(
                    output.status,
                    ProcessStatus::Success | ProcessStatus::Failure
                ) && output.exit_code == Some(expected.exit_code)
                    && output.stdout_matches(&expected.stdout)
                    && output.stderr_matches(&expected.stderr);
                self.advance(Action::Execute { matches })?;
            }
            Event::Publish {} => {
                self.advance(Action::Publish {})?;
                self.published = Some(
                    self.active
                        .as_ref()
                        .and_then(|active| active.binding.clone())
                        .context("The publication has no bound artifact")?,
                );
            }
            Event::Report { success } => self.advance(Action::Report { success: *success })?,
            Event::Next {} => {
                self.advance(Action::Next {})?;
                self.active = None;
            }
            Event::Restart { epoch } => {
                valid_hash(epoch)?;
                ensure!(
                    epoch != &self.epoch,
                    "A daemon restart must change its epoch"
                );
                if self.active.is_some() {
                    self.advance(Action::Restart {})?;
                } else {
                    ensure!(
                        self.state.between_requests() && !self.state.complete(),
                        "The daemon restart follows a complete trace"
                    );
                }
                self.epoch.clone_from(epoch);
            }
        }
        Ok(())
    }
}

fn build_verdict(output: &ProcessOutput) -> Verdict {
    match output.status {
        ProcessStatus::Success if process_passed(output) => Verdict::Pass,
        ProcessStatus::Success => Verdict::CheckerError,
        ProcessStatus::Failure => Verdict::Fail,
        ProcessStatus::Timeout => Verdict::Timeout,
        ProcessStatus::StorageLimit => Verdict::StorageLimit,
    }
}

pub(crate) fn read_trace(path: &Path) -> Result<Trace> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_TRACE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_TRACE_BYTES,
        "The cache trace exceeds 4 MiB"
    );
    let trace: Trace = serde_json::from_slice(&bytes)
        .with_context(|| format!("Read cache trace {}", path.display()))?;
    limits(&trace)?;
    Ok(trace)
}

fn limits(trace: &Trace) -> Result<u16> {
    ensure!(trace.schema == 1, "The cache trace schema is not supported");
    ensure!(
        !trace.scope.as_os_str().is_empty(),
        "The cache artifact scope is empty"
    );
    valid_hash(&trace.initial_epoch)?;
    ensure!(
        trace.events.len() <= MAX_EVENTS,
        "The cache trace exceeds the event limit"
    );
    let requests = trace
        .events
        .iter()
        .filter(|event| matches!(event, Event::Begin { .. }))
        .count();
    ensure!(
        (1..=usize::from(MAX_REQUESTS)).contains(&requests),
        "The cache trace must contain 1 through 255 requests"
    );
    Ok(requests as u16)
}

pub(crate) fn validate_trace(trace: &Trace) -> Result<TraceCheck> {
    let requests = limits(trace)?;
    let mut walk = Walk::new(trace.executable, &trace.initial_epoch, requests);
    for (index, event) in trace.events.iter().enumerate() {
        if let Err(error) = walk.apply(event) {
            return Ok(TraceCheck {
                valid: false,
                events: trace.events.len(),
                requests: usize::from(requests),
                detail: Some(format!("Event {index}: {error:#}")),
            });
        }
    }
    let complete = walk.state.complete() && walk.active.is_none();
    Ok(TraceCheck {
        valid: complete,
        events: trace.events.len(),
        requests: usize::from(requests),
        detail: (!complete).then(|| "The cache trace ends before its final report".into()),
    })
}

pub(crate) struct Recorder {
    trace: Trace,
    walk: Walk,
    error: Option<String>,
}

impl Recorder {
    pub(crate) fn new(scope: PathBuf, executable: bool, epoch: String) -> Self {
        let walk = Walk::new(executable, &epoch, MAX_REQUESTS);
        Self {
            trace: Trace {
                schema: 1,
                scope,
                executable,
                initial_epoch: epoch,
                events: Vec::new(),
            },
            walk,
            error: None,
        }
    }

    fn push(&mut self, event: Event) -> Result<()> {
        ensure!(
            self.trace.events.len() < MAX_EVENTS,
            "The cache trace exceeds the event limit"
        );
        if self.error.is_none()
            && let Err(error) = self.walk.apply(&event)
        {
            self.error = Some(format!("Event {}: {error:#}", self.trace.events.len()));
        }
        self.trace.events.push(event);
        Ok(())
    }

    pub(crate) fn begin(&mut self, inputs: Identity, epoch: &str) -> Result<()> {
        ensure!(
            self.walk.requests < MAX_REQUESTS,
            "The cache trace exceeds 255 requests"
        );
        if self.walk.epoch != epoch {
            self.restart(epoch)?;
        }
        let cached = if let Some(binding) = &self.walk.published {
            if self.trace.scope.is_file()
                && hash_file(&self.trace.scope)? == binding.artifact.blake3
            {
                Some(binding.clone())
            } else {
                None
            }
        } else {
            None
        };
        self.push(Event::Begin {
            request: self.walk.requests,
            inputs,
            epoch: epoch.into(),
            cached,
        })
    }

    pub(crate) fn lookup(&mut self, reuse: bool) -> Result<()> {
        self.push(Event::Lookup { reuse })
    }

    pub(crate) fn build(
        &mut self,
        output: &ProcessOutput,
        compiler_verified: bool,
        archive: &Path,
    ) -> Result<()> {
        self.push(Event::Build {
            verdict: build_verdict(output),
            compiler_verified,
            command: artifact(&archive.join("command.json"))?,
            process: artifact(&archive.join("process.json"))?,
        })
    }

    pub(crate) fn bind(
        &mut self,
        inputs: Identity,
        epoch: &str,
        artifact_path: &Path,
        snapshot_path: &Path,
    ) -> Result<()> {
        ensure!(
            artifact_path == self.trace.scope,
            "The bound artifact has another cache scope"
        );
        if self.walk.epoch != epoch {
            self.restart(epoch)?;
        }
        fs::create_dir_all(
            snapshot_path
                .parent()
                .context("The artifact snapshot has no directory")?,
        )?;
        let mut source = fs::File::open(artifact_path)?;
        let mut snapshot = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(snapshot_path)?;
        std::io::copy(&mut source, &mut snapshot)?;
        snapshot.sync_all()?;
        let mut permissions = source.metadata()?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(snapshot_path, permissions)?;
        let request = self
            .walk
            .active
            .as_ref()
            .context("The binding has no request")?
            .request;
        self.push(Event::Bind {
            binding: Binding {
                request,
                inputs,
                epoch: epoch.into(),
                artifact: artifact(snapshot_path)?,
            },
        })
    }

    pub(crate) fn execute(
        &mut self,
        output: &ProcessOutput,
        stdout: &str,
        stderr: &str,
        exit_code: i32,
        archive: &Path,
    ) -> Result<()> {
        let process = artifact(&archive.join("process.json"))?;
        let saved: ProcessOutput = serde_json::from_slice(&fs::read(&process.path)?)?;
        ensure!(
            saved.exit_code == output.exit_code
                && saved.stdout == output.stdout
                && saved.stderr == output.stderr
                && saved.stdout_utf8 == output.stdout_utf8
                && saved.stderr_utf8 == output.stderr_utf8
                && saved.stdout_raw == output.stdout_raw
                && saved.stderr_raw == output.stderr_raw
                && saved.status == output.status,
            "The execution archive differs from its native result"
        );
        self.push(Event::Execute {
            expected: Expected {
                stdout: stdout.into(),
                stderr: stderr.into(),
                exit_code,
            },
            command: artifact(&archive.join("command.json"))?,
            process,
        })
    }

    pub(crate) fn finish_request(&mut self, success: bool) -> Result<TraceCheck> {
        if success {
            self.push(Event::Publish {})?;
        }
        self.push(Event::Report { success })?;
        self.push(Event::Next {})?;
        Ok(TraceCheck {
            valid: self.error.is_none() && self.walk.state.between_requests(),
            events: self.trace.events.len(),
            requests: usize::from(self.walk.requests),
            detail: self.error.clone(),
        })
    }

    pub(crate) fn restart(&mut self, epoch: &str) -> Result<()> {
        self.push(Event::Restart {
            epoch: epoch.into(),
        })
    }

    pub(crate) fn save(&self, path: &Path) -> Result<TraceCheck> {
        fs::create_dir_all(path.parent().context("The cache trace has no directory")?)?;
        let mut file = fs::File::create(path)?;
        serde_json::to_writer_pretty(&mut file, &self.trace)?;
        file.sync_all()?;
        ensure!(
            file.metadata()?.len() <= MAX_TRACE_BYTES,
            "The cache trace exceeds 4 MiB"
        );
        validate_trace(&self.trace)
    }

    #[cfg(test)]
    fn trace(&self) -> &Trace {
        &self.trace
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(text: &str) -> String {
        blake3::hash(text.as_bytes()).to_hex().to_string()
    }

    struct Fixture {
        directory: tempfile::TempDir,
        recorder: Recorder,
        inputs: Identity,
        epoch: String,
    }

    impl Fixture {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let scope = directory.path().join("artifact");
            fs::write(&scope, "old compiled output").unwrap();
            let epoch = digest("epoch-0");
            Self {
                recorder: Recorder::new(scope, false, epoch.clone()),
                inputs: Identity {
                    source_blake3: digest("source"),
                    dependency_blake3: digest("dependency"),
                    compiler_blake3: digest("compiler"),
                    configuration_blake3: digest("configuration"),
                },
                epoch,
                directory,
            }
        }

        fn build(&mut self, index: u16, success: bool) -> (ProcessOutput, PathBuf) {
            let archive = self.directory.path().join(format!("command-{index}"));
            fs::create_dir(&archive).unwrap();
            fs::write(archive.join("command.json"), "{}").unwrap();
            let output = ProcessOutput {
                peak_group_rss_bytes: None,
                termination: crate::process::ProcessTermination::unknown(
                    crate::process::UnknownTermination::Unavailable,
                ),
                status: if success {
                    ProcessStatus::Success
                } else {
                    ProcessStatus::Failure
                },
                exit_code: Some(if success { 0 } else { 1 }),
                stdout_utf8: Some(true),
                stderr_utf8: Some(true),
                stdout_raw: None,
                stderr_raw: None,
                stdout: String::new(),
                stderr: String::new(),
                elapsed_ms: 1,
            };
            fs::write(
                archive.join("process.json"),
                serde_json::to_vec(&output).unwrap(),
            )
            .unwrap();
            self.recorder
                .begin(self.inputs.clone(), &self.epoch)
                .unwrap();
            self.recorder.lookup(false).unwrap();
            self.recorder.build(&output, success, &archive).unwrap();
            (output, archive)
        }

        fn publish(&mut self, index: u16) {
            self.build(index, true);
            self.recorder
                .bind(
                    self.inputs.clone(),
                    &self.epoch,
                    &self.recorder.trace.scope.clone(),
                    &self.directory.path().join(format!("snapshot-{index}")),
                )
                .unwrap();
            assert!(self.recorder.finish_request(true).unwrap().valid);
        }
    }

    #[cfg(unix)]
    #[test]
    fn executable_trace_matches_exact_expected_bytes() -> Result<()> {
        let shell = crate::validation::find_tool("sh")?;
        for (script, stdout, stderr, exit_code, expected_match) in [
            ("printf '\\357\\277\\275'", "\u{fffd}", "", 0, true),
            ("printf '\\377'", "\u{fffd}", "", 0, false),
            ("printf '\\357\\277\\275' >&2", "", "\u{fffd}", 0, true),
            ("printf '\\377' >&2", "", "\u{fffd}", 0, false),
            (
                "printf '\\357\\277\\275'; printf '\\357\\277\\275' >&2; exit 23",
                "\u{fffd}",
                "\u{fffd}",
                23,
                true,
            ),
        ] {
            let mut fixture = Fixture::new();
            fixture.publish(0);
            let mut session = crate::validation::CommonOptions {
                out: fixture.directory.path().join("native"),
                toolchain: "1.99.0".into(),
                timeout_ms: 30_000,
                max_storage_mib: 32,
                min_free_mib: 0,
                check_lifecycle: false,
            }
            .session()?;
            session.run("execute", Command::new(&shell).args(["-c", script]))?;
            let archive = session
                .archive("execute")
                .context("The native execution archive is absent")?;
            let mut trace = fixture.recorder.trace().clone();
            trace.executable = true;
            let publication = trace
                .events
                .iter()
                .position(|event| matches!(event, Event::Publish {}))
                .unwrap();
            trace.events.insert(
                publication,
                Event::Execute {
                    expected: Expected {
                        stdout: stdout.into(),
                        stderr: stderr.into(),
                        exit_code,
                    },
                    command: artifact(&archive.join("command.json"))?,
                    process: artifact(&archive.join("process.json"))?,
                },
            );
            let decoded: Trace = serde_json::from_slice(&serde_json::to_vec(&trace)?)?;
            assert_eq!(validate_trace(&decoded)?.valid, expected_match, "{script}");
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn execution_archive_preserves_native_byte_identity() -> Result<()> {
        let shell = crate::validation::find_tool("sh")?;
        for (observed_script, archived_script) in [
            ("printf '\\377'", "printf '\\357\\277\\275'"),
            ("printf '\\377'", "printf '\\376'"),
            ("printf '\\377' >&2", "printf '\\357\\277\\275' >&2"),
            ("printf '\\377' >&2", "printf '\\376' >&2"),
        ] {
            let mut fixture = Fixture::new();
            fixture.recorder = Recorder::new(
                fixture.recorder.trace.scope.clone(),
                true,
                fixture.epoch.clone(),
            );
            fixture.build(0, true);
            fixture.recorder.bind(
                fixture.inputs.clone(),
                &fixture.epoch,
                &fixture.recorder.trace.scope.clone(),
                &fixture.directory.path().join("snapshot"),
            )?;
            let mut session = crate::validation::CommonOptions {
                out: fixture.directory.path().join("native"),
                toolchain: "1.99.0".into(),
                timeout_ms: 30_000,
                max_storage_mib: 32,
                min_free_mib: 0,
                check_lifecycle: false,
            }
            .session()?;
            let observed = session.run(
                "observed",
                Command::new(&shell).args(["-c", observed_script]),
            )?;
            session.run(
                "archived",
                Command::new(&shell).args(["-c", archived_script]),
            )?;
            let archive = session
                .archive("archived")
                .context("The native execution archive is absent")?;
            assert!(
                fixture
                    .recorder
                    .execute(&observed, &observed.stdout, &observed.stderr, 0, &archive)
                    .is_err(),
                "{observed_script} and {archived_script}"
            );
        }
        Ok(())
    }

    #[test]
    fn each_input_dimension_rejects_an_old_artifact_binding() {
        let mut fixture = Fixture::new();
        fixture.publish(0);
        let valid = fixture.recorder.trace().clone();
        assert!(validate_trace(&valid).unwrap().valid);
        for field in 0..4 {
            let mut changed = valid.clone();
            let Event::Bind { binding } = &mut changed.events[3] else {
                panic!()
            };
            let hash = match field {
                0 => &mut binding.inputs.source_blake3,
                1 => &mut binding.inputs.dependency_blake3,
                2 => &mut binding.inputs.compiler_blake3,
                _ => &mut binding.inputs.configuration_blake3,
            };
            *hash = digest("different input");
            assert!(!validate_trace(&changed).unwrap().valid, "field {field}");
        }
    }

    #[test]
    fn an_old_file_after_a_failed_build_is_not_a_success() {
        let mut fixture = Fixture::new();
        fixture.publish(0);
        fixture.build(1, false);
        assert!(fixture.recorder.trace.scope.is_file());
        assert!(fixture.recorder.finish_request(false).unwrap().valid);
        let mut forged = fixture.recorder.trace().clone();
        let event = forged
            .events
            .iter_mut()
            .rev()
            .find(|event| matches!(event, Event::Report { .. }))
            .unwrap();
        *event = Event::Report { success: true };
        assert!(!validate_trace(&forged).unwrap().valid);
    }

    #[test]
    fn a_restart_cannot_rebind_an_old_request_to_a_new_epoch() {
        let mut fixture = Fixture::new();
        fixture.build(0, true);
        let epoch = digest("epoch-1");
        fixture
            .recorder
            .bind(
                fixture.inputs.clone(),
                &epoch,
                &fixture.recorder.trace.scope.clone(),
                &fixture.directory.path().join("snapshot-0"),
            )
            .unwrap();
        assert!(!fixture.recorder.finish_request(true).unwrap().valid);
        assert!(!validate_trace(fixture.recorder.trace()).unwrap().valid);
    }

    #[test]
    fn trailing_and_incomplete_events_cannot_pass() {
        let mut fixture = Fixture::new();
        fixture.publish(0);
        let mut incomplete = fixture.recorder.trace().clone();
        incomplete.events.pop();
        assert!(!validate_trace(&incomplete).unwrap().valid);
        let mut trailing = fixture.recorder.trace().clone();
        trailing.events.push(Event::Restart {
            epoch: digest("epoch-1"),
        });
        assert!(!validate_trace(&trailing).unwrap().valid);
    }
}
