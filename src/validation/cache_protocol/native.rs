//! Native schedules use real BuildCache operations and explicit socket barriers.

use super::concurrent::{Config, Schedule};
use super::probe::{CacheEvent, CacheProbe};
use super::trace::{Artifact, artifact};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::{
    fs::DirBuilderExt,
    net::{UnixListener, UnixStream},
    process::ExitStatusExt,
};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

const DEADLINE: Duration = Duration::from_secs(5);
const BINARY: &str = "compiler-lab-instrumented";
static SOCKET_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Scenario {
    PublicationVisibility,
    ProtectedCopyEviction,
    InterruptedPublicationRecovery,
}

impl Scenario {
    pub fn name(self) -> &'static str {
        match self {
            Self::PublicationVisibility => "publication-visibility",
            Self::ProtectedCopyEviction => "protected-copy-eviction",
            Self::InterruptedPublicationRecovery => "interrupted-publication-recovery",
        }
    }
    pub const ALL: [Self; 3] = [
        Self::PublicationVisibility,
        Self::ProtectedCopyEviction,
        Self::InterruptedPublicationRecovery,
    ];
}

#[derive(Clone, Copy, Debug, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Publish,
    Copy,
    Evict,
    Recover,
}

pub struct ActorRequest {
    pub out: PathBuf,
    pub root: PathBuf,
    pub control: PathBuf,
    pub role: Role,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    phase: String,
    cache: Option<CacheEvent>,
    path: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    actor: String,
    event: Event,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActorResult {
    role: Role,
    publication: String,
    hit: bool,
    binary_blake3: Option<String>,
    mapping_binary_blake3: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProcessEvidence {
    actor: String,
    command: Artifact,
    exit_code: Option<i32>,
    signal: Option<i32>,
    deliberately_interrupted: bool,
    result: Option<Artifact>,
    stdout: Artifact,
    stderr: Artifact,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlEvidence {
    input: Artifact,
    property: String,
    model_outcome: String,
    replay_outcome: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Check {
    pub scenario: String,
    pub config: Config,
    pub completed: bool,
    pub valid: bool,
    pub model_schedule: Artifact,
    pub model_schedule_outcome: String,
    pub native_outcome: String,
    control: Option<ControlEvidence>,
    pub assumptions: Vec<String>,
    pub observations: Vec<String>,
    pub detail: Option<String>,
    schedule: Vec<Record>,
    processes: Vec<ProcessEvidence>,
    artifacts: Vec<Artifact>,
}

pub struct ActorGate(Mutex<UnixStream>);

fn send_event(stream: &mut UnixStream, event: &Event) -> Result<()> {
    let bytes = serde_json::to_vec(event)?;
    stream.write_all(&(bytes.len() as u32).to_le_bytes())?;
    stream.write_all(&bytes)?;
    Ok(())
}

fn read_event(stream: &mut UnixStream) -> Result<Event> {
    let mut length = [0; 4];
    stream
        .read_exact(&mut length)
        .context("Read the native cache barrier")?;
    let length = u32::from_le_bytes(length) as usize;
    ensure!(length <= 65536, "The native barrier exceeds its size limit");
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

impl ActorGate {
    pub fn connect(path: &Path) -> Result<Self> {
        let stream = UnixStream::connect(path)?;
        stream.set_read_timeout(Some(DEADLINE))?;
        stream.set_write_timeout(Some(DEADLINE))?;
        Ok(Self(Mutex::new(stream)))
    }

    pub fn ready(&self, directory: &Path) -> Result<()> {
        self.stop("ready", None, directory)
    }

    pub fn finish(
        &self,
        out: &Path,
        role: Role,
        publication: String,
        identities: Option<(String, String)>,
    ) -> Result<bool> {
        let result = ActorResult {
            role,
            publication,
            hit: identities.is_some(),
            binary_blake3: identities.as_ref().map(|(binary, _)| binary.clone()),
            mapping_binary_blake3: identities.map(|(_, mapping)| mapping),
        };
        let mut file = File::create(out)?;
        serde_json::to_writer_pretty(&mut file, &result)?;
        file.sync_all()?;
        self.stop("done", None, out)?;
        Ok(true)
    }

    fn stop(&self, phase: &str, cache: Option<CacheEvent>, path: &Path) -> Result<()> {
        let mut stream = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("The native barrier lock failed"))?;
        send_event(
            &mut stream,
            &Event {
                phase: phase.into(),
                cache,
                path: path.into(),
            },
        )?;
        let mut release = [0];
        stream
            .read_exact(&mut release)
            .context("Read the native barrier release")?;
        ensure!(release == [1], "The native barrier release differs");
        Ok(())
    }
}

impl CacheProbe for ActorGate {
    fn observe(&self, event: CacheEvent, path: &Path) -> Result<()> {
        self.stop("cache", Some(event), path)
    }
}

fn key(second: bool) -> String {
    if second { "b" } else { "a" }.repeat(64)
}

struct SocketDirectory(PathBuf);

impl SocketDirectory {
    fn new() -> Result<Self> {
        let sequence = SOCKET_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let directory = Self(PathBuf::from(format!(
            "/tmp/cl-cache-{}-{sequence}",
            std::process::id()
        )));
        fs::DirBuilder::new().mode(0o700).create(&directory.0)?;
        Ok(directory)
    }
}

impl Drop for SocketDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("barrier.sock"));
        let _ = fs::remove_dir(&self.0);
    }
}

struct Actor {
    name: String,
    child: Child,
    stream: Option<UnixStream>,
    status: Option<ExitStatus>,
    directory: PathBuf,
    command: Artifact,
    _socket_directory: SocketDirectory,
}

impl Drop for Actor {
    fn drop(&mut self) {
        if self.status.is_none() {
            let _ = self.child.kill();
            if let Ok(status) = self.child.wait() {
                let _ = self.record_process(status, false);
            }
        }
    }
}

impl Actor {
    fn spawn(directory: &Path, root: &Path, name: &str, role: Role) -> Result<Self> {
        let directory = directory.join(name);
        fs::create_dir(&directory)?;
        let socket_directory = SocketDirectory::new()?;
        let socket = socket_directory.0.join("barrier.sock");
        let listener = UnixListener::bind(&socket)?;
        let mut command = Command::new(std::env::current_exe()?);
        let role_name = match role {
            Role::Publish => "publish",
            Role::Copy => "copy",
            Role::Evict => "evict",
            Role::Recover => "recover",
        };
        command
            .arg("__cache-protocol-check")
            .arg("--out")
            .arg(directory.join("result.json"))
            .arg("--native-actor")
            .arg(role_name)
            .arg("--native-root")
            .arg(root)
            .arg("--native-control")
            .arg(&socket);
        let command_path = directory.join("command.json");
        fs::write(
            &command_path,
            serde_json::to_vec_pretty(&serde_json::json!({
                "program": command.get_program(), "arguments": command.get_args().collect::<Vec<_>>(),
            }))?,
        )?;
        command
            .stdout(Stdio::from(File::create(directory.join("stdout"))?))
            .stderr(Stdio::from(File::create(directory.join("stderr"))?));
        listener.set_nonblocking(true)?;
        let command_identity = artifact(&command_path)?;
        let child = command
            .spawn()
            .with_context(|| format!("Cannot start the native cache-protocol actor {name}"))?;
        let mut actor = Self {
            name: name.into(),
            child,
            stream: None,
            status: None,
            directory,
            command: command_identity,
            _socket_directory: socket_directory,
        };
        let stream = actor.connect(&listener)?;
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(DEADLINE))?;
        stream.set_write_timeout(Some(DEADLINE))?;
        actor.stream = Some(stream);
        Ok(actor)
    }

