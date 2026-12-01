use super::{PrivateDirectory, protocol::{self, FRAME_BYTES, MAX_TIMEOUT_MS, Request, VERSION}, token,
    work::{self, Control, Finished, Job, REQUEST_BYTES, SESSION_BYTES, Target}};
use anyhow::{Context, Result};
use compiler_lab::storage::StorageLimitError;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::Path,
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const MAX_EVIDENCE: usize = 16;
const POLL: Duration = Duration::from_millis(25);
const IDLE: Duration = Duration::from_secs(60);
const FRAME_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) fn serve(mut stream: UnixStream, root: &Path) -> Result<()> {
    stream.set_read_timeout(Some(POLL))?;
    let reader = BufReader::new(stream.try_clone()?);
    let mut incoming = Frames { reader, bytes: Vec::new(), started: None };
    let mut session = Session::new(root)?;
    let mut last_activity = Instant::now();
    loop {
        if let Some(response) = session.finish()? {
            write_frame(&mut stream, &response)?;
            last_activity = Instant::now();
        }
        match incoming.next()? {
            Frame::Ready => {
                if let Some(response) = session.dispatch(&incoming.bytes) {
                    send(&mut stream, &response)?;
                }
                incoming.bytes.clear();
                last_activity = Instant::now();
            }
            Frame::Pending if session.active.is_none() && incoming.started.is_none() && last_activity.elapsed() >= IDLE => {
                send(&mut stream, &protocol::error(None, -32004, "session_timeout", "session idle limit reached"))?;
                return Ok(());
            }
            Frame::Pending => (),
            Frame::Closed => return Ok(()),
            Frame::Fault(kind, detail) => {
                // Cancel before the final write so a blocked reader cannot delay cleanup.
                session.active.take();
                send(&mut stream, &protocol::error(None, -32700, kind, detail))?;
                return Ok(());
            }
        }
    }
}

struct Frames {
    reader: BufReader<UnixStream>,
    bytes: Vec<u8>,
    started: Option<Instant>,
}

enum Frame {
    Ready,
    Pending,
    Closed,
    Fault(&'static str, &'static str),
}

impl Frames {
    // Consume one buffered chunk at a time. Return to the session loop between chunks.
    fn next(&mut self) -> io::Result<Frame> {
        if self.started.is_some_and(|time| time.elapsed() >= FRAME_TIMEOUT) {
            return Ok(Frame::Fault("frame_timeout", "request frame did not end in time"));
        }
        let available = match self.reader.fill_buf() {
            Ok(available) => available,
            Err(error) if matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {
                return Ok(Frame::Pending);
            }
            Err(error) => return Err(error),
        };
        if available.is_empty() {
            return Ok(if self.bytes.is_empty() { Frame::Closed }
                else { Frame::Fault("truncated_frame", "request frame needs a newline") });
        }
        self.started.get_or_insert_with(Instant::now);
        let newline = available.iter().position(|byte| *byte == b'\n');
        let count = newline.unwrap_or(available.len());
        if self.bytes.len() + count > FRAME_BYTES {
            return Ok(Frame::Fault("frame_too_large", "request exceeds the frame byte limit"));
        }
        self.bytes.extend_from_slice(&available[..count]);
        self.reader.consume(count + usize::from(newline.is_some()));
        if newline.is_some() {
            self.started = None;
            Ok(Frame::Ready)
        } else {
            Ok(Frame::Pending)
        }
    }
}

pub(super) fn send(stream: &mut UnixStream, value: &Value) -> Result<()> {
    write_frame(stream, &encode_frame(value)?.0)?;
    Ok(())
}