    fn connect(&mut self, listener: &UnixListener) -> Result<UnixStream> {
        let deadline = Instant::now() + DEADLINE;
        loop {
            if let Some(status) = self.child.try_wait()? {
                self.record_process(status, false)?;
                anyhow::bail!(
                    "The native cache actor {} exited before its barrier: {status}",
                    self.name
                );
            }
            match listener.accept() {
                Ok((stream, _)) => return Ok(stream),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error).context("Accept the native actor connection"),
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            ensure!(
                !remaining.is_zero(),
                "The native actor connection exceeded its time limit"
            );
            let mut descriptor = libc::pollfd {
                fd: listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let waited = unsafe {
                libc::poll(
                    &mut descriptor,
                    1,
                    remaining.as_millis().clamp(1, 50) as i32,
                )
            };
            if waited < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error).context("Wait for the native actor connection");
                }
            }
        }
    }

    fn record_process(&mut self, status: ExitStatus, interrupted: bool) -> Result<ProcessEvidence> {
        self.status = Some(status);
        let result = self.directory.join("result.json");
        let evidence = ProcessEvidence {
            actor: self.name.clone(),
            command: self.command.clone(),
            exit_code: status.code(),
            signal: status.signal(),
            deliberately_interrupted: interrupted,
            result: result.is_file().then(|| artifact(&result)).transpose()?,
            stdout: artifact(&self.directory.join("stdout"))?,
            stderr: artifact(&self.directory.join("stderr"))?,
        };
        fs::write(
            self.directory.join("process.json"),
            serde_json::to_vec_pretty(&evidence)?,
        )?;
        Ok(evidence)
    }

    fn expect(
        &mut self,
        check: &mut Check,
        phase: &str,
        cache: Option<CacheEvent>,
    ) -> Result<PathBuf> {
        let event = read_event(
            self.stream
                .as_mut()
                .context("The native actor has no connection")?,
        )?;
        ensure!(
            event.phase == phase && event.cache == cache,
            "Actor {} reached {:?}, not {phase}/{cache:?}",
            self.name,
            event
        );
        let path = event.path.clone();
        check.schedule.push(Record {
            actor: self.name.clone(),
            event,
        });
        Ok(path)
    }

    fn release(&mut self) -> Result<()> {
        self.stream
            .as_mut()
            .context("The native actor has no connection")?
            .write_all(&[1])
            .context("Release the native cache actor")
    }

    fn finish(&mut self, check: &mut Check, interrupted: bool) -> Result<()> {
        if interrupted {
            self.child.kill()?;
        }
        let status = self.child.wait()?;
        check
            .processes
            .push(self.record_process(status, interrupted)?);
        ensure!(
            if interrupted {
                status.signal() == Some(libc::SIGKILL)
            } else {
                status.success()
            },
            "The native cache actor {} failed: {status}",
            self.name
        );
        let result = self.directory.join("result.json");
        if !interrupted {
            let _: ActorResult = serde_json::from_slice(&fs::read(&result)?)?;
        }
        Ok(())
    }
}

fn snapshot(source: &Path, destination: &Path, artifacts: &mut Vec<Artifact>) -> Result<()> {
    fs::create_dir_all(destination)?;
    for child in fs::read_dir(source)? {
        let child = child?;
        let target = destination.join(child.file_name());
        let metadata = fs::symlink_metadata(child.path())?;
        ensure!(
            !metadata.file_type().is_symlink(),
            "The native fixture contains a symbolic link"
        );
        if metadata.is_dir() {
            snapshot(&child.path(), &target, artifacts)?;
        } else if metadata.is_file() {
            fs::copy(child.path(), &target)?;
            artifacts.push(artifact(&target)?);
        }
    }
    Ok(())
}

fn finish_publication(actor: &mut Actor, check: &mut Check) -> Result<()> {
    actor.release()?;
    actor.expect(check, "cache", Some(CacheEvent::Sealed))?;
    actor.release()?;
    actor.expect(check, "cache", Some(CacheEvent::Published))?;
    actor.release()?;
    actor.expect(check, "done", None)?;
    actor.release()?;
    actor.finish(check, false)
}

fn finish_copy(actor: &mut Actor, check: &mut Check) -> Result<()> {
    actor.expect(check, "ready", None)?;
    actor.release()?;
    actor.expect(check, "cache", Some(CacheEvent::CopyValidated))?;
    actor.release()?;
    actor.expect(check, "cache", Some(CacheEvent::BinaryCopied))?;
    actor.release()?;
    actor.expect(check, "done", None)?;
    actor.release()?;
    actor.finish(check, false)
}