fn write_frame(stream: &mut UnixStream, mut frame: &[u8]) -> io::Result<()> {
    let started = Instant::now();
    while !frame.is_empty() {
        let remaining = WRITE_TIMEOUT.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        stream.set_write_timeout(Some(remaining))?;
        match stream.write(frame) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(count) => frame = &frame[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => (),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn encode_frame(value: &Value) -> Result<(Vec<u8>, bool)> {
    let mut frame = serde_json::to_vec(value)?;
    let fits = frame.len() <= FRAME_BYTES;
    if !fits {
        let id = value["id"].as_u64().and_then(|id| u32::try_from(id).ok());
        frame = serde_json::to_vec(&protocol::error(id, -32005, "response_too_large", "result exceeds the frame byte limit"))?;
    }
    frame.push(b'\n');
    Ok((frame, fits))
}

struct Session {
    // Drop owned work and evidence before the session directory.
    active: Option<Active>,
    evidence: HashMap<String, Retained>,
    root: PrivateDirectory,
    used_bytes: u64,
    last_id: Option<u32>,
}

struct Retained {
    directory: PrivateDirectory,
    target: Target,
    timeout_ms: u64,
}

struct Active {
    id: u32,
    handle: String,
    directory: Option<PrivateDirectory>,
    control: Arc<Control>,
    worker: Option<JoinHandle<WorkerResult>>,
    cancel_accepted: bool,
}

type WorkerResult = (Option<&'static str>, Result<Finished>);

impl Drop for Active {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.control.cancel();
            let _ = worker.join();
        }
    }
}

impl Session {
    fn new(root: &Path) -> Result<Self> {
        Ok(Self {
            active: None,
            evidence: HashMap::new(),
            root: PrivateDirectory::create(root.join(token()?))?,
            last_id: None,
            used_bytes: 0,
        })
    }

    fn dispatch(&mut self, frame: &[u8]) -> Option<Value> {
        let request: Request<'_> = match serde_json::from_slice(frame) {
            Ok(request) => request,
            Err(error) => {
                let (code, kind) = if error.is_syntax() || error.is_eof() {
                    (-32700, "parse_error")
                } else {
                    (-32600, "invalid_request")
                };
                let id = serde_json::from_slice::<Value>(frame).ok().and_then(|v| {
                    v.get("id")?.as_u64().and_then(|id| u32::try_from(id).ok())
                });
                return Some(protocol::error(id, code, kind, "invalid request envelope"));
            }
        };
        let id = request.id;
        let error = |code, kind, detail| protocol::error(Some(id), code, kind, detail);
        if self.last_id.is_some_and(|previous| id <= previous) {
            return Some(error(-32600, "invalid_request_id", "request ids must increase within a session"));
        }
        self.last_id = Some(id);
        if request.jsonrpc.as_ref() != "2.0" || request.schema_version != VERSION {
            return Some(error(-32001, "unsupported_version", "use JSON-RPC 2.0 and schema version 1"));
        }
        match request.method.as_ref() {
            "hello" => {
                if params::<protocol::Hello>(&request).is_err() {
                    return Some(invalid_params(id));
                }
                return Some(protocol::success(id, json!({
                    "word_encoding": "u64-decimal-string",
                    "generations": protocol::GENERATIONS.iter().map(|(name, _)| name).collect::<Vec<_>>(),
                    "targets": protocol::TARGETS.iter().map(|(lane, compiler)| json!({"lane": lane, "compiler": compiler})).collect::<Vec<_>>(),
                    "limits": {"frame_bytes": FRAME_BYTES, "max_timeout_ms": MAX_TIMEOUT_MS,
                        "active_requests": 1, "evidence_handles": MAX_EVIDENCE,
                        "request_bytes": REQUEST_BYTES, "session_bytes": SESSION_BYTES}
                })));
            }
            "cancel" => {
                let Ok(input) = params::<protocol::Cancel>(&request) else { return Some(invalid_params(id)); };
                let Some(active) = self.active.as_mut().filter(|active| active.id == input.request_id) else {
                    return Some(error(-32008, "request_not_active", "the session does not own an active request with that id"));
                };
                if active.control.stop_reason() == Some("timeout") && !active.cancel_accepted {
                    return Some(error(-32008, "request_not_active", "the request deadline expired"));
                }
                active.cancel_accepted = true;
                active.control.cancel();
                return Some(protocol::success(id, json!({"request_id": input.request_id, "outcome": "cancellation_requested"})));
            }
            "generate" | "compare" | "replay" => (),
            _ => return Some(error(-32601, "unknown_method", "unsupported research method")),
        }
        if self.active.is_some() {
            return Some(error(-32003, "session_busy", "the session already owns an active request"));
        }
        let job = match request.method.as_ref() {
            "generate" => {
                let Ok(input) = params::<protocol::Generate>(&request) else { return Some(invalid_params(id)); };
                let Ok(seed) = protocol::parse_word(&input.seed) else { return Some(invalid_params(id)); };
                if !(3..=256).contains(&input.size) {
                    return Some(invalid_params(id));
                }
                let Some((_, generation)) = protocol::GENERATIONS.iter().find(|(name, _)| *name == input.generation.as_str()) else {
                    return Some(invalid_params(id));
                };
                Job::Generate { seed, size: input.size as usize, generation: *generation }
            }
            "compare" => {
                let Ok(input) = params::<protocol::Compare>(&request) else { return Some(invalid_params(id)); };
                let Ok(target) = Target::new(input.lane, input.compiler) else {
                    return Some(error(-32602, "unsupported_target", "use a lane and compiler pair from hello"));
                };
                if !(1..=MAX_TIMEOUT_MS).contains(&input.timeout_ms) {
                    return Some(invalid_params(id));
                }
                let Ok(case) = protocol::decode_case(input.case) else { return Some(invalid_params(id)); };
                Job::Compare { case, target, timeout_ms: input.timeout_ms }
            }
            "replay" => {
                let Ok(input) = params::<protocol::Replay>(&request) else { return Some(invalid_params(id)); };
                // No handle or other peer string goes through path resolution.
                let Some(evidence) = self.evidence.get(&input.evidence_handle) else {
                    return Some(error(-32002, "unknown_evidence_handle", "the session does not own this evidence handle"));
                };
                Job::Replay { bundle: evidence.directory.0.join("bundle"), target: evidence.target.clone(), timeout_ms: evidence.timeout_ms }
            }
            _ => unreachable!("validated method"),
        };
        if self.evidence.len() >= MAX_EVIDENCE || self.used_bytes >= SESSION_BYTES {
            return Some(error(-32006, "evidence_limit", "the session evidence limit has been reached"));
        }
        if self.start(id, job).is_err() {
            return Some(error(-32603, "internal_error", "cannot start request work"));
        }
        None
    }

    fn start(&mut self, id: u32, job: Job) -> Result<()> {
        let handle = token()?;
        let directory = PrivateDirectory::create(self.root.0.join(&handle))?;
        let root = directory.0.clone();
        let control = Control::new(job.timeout_ms());
        let worker_control = Arc::clone(&control);
        let max_bytes = REQUEST_BYTES.min(SESSION_BYTES - self.used_bytes);
        let worker = thread::Builder::new().name("research-rpc-work".into())
            .spawn(move || {
                let result = work::run(job, &root, Arc::clone(&worker_control), max_bytes);
                (worker_control.stop_reason(), result)
            })?;
        self.active = Some(Active { id, handle, directory: Some(directory), control, worker: Some(worker), cancel_accepted: false });
        Ok(())
    }

    fn finish(&mut self) -> Result<Option<Vec<u8>>> {
        if !self.active.as_ref().and_then(|active| active.worker.as_ref()).is_some_and(JoinHandle::is_finished) {
            return Ok(None);
        }
        let mut active = self.active.take().context("missing active request")?;
        let finished = active.worker.take().context("missing request worker")?.join();
        let id = active.id;
        let stopped = if active.cancel_accepted {
            Some("cancelled")
        } else {
            finished.as_ref().ok().and_then(|(reason, _)| *reason)
        };
        let response = if let Some(outcome) = stopped {
            protocol::success(id, json!({"outcome": outcome, "incomplete": true, "evidence_handle": null}))
        } else {
            match finished {
                Ok((_, Ok(finished))) => {
                    let mut result = serde_json::to_value(&finished.result)?;
                    result["evidence_handle"] = json!(active.handle);
                    result["incomplete"] = json!(false);
                    let (frame, fits) = encode_frame(&protocol::success(id, result))?;
                    // Do not hold evidence if the client cannot receive its handle.
                    if fits {
                        self.used_bytes += finished.bytes;
                        self.evidence.insert(active.handle.clone(), Retained {
                            directory: active.directory.take().context("missing request directory")?,
                            target: finished.result.target,
                            timeout_ms: finished.result.timeout_ms,
                        });
                    }
                    return Ok(Some(frame));
                }
                Ok((_, Err(error))) if error.is::<StorageLimitError>() => {
                    protocol::success(id, json!({"outcome": "storage_limit", "incomplete": true, "evidence_handle": null}))
                }
                _ => protocol::error(Some(id), -32603, "internal_error", "request did not produce a valid core report"),
            }
        };
        Ok(Some(encode_frame(&response)?.0))
    }
}

fn params<T: DeserializeOwned>(request: &Request<'_>) -> serde_json::Result<T> {
    serde_json::from_str(request.params.get())
}

fn invalid_params(id: u32) -> Value {
    protocol::error(Some(id), -32602, "invalid_params", "parameters do not match the method schema")
}