fn retain_files(directory: &Path, artifacts: &mut Vec<Artifact>) -> Result<()> {
    for child in fs::read_dir(directory)? {
        let child = child?;
        let metadata = fs::symlink_metadata(child.path())?;
        if metadata.is_dir() {
            retain_files(&child.path(), artifacts)?;
        } else if metadata.is_file() {
            artifacts.push(artifact(&child.path())?);
        }
    }
    Ok(())
}

pub(super) fn run(out: &Path, scenario: Scenario, schedule_path: &Path) -> Result<Check> {
    let schedule: Schedule = serde_json::from_slice(&fs::read(schedule_path)?)?;
    let expected = super::concurrent::representative(
        schedule.config,
        scenario.name(),
        schedule.negative_control.clone(),
    )?;
    ensure!(
        serde_json::to_value(&schedule)? == serde_json::to_value(&expected)?,
        "The native model schedule differs"
    );
    ensure!(
        matches!(scenario, Scenario::ProtectedCopyEviction) || schedule.negative_control.is_some(),
        "The native publication schedule has no invalid-model control"
    );
    let control = schedule
        .negative_control
        .as_ref()
        .map(|input| -> Result<ControlEvidence> {
            ensure!(
                artifact(&input.path)?.blake3 == input.blake3,
                "The invalid-model control identity differs"
            );
            ensure!(
                fs::metadata(&input.path)?.len() <= 4 * 1024 * 1024,
                "The invalid-model control exceeds 4 MiB"
            );
            let saved: super::concurrent::Counterexample =
                serde_json::from_slice(&fs::read(&input.path)?)?;
            ensure!(
                saved.config
                    == Config {
                        unsealed_control: true,
                        ..schedule.config
                    }
                    && saved.property == super::concurrent::UNSEALED_PROPERTY,
                "The invalid-model control input differs"
            );
            let replayed = super::concurrent::replay(saved)?;
            ensure!(
                replayed.completed && !replayed.valid,
                "The invalid-model control replay did not fail"
            );
            Ok(ControlEvidence {
                input: input.clone(),
                property: super::concurrent::UNSEALED_PROPERTY.into(),
                model_outcome: "deliberately_invalid_model".into(),
                replay_outcome: "model_failure_replayed".into(),
            })
        })
        .transpose()?;
    let directory = out.parent().context("The native result has no directory")?;
    let root = directory.join("cache");
    fs::create_dir(&root)?;
    let mut check = Check { scenario: scenario.name().into(), config: schedule.config, completed: false, valid: false,
        model_schedule: artifact(schedule_path)?,
        model_schedule_outcome: schedule.model_outcome,
        native_outcome: "incomplete".into(), control,
        assumptions: vec![
            "Two native actors execute each representative schedule. Extra model actors remain idle.".into(),
            "The parent permits each barrier within five seconds. The outer worker bounds process exit and storage.".into(),
            "The host provides advisory flock and atomic same-filesystem rename. No external writer changes cache files.".into(),
            "One deliberate SIGKILL precedes the seal in the recovery case. All later operations must complete.".into(),
            "Synthetic executable and mapping inputs test the real cache protocol, not compiler output or power-loss durability.".into(),
        ], observations: Vec::new(), detail: None, schedule: Vec::new(), processes: Vec::new(), artifacts: Vec::new() };
    let entry = root.join("entries").join(key(false));
    let execution = (|| -> Result<()> {
        match scenario {
            Scenario::PublicationVisibility => {
                let mut publisher = Actor::spawn(directory, &root, "publisher", Role::Publish)?;
                publisher.expect(&mut check, "ready", None)?;
                let mut reader = Actor::spawn(directory, &root, "reader", Role::Copy)?;
                reader.expect(&mut check, "cache", Some(CacheEvent::KeyBlocked))?;
                reader.release()?;
                reader.expect(&mut check, "cache", Some(CacheEvent::KeyBlocked))?;
                publisher.release()?;
                let temporary =
                    publisher.expect(&mut check, "cache", Some(CacheEvent::TemporaryWritten))?;
                ensure!(
                    !entry.try_exists()? && !temporary.join("seal.blake3").try_exists()?,
                    "An unsealed entry became public"
                );
                snapshot(
                    &temporary,
                    &directory.join("evidence/unsealed"),
                    &mut check.artifacts,
                )?;
                reader.release()?;
                reader.expect(&mut check, "cache", Some(CacheEvent::KeyBlocked))?;
                ensure!(
                    !entry.try_exists()?,
                    "The blocked reader could observe a partial entry"
                );
                finish_publication(&mut publisher, &mut check)?;
                snapshot(
                    &entry,
                    &directory.join("evidence/sealed"),
                    &mut check.artifacts,
                )?;
                reader.release()?;
                finish_copy(&mut reader, &mut check)?;
                snapshot(
                    &directory.join("reader"),
                    &directory.join("evidence/copied"),
                    &mut check.artifacts,
                )?;
                check.observations.push("The reader lock blocked before publication. The reader obtained matching sealed artifacts after rename.".into());
            }
            Scenario::ProtectedCopyEviction => {
                let mut seed = Actor::spawn(directory, &root, "seed", Role::Publish)?;
                seed.expect(&mut check, "ready", None)?;
                seed.release()?;
                seed.expect(&mut check, "cache", Some(CacheEvent::TemporaryWritten))?;
                finish_publication(&mut seed, &mut check)?;
                let mut evictor = Actor::spawn(directory, &root, "evictor", Role::Evict)?;
                evictor.expect(&mut check, "ready", None)?;
                let mut reader = Actor::spawn(directory, &root, "reader", Role::Copy)?;
                reader.expect(&mut check, "ready", None)?;
                reader.release()?;
                reader.expect(&mut check, "cache", Some(CacheEvent::CopyValidated))?;
                evictor.release()?;
                evictor.expect(&mut check, "cache", Some(CacheEvent::GlobalBlocked))?;
                evictor.release()?;
                evictor.expect(&mut check, "cache", Some(CacheEvent::GlobalBlocked))?;
                reader.release()?;
                reader.expect(&mut check, "cache", Some(CacheEvent::BinaryCopied))?;
                ensure!(
                    entry.try_exists()?,
                    "Eviction interrupted the protected copy"
                );
                snapshot(
                    &entry,
                    &directory.join("evidence/protected"),
                    &mut check.artifacts,
                )?;
                evictor.release()?;
                evictor.expect(&mut check, "cache", Some(CacheEvent::GlobalBlocked))?;
                reader.release()?;
                reader.expect(&mut check, "done", None)?;
                reader.release()?;
                reader.finish(&mut check, false)?;
                let installed = directory.join("reader").join(BINARY);
                let before = artifact(&installed)?.blake3;
                evictor.release()?;
                evictor.expect(&mut check, "cache", Some(CacheEvent::Evicted))?;
                ensure!(
                    !entry.try_exists()?,
                    "Eviction did not remove the entry after the copy"
                );
                evictor.release()?;
                evictor.expect(&mut check, "done", None)?;
                evictor.release()?;
                evictor.finish(&mut check, false)?;
                ensure!(
                    artifact(&installed)?.blake3 == before,
                    "Eviction changed the run copy"
                );
                snapshot(
                    &directory.join("reader"),
                    &directory.join("evidence/copied"),
                    &mut check.artifacts,
                )?;
                check.observations.push("Kernel lock attempts failed before and during the protected copy. Eviction completed after both copies.".into());
            }
            Scenario::InterruptedPublicationRecovery => {
                let mut publisher =
                    Actor::spawn(directory, &root, "interrupted-publisher", Role::Publish)?;
                publisher.expect(&mut check, "ready", None)?;
                publisher.release()?;
                let temporary =
                    publisher.expect(&mut check, "cache", Some(CacheEvent::TemporaryWritten))?;
                ensure!(
                    !entry.try_exists()? && !temporary.join("seal.blake3").try_exists()?,
                    "Interrupted publication exposed an unsealed entry"
                );
                snapshot(
                    &temporary,
                    &directory.join("evidence/interrupted"),
                    &mut check.artifacts,
                )?;
                publisher.finish(&mut check, true)?;
                let mut recovery = Actor::spawn(directory, &root, "recovery", Role::Recover)?;
                recovery.expect(&mut check, "ready", None)?;
                recovery.release()?;
                let removed = recovery.expect(&mut check, "cache", Some(CacheEvent::Recovered))?;
                ensure!(
                    removed == temporary && !temporary.try_exists()? && !entry.try_exists()?,
                    "Recovery did not remove the incomplete installation"
                );
                recovery.release()?;
                recovery.expect(&mut check, "cache", Some(CacheEvent::TemporaryWritten))?;
                finish_publication(&mut recovery, &mut check)?;
                let mut reader = Actor::spawn(directory, &root, "reader", Role::Copy)?;
                finish_copy(&mut reader, &mut check)?;
                snapshot(
                    &entry,
                    &directory.join("evidence/recovered"),
                    &mut check.artifacts,
                )?;
                snapshot(
                    &directory.join("reader"),
                    &directory.join("evidence/copied"),
                    &mut check.artifacts,
                )?;
                check.observations.push("SIGKILL left only an unsealed temporary installation. Recovery removed it and a later sealed publication completed.".into());
            }
        }
        Ok(())
    })();
    if let Err(error) = execution {
        check.detail = Some(format!("{error:#}"));
        check.native_outcome = "failed_or_incomplete".into();
        retain_files(directory, &mut check.artifacts)?;
        return Ok(check);
    }
    check.completed = true;
    check.valid = true;
    check.native_outcome = if check.control.is_some() {
        "bad_modeled_observation_prevented"
    } else {
        "safe_native_schedule_completed"
    }
    .into();
    Ok(check)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actor_exit_before_connection_retains_the_actual_failure() {
        let directory = tempfile::tempdir().unwrap();
        let sockets = SocketDirectory::new().unwrap();
        let listener = UnixListener::bind(sockets.0.join("barrier.sock")).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.arg("--invalid-native-actor-option");
        let command_path = directory.path().join("command.json");
        fs::write(
            &command_path,
            serde_json::to_vec(&serde_json::json!({
                "program": command.get_program(),
                "arguments": command.get_args().collect::<Vec<_>>(),
            }))
            .unwrap(),
        )
        .unwrap();
        command
            .stdout(Stdio::from(
                File::create(directory.path().join("stdout")).unwrap(),
            ))
            .stderr(Stdio::from(
                File::create(directory.path().join("stderr")).unwrap(),
            ));
        let command_identity = artifact(&command_path).unwrap();
        let mut actor = Actor {
            name: "early-exit".into(),
            child: command.spawn().unwrap(),
            stream: None,
            status: None,
            directory: directory.path().to_owned(),
            command: command_identity,
            _socket_directory: sockets,
        };
        assert!(actor.connect(&listener).is_err());
        let status = actor
            .status
            .expect("The actor exit status must remain available");
        assert!(!status.success());
        let evidence: ProcessEvidence =
            serde_json::from_slice(&fs::read(directory.path().join("process.json")).unwrap())
                .unwrap();
        assert_eq!(evidence.exit_code, status.code());
        assert_eq!(evidence.signal, status.signal());
        assert!(!evidence.deliberately_interrupted);
    }
}
