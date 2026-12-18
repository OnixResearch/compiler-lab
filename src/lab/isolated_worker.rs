//! Parent-owned boundary for ordinary campaign work.

use super::{Case, CaseReport, Lane, Observation, Outcome, RunConfig};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum RunPolicy {
    /// Use the rootless Linux AArch64 campaign worker. Never use trusted execution as a substitute.
    Linux,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Evidence {
    schema: u32,
    requested: RunPolicy,
    case_sha256: String,
    config_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    manifest: Option<serde_json::Value>,
    stages: Vec<StageEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StageEvidence {
    backend: String,
    phase: String,
    effective: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable: Option<String>,
}

const RECEIPT: &str = "worker-isolation.json";

pub(super) fn has_receipt(bundle: &Path) -> bool {
    bundle.join(RECEIPT).symlink_metadata().is_ok()
}

impl Evidence {
    fn new(case: &Case, config: &RunConfig) -> Result<Self> {
        Ok(Self {
            schema: 1,
            requested: config.execution_policy.context("The worker policy is absent")?,
            case_sha256: digest(&serde_json::to_vec_pretty(case)?),
            config_sha256: digest(&serde_json::to_vec_pretty(config)?),
            manifest: None,
            stages: Vec::new(),
        })
    }

    pub(super) fn save(&self, directory: &Path) -> Result<()> {
        super::write_json(&directory.join(RECEIPT), self)
    }
}

// Check both retained records before any replay or tool inspection.
pub(super) fn retained(
    bundle: &Path,
    case_bytes: &[u8],
    config_bytes: &[u8],
    config: &RunConfig,
) -> Result<Option<Evidence>> {
    let receipt = bundle.join(RECEIPT);
    let report = bundle.join("report.json");
    let report_evidence = || -> Result<Option<serde_json::Value>> {
        let bytes = match fs::read(&report) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut report: serde_json::Value = serde_json::from_slice(&bytes)?;
        Ok(report.as_object_mut().and_then(|report| report.remove("isolation")))
    };
    let Some(policy) = config.execution_policy else {
        ensure!(!has_receipt(bundle), "An isolated bundle cannot replay in trusted mode");
        return Ok(None);
    };
    let evidence: Evidence = serde_json::from_slice(
        &fs::read(&receipt).context("Isolated replay needs its retained worker isolation record")?,
    )?;
    ensure!(
        report_evidence()? == Some(serde_json::to_value(&evidence)?),
        "The worker isolation record differs from the case report"
    );
    ensure!(
        evidence.schema == 1 && evidence.requested == policy,
        "The retained worker policy differs from the replay request"
    );
    ensure!(
        evidence.case_sha256 == digest(case_bytes) && evidence.config_sha256 == digest(config_bytes),
        "The retained worker isolation record does not identify this exact case and configuration"
    );
    Ok(Some(evidence))
}

fn digest(bytes: &[u8]) -> String {
    compiler_lab::dataset::digest(bytes)
}

fn unsupported(config: &RunConfig) -> Option<&'static str> {
    if !matches!(config.lane, Lane::Clif | Lane::C) {
        Some("The selected lane includes a stage with no Linux worker path. Select clif or c.")
    } else if config.clif_profiles.iter().any(|profile| profile.is_checked()) {
        Some("Checked CLIF compilation has no Linux worker path.")
    } else if config.compiler_matrix {
        Some("The C compiler matrix has no Linux worker path.")
    } else if config.lane == Lane::C
        && !matches!(config.c_compiler.as_str(), "cc" | "clang" | "clang-19" | "/usr/bin/clang-19")
    {
        Some("The C Linux worker requires the pinned system Clang 19. No other compiler can start.")
    } else if super::coverage_runtime::is_collecting() {
        Some("Counter collection has no Linux worker path.")
    } else if config.semantic_budget != 0 {
        Some("Semantic witness search has no Linux worker path.")
    } else {
        None
    }
}

fn observation(backend: &str, phase: &str, outcome: Outcome, note: String) -> Observation {
    Observation {
        backend: backend.to_owned(),
        phase: phase.to_owned(),
        outcome,
        note,
        values: None,
        process: None,
        compile_process: None,
        rust_run: None,
    }
}

fn unavailable(report: &mut CaseReport, backend: &str, phase: &str, reason: String) {
    report.isolation.as_mut().unwrap().stages.push(StageEvidence {
        backend: backend.to_owned(),
        phase: phase.to_owned(),
        effective: None,
        unavailable: Some(reason.clone()),
    });
    report.observations.push(observation(backend, phase, Outcome::Unavailable, reason));
}

pub(super) struct Campaign {
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    boundary: Option<Result<linux::Boundary, String>>,
}

impl Campaign {
    pub(super) fn new() -> Self {
        Self {
            #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
            boundary: None,
        }
    }

    pub(super) fn evaluate(
        &mut self,
        case: &Case,
        config: &RunConfig,
        previous: Option<&Evidence>,
    ) -> Result<CaseReport> {
        let retained_manifest = previous.and_then(|evidence| evidence.manifest.as_ref());
        let mut evidence = Evidence::new(case, config)?;
        evidence.manifest = retained_manifest.cloned();
        let mut report = CaseReport {
            schema: 1,
            seed: case.seed,
            expected: case.expected(),
            observations: Vec::new(),
            compilations: Default::default(),
            semantic: None,
            isolation: Some(evidence),
        };
        let backend = if config.lane == Lane::Clif { "clif" } else if config.lane == Lane::C { "c" } else { "campaign" };
        if let Some(reason) = unsupported(config) {
            unavailable(&mut report, backend, "stage_policy", reason.to_owned());
        } else {
            #[cfg(not(all(target_os = "linux", target_arch = "aarch64")))]
            unavailable(&mut report, backend, "isolation", "The Linux worker requires native Linux AArch64.".to_owned());
            #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
            match self.boundary.get_or_insert_with(|| linux::Boundary::prepare(config.lane).map_err(|error| format!("{error:#}"))) {
                Err(reason) => unavailable(&mut report, backend, "isolation", reason.clone()),
                Ok(boundary) => {
                    if retained_manifest.is_some_and(|manifest| manifest != &boundary.manifest) {
                        unavailable(&mut report, backend, "isolation", "The host cannot establish the retained worker policy and tool identities.".to_owned());
                    } else {
                        report.isolation.as_mut().unwrap().manifest = Some(boundary.manifest.clone());
                        boundary.evaluate(&mut report, case, config)?;
                    }
                }
            }
        }
        Ok(report)
    }
}

pub(crate) fn worker(role: &str, arguments: &[String]) -> Result<bool> {
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    return linux::worker(role, arguments);
    #[cfg(not(all(target_os = "linux", target_arch = "aarch64")))]
    {
        let _ = (role, arguments);
        anyhow::bail!("The worker requires native Linux AArch64")
    }
}

#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
mod linux {
    use super::*;
    use compiler_lab::{
        dataset::file_digest,
        engine,
        native_candidate::linux::{namespace_inodes, pid_exited, system_file},
        process::{OUTPUT_LIMIT, ProcessOutput, ProcessStatus, run_command, run_command_with_capture_budget},
    };
    use serde_json::{Value, json};
    use std::{
        collections::BTreeMap,
        ffi::{CStr, CString, OsStr},
        io::{self, Read, Write},
        os::{fd::AsRawFd, unix::{ffi::OsStrExt, fs::{MetadataExt, OpenOptionsExt, PermissionsExt}, process::CommandExt}},
        path::PathBuf,
        process::{Command, Stdio},
        time::Duration,
    };

    const LOADER: &str = "/lib/ld-linux-aarch64.so.1";
    const WORKER: &str = "/worker";
    const CLANG: &str = "/tools/clang-19";
    const LLD: &str = "/tools/ld.lld";
    const ALLOWED: &[u8] = b"compiler-lab worker public control\n";
    const PRIVATE: &[u8] = b"compiler-lab worker private control\n";
    const READY: &str = "compiler-lab campaign boundary ready";
    const LAUNCH_ERROR: &str = "compiler-lab worker cannot start: ";
    const SCRATCH_BYTES: u64 = 32 * 1024 * 1024;
    const MEMORY_BYTES: u64 = 2 * 1024 * 1024 * 1024;
    const FILE_BYTES: u64 = 4 * 1024 * 1024;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Result<Self> {
            let mut template = b"/tmp/compiler-lab-worker.XXXXXX\0".to_vec();
            // SAFETY: The template is writable and NUL-terminated.
            let path = unsafe { libc::mkdtemp(template.as_mut_ptr().cast()) };
            if path.is_null() {
                return Err(io::Error::last_os_error()).context("Create private worker scratch");
            }
            // SAFETY: mkdtemp returned the template with a NUL terminator.
            let path = unsafe { CStr::from_ptr(path) };
            Ok(Self(PathBuf::from(OsStr::from_bytes(path.to_bytes()))))
        }

        fn snapshot(&self, name: &str, bytes: &[u8], executable: bool) -> Result<PathBuf> {
            let path = self.0.join(name);
            // The read-only bind mount, not the file mode, must deny writes.
            // A 0400 sentinel would fail with EACCES before the mount check.
            fs::OpenOptions::new().write(true).create_new(true)
                .mode(if executable { 0o500 } else { 0o600 })
                .open(&path)?.write_all(bytes)?;
            Ok(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    type Bindings = BTreeMap<String, PathBuf>;

    fn insert(bindings: &mut Bindings, guest: impl Into<String>, source: PathBuf) -> Result<()> {
        let guest = guest.into();
        if let Some(old) = bindings.get(&guest) {
            ensure!(*old == source, "Conflicting worker bindings at {guest}");
        } else {
            bindings.insert(guest, source);
        }
        Ok(())
    }

    fn command(program: &Path) -> Command {
        let mut command = Command::new(program);
        command.env_clear().env("LC_ALL", "C").current_dir("/");
        command
    }

    fn runtime(program: &Path, loader: &Path, bindings: &mut Bindings) -> Result<()> {
        // The loader lists dependencies of trusted binaries. It does not run their entry points.
        let result = run_command(command(loader).arg("--list").arg(program), Duration::from_secs(10))?;
        ensure!(result.status == ProcessStatus::Success, "Cannot resolve the worker runtime for {}: {}", program.display(), result.stderr.trim());
        for line in result.stdout.lines().map(str::trim) {
            if line.is_empty() || line.starts_with("linux-vdso.so.1 ") {
                continue;
            }
            if let Some((name, path)) = line.split_once(" => ") {
                let path = path.split_ascii_whitespace().next().context("The runtime library path is absent")?;
                ensure!(path.starts_with("/lib/") || path.starts_with("/usr/lib/"), "The runtime library is not a system library: {path}");
                let source = system_file(path, false)?;
                if source == loader {
                    // A merged-/usr host prints the program interpreter as
                    // `/lib/ld-linux-aarch64.so.1 => <canonical loader>`. The loader
                    // is already bound at its canonical path.
                    ensure!(name.starts_with('/'), "Unexpected runtime listing: {line}");
                    continue;
                }
                ensure!(name != "." && name != ".." && !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte)), "Invalid runtime library name: {name}");
                insert(bindings, format!("/libraries/{name}"), source)?;
            } else {
                let path = line.split_ascii_whitespace().next().context("The loader entry is absent")?;
                ensure!(path.starts_with('/') && system_file(path, false)? == loader, "Unexpected runtime listing: {line}");
            }
        }
        Ok(())
    }

    fn identify(path: &Path) -> Result<Value> {
        let meta = fs::symlink_metadata(path)?;
        if meta.is_file() {
            Ok(json!({"sha256": file_digest(path)?}))
        } else {
            let mut entries = BTreeMap::new();
            fn visit(root: &Path, directory: &Path, entries: &mut BTreeMap<PathBuf, String>) -> Result<()> {
                for child in fs::read_dir(directory)? {
                    let path = child?.path();
                    let meta = fs::symlink_metadata(&path)?;
                    ensure!(meta.uid() == 0 && meta.mode() & 0o6022 == 0, "Unsafe SDK entry: {}", path.display());
                    if meta.is_dir() {
                        visit(root, &path, entries)?;
                    } else {
                        ensure!(meta.is_file(), "Non-regular SDK entry: {}", path.display());
                        entries.insert(path.strip_prefix(root)?.to_owned(), file_digest(&path)?);
                    }
                }
                Ok(())
            }
            ensure!(meta.is_dir(), "Invalid worker binding: {}", path.display());
            visit(path, path, &mut entries)?;
            Ok(json!({"tree_sha256": digest(&serde_json::to_vec(&entries)?)}))
        }
    }

    fn manifest_for(bindings: &Bindings) -> Result<BTreeMap<String, Value>> {
        bindings.iter().map(|(guest, path)| {
            let mut info = identify(path)?;
            // The worker has the same identity when installed at another path.
            if guest != WORKER {
                info["system_path"] = json!(path);
            }
            Ok((guest.clone(), info))
        }).collect()
    }

    pub(super) struct Boundary {
        bwrap: PathBuf,
        bootstrap: Bindings,
        build: Bindings,
        namespaces: [u64; 6],
        _scratch: Scratch,
        pub(super) manifest: Value,
    }

    impl Boundary {
        pub(super) fn prepare(lane: Lane) -> Result<Self> {
            Self::prepare_from(lane, Path::new("/proc/self/exe"))
        }

        fn prepare_from(lane: Lane, executable: &Path) -> Result<Self> {
            // SAFETY: These calls read process credentials only.
            ensure!(unsafe { libc::getuid() != 0 && libc::getuid() == libc::geteuid() && libc::getgid() == libc::getegid() }, "The Linux worker requires a non-root process with no elevated credentials");
            let bwrap = system_file("/usr/bin/bwrap", false)?;
            let loader = system_file(LOADER, false)?;
            let namespaces = namespace_inodes()?;
            // Check pidfd support before any workload can start.
            // SAFETY: This opens a descriptor for the current process.
            let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, libc::getpid(), 0_u32) };
            ensure!(fd >= 0, "The Linux worker requires pidfd support");
            // SAFETY: pidfd_open returned an owned descriptor.
            unsafe { libc::close(fd as i32) };
            let scratch = Scratch::new()?;
            let worker = scratch.0.join("worker");
            fs::copy(executable, &worker).context("Snapshot the worker executable")?;
            fs::set_permissions(&worker, fs::Permissions::from_mode(0o500))?;
            let mut bootstrap = Bindings::new();
            bootstrap.insert(WORKER.to_owned(), worker.clone());
            bootstrap.insert(LOADER.to_owned(), loader.clone());
            runtime(&worker, &loader, &mut bootstrap)?;
            let mut build = Bindings::new();
            if lane == Lane::C {
                build.insert(LOADER.to_owned(), loader.clone());
                for (host, guest) in [("/usr/bin/clang-19", CLANG), ("/usr/bin/ld.lld-19", LLD)] {
                    let tool = system_file(host, false)?;
                    runtime(&tool, &loader, &mut build)?;
                    insert(&mut build, guest, tool)?;
                }
                for (host, guest) in [
                    ("/usr/lib/llvm-19/lib/clang/19/include", "/sdk/clang"),
                    ("/usr/include/aarch64-linux-musl", "/sdk/musl"),
                ] {
                    insert(&mut build, guest, system_file(host, true)?)?;
                }
                for name in ["crt1.o", "crti.o", "crtn.o", "libc.a"] {
                    insert(&mut build, format!("/sdk/{name}"), system_file(&format!("/usr/lib/aarch64-linux-musl/{name}"), false)?)?;
                }
                insert(&mut build, "/sdk/libgcc.a", system_file("/usr/lib/gcc/aarch64-linux-gnu/14/libgcc.a", false)?)?;
            }
            let manifest = json!({
                "schema": 1, "policy": "linux_aarch64_campaign_v1",
                "bubblewrap_sha256": file_digest(&bwrap)?,
                "bootstrap_read_only": manifest_for(&bootstrap)?, "build_read_only": manifest_for(&build)?,
                "namespaces": ["user", "mount", "pid", "network", "ipc", "uts"],
                "nested_user_namespaces": "denied", "network": "socket and io_uring calls denied",
                "root": "empty read-only tmpfs, with no proc or devices in the final root",
                "scratch": "new per stage, writable only during C build, never retained",
                "limits": {"scratch_bytes": SCRATCH_BYTES, "memory_bytes_per_process": MEMORY_BYTES,
                    "file_bytes": FILE_BYTES, "capture_bytes_total": OUTPUT_LIMIT, "process_count_per_uid": 64,
                    "open_files": 128, "cpu_seconds": 60, "max_wall_ms": 30_000},
            });
            Ok(Self { bwrap, bootstrap, build, namespaces, _scratch: scratch, manifest })
        }
    }

    impl Boundary {
        fn stage(
            &self,
            backend: &str,
            phase: &str,
            role: &str,
            mode: &str,
            input: (&str, &[u8]),
            timeout_ms: u64,
            report: &mut CaseReport,
        ) -> Option<(ProcessOutput, bool)> {
            let timeout_ms = timeout_ms.min(30_000);
            let result = self.run_stage(role, mode, input, timeout_ms);
            match result {
                Ok((output, truncated, private_checks)) => {
                    let policy = json!({
                        "manifest_sha256": digest(&serde_json::to_vec(&self.manifest).expect("valid manifest")),
                        "role": role, "mode": mode, "input_mount": input.0, "input_sha256": digest(input.1),
                        "wall_ms": timeout_ms, "writable_scratch_bytes": if role == "build" { SCRATCH_BYTES } else { 0 },
                        "private_checks": private_checks, "cleanup": "verified_namespace_init_exit",
                        "capture_truncated": truncated,
                    });
                    report.isolation.as_mut().unwrap().stages.push(StageEvidence {
                        backend: backend.to_owned(), phase: phase.to_owned(), effective: Some(policy), unavailable: None,
                    });
                    Some((output, truncated))
                }
                Err(error) => {
                    unavailable(report, backend, phase, format!("{error:#}"));
                    None
                }
            }
        }

        fn run_stage(
            &self,
            role: &str,
            mode: &str,
            input: (&str, &[u8]),
            timeout_ms: u64,
        ) -> Result<(ProcessOutput, bool, &'static str)> {
            let scratch = Scratch::new()?;
            let input_file = scratch.snapshot("input", input.1, role == "execute")?;
            let public = scratch.snapshot("allowed", ALLOWED, false)?;
            let private = scratch.snapshot("private", PRIVATE, false)?;
            let info = scratch.0.join("namespace.json");
            let info_file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&info)?;
            let fd = info_file.as_raw_fd();
            let mut command = command(&self.bwrap);
            command.arg("--info-fd").arg(fd.to_string());
            // SAFETY: The info file is open until the monitored process stops. fcntl is async-signal-safe.
            unsafe {
                command.pre_exec(move || {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 { return Err(io::Error::last_os_error()); }
                    Ok(())
                });
            }
            command.args([
                "--unshare-user", "--unshare-pid", "--unshare-net", "--unshare-ipc", "--unshare-uts",
                "--disable-userns", "--as-pid-1", "--die-with-parent", "--cap-drop", "ALL",
                "--cap-add", "CAP_SYS_CHROOT", "--clearenv", "--chdir", "/",
                "--proc", "/proc", "--remount-ro", "/proc",
            ]);
            let mut mounts = vec!["/".to_owned(), "/proc".to_owned()];
            for (guest, source) in &self.bootstrap {
                command.arg("--ro-bind").arg(source).arg(guest);
                mounts.push(guest.clone());
            }
            for (guest, source) in [(input.0, &input_file), ("/policy-sentinel", &public)] {
                let mount = format!("/jail{guest}");
                command.arg("--ro-bind").arg(source).arg(&mount);
                mounts.push(mount);
            }
            if role == "build" {
                for (guest, source) in &self.build {
                    let mount = format!("/jail{guest}");
                    command.arg("--ro-bind").arg(source).arg(&mount);
                    mounts.push(mount);
                }
                command.args(["--size", &SCRATCH_BYTES.to_string(), "--tmpfs", "/jail/tmp"]);
                mounts.push("/jail/tmp".to_owned());
            }
            command.args(["--remount-ro", "/", "--", LOADER, "--library-path", "/libraries", WORKER,
                "__campaign-worker", role, "--", mode]).arg(private);
            command.args(self.namespaces.iter().map(u64::to_string)).args(&mounts);
            let mut remaining = OUTPUT_LIMIT;
            let result = run_command_with_capture_budget(&mut command, Duration::from_millis(timeout_ms), &mut remaining);
            drop(info_file);
            let data = fs::File::open(&info)?.take(4097);
            let contents = io::read_to_string(data)?;
            if !contents.is_empty() {
                ensure!(contents.len() <= 4096, "The namespace record exceeds its limit");
                let names: Value = serde_json::from_str(&contents).context("Read the namespace record")?;
                let pid = names["child-pid"].as_i64().context("The namespace init PID is absent")?;
                pid_exited(libc::pid_t::try_from(pid)?)?;
            }
            let (output, truncated) = result?;
            ensure!(!contents.is_empty() && output.stderr.lines().next() == Some(READY),
                "The Linux boundary did not start: {}", super::super::process_reason(&output));
            if output.exit_code == Some(125) {
                if let Some(reason) = output.stderr.lines().nth(1).and_then(|line| line.strip_prefix(LAUNCH_ERROR)) {
                    anyhow::bail!("Missing worker prerequisite: {reason}");
                }
            }
            Ok((output, truncated, "read allowed input, deny private read and writes, deny sockets"))
        }

        pub(super) fn evaluate(&self, report: &mut CaseReport, case: &Case, config: &RunConfig) -> Result<()> {
            let expected = |item: &mut Observation, report: &CaseReport| {
                let reference = report.observations.first().and_then(|reference| reference.values.as_deref());
                if let Some(reference) = reference {
                    super::super::compare(item, reference, false, case.output_stride());
                }
                super::super::compare(item, &report.expected, true, case.output_stride());
            };
            if config.lane == Lane::Clif {
                let bytes = serde_json::to_vec_pretty(case)?;
                let mut modes = vec!["interpreter"];
                for profile in &config.clif_profiles {
                    for opt in ["none", "speed", "speed_and_size"] {
                        modes.push(profile.mode(opt)?);
                    }
                }
                for mode in modes {
                    let backend = format!("clif-{mode}");
                    let phase = if mode == "interpreter" { "interpret" } else { "compile_and_execute" };
                    let Some((process, truncated)) = self.stage(&backend, phase, "clif", mode,
                        ("/case.json", &bytes), config.timeout_ms, report) else { break; };
                    let mut item = process_observation(&backend, phase, process, truncated);
                    if item.outcome == Outcome::Pass {
                        match super::super::decode_clif_report(&item.process.as_ref().unwrap().stdout,
                            case.output_word_count(), false, |_, _| Ok(())) {
                            Ok(values) => item.values = Some(values),
                            Err(error) => {
                                item.outcome = Outcome::InvalidOutput;
                                item.note = format!("{error:#}");
                            }
                        }
                    }
                    expected(&mut item, report);
                    report.observations.push(item);
                }
            } else {
                let source = case.to_c();
                for opt in ["0", "2"] {
                    let backend = format!("c-o{opt}");
                    let Some((process, truncated)) = self.stage(&backend, "compile", "build", opt,
                        ("/case.c", source.as_bytes()), config.timeout_ms, report) else { break; };
                    let mut build = process_observation(&backend, "compile", process, truncated);
                    if build.outcome != Outcome::Pass {
                        report.observations.push(build);
                        continue;
                    }
                    let compiled = build.process.as_mut().unwrap();
                    let artifact = compiled.stdout_raw.take().unwrap_or_else(|| std::mem::take(&mut compiled.stdout).into_bytes());
                    compiled.stdout.clear();
                    compiled.stdout_utf8 = None;
                    if !artifact.starts_with(b"\x7fELF") {
                        build.outcome = Outcome::CompilerFailure;
                        build.note = "The compiler did not return a native ELF artifact".to_owned();
                        report.observations.push(build);
                        continue;
                    }
                    let Some((process, truncated)) = self.stage(&backend, "execute", "execute", opt,
                        ("/program", &artifact), config.timeout_ms, report) else {
                        report.observations.last_mut().unwrap().compile_process = build.process;
                        break;
                    };
                    let mut item = process_observation(&backend, "execute", process, truncated);
                    item.compile_process = build.process;
                    super::super::parse(&mut item, case.output_word_count());
                    expected(&mut item, report);
                    report.observations.push(item);
                }
            }
            Ok(())
        }
    }

    fn process_observation(backend: &str, phase: &str, mut process: ProcessOutput, truncated: bool) -> Observation {
        if let Some(diagnostic) = process.stderr.strip_prefix(READY).and_then(|data| data.strip_prefix('\n')) {
            process.stderr = diagnostic.to_owned();
            if let Some(raw) = &mut process.stderr_raw {
                raw.drain(..READY.len() + 1);
            }
        }
        let outcome = match process.status {
            ProcessStatus::Success if truncated => Outcome::InvalidOutput,
            ProcessStatus::Success => Outcome::Pass,
            ProcessStatus::Failure if matches!(phase, "compile" | "compile_and_execute") => Outcome::CompilerFailure,
            ProcessStatus::Failure => Outcome::ExecutionFailure,
            ProcessStatus::Timeout => Outcome::Timeout,
            ProcessStatus::StorageLimit => Outcome::StorageLimit,
        };
        let note = if truncated { "The worker capture exceeds its limit".to_owned() }
            else if outcome == Outcome::Pass { String::new() }
            else { super::super::process_reason(&process) };
        let mut item = observation(backend, phase, outcome, note);
        item.process = Some(process);
        item
    }

    // The entry point runs no case work before all admission checks pass.
    pub(super) fn worker(role: &str, args: &[String]) -> Result<bool> {
        ensure!(matches!(role, "clif" | "build" | "execute" | "cleanup-probe") && args.len() >= 8, "Invalid campaign worker arguments");
        let mode = &args[0];
        let private = Path::new(&args[1]);
        let host_ids: Vec<u64> = args[2..8].iter().map(|id| id.parse()).collect::<Result<_, _>>()?;
        let build = role == "build";
        let expected_mounts = &args[8..];
        check_namespaces(&host_ids)?;
        check_mounts(expected_mounts, build)?;
        // SAFETY: These are fixed paths in the parent-built mount namespace.
        ensure!(unsafe { libc::chroot(c"/jail".as_ptr()) == 0 && libc::chdir(c"/".as_ptr()) == 0 }, "Cannot enter the worker root");
        // SAFETY: Close only descriptors above standard input, output and error.
        ensure!(unsafe { libc::syscall(libc::SYS_close_range, 3_u32, u32::MAX, 0_u32) } == 0, "Cannot close inherited descriptors");
        drop_privileges()?;
        check_files(private, build)?;
        filter(build || role == "cleanup-probe")?;
        // SAFETY: No network traffic is sent. This call tests seccomp admission only.
        for family in [libc::AF_INET, libc::AF_INET6, libc::AF_UNIX] {
            let fd = unsafe { libc::socket(family, libc::SOCK_STREAM, 0) };
            ensure!(fd == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::EPERM), "Socket creation is not blocked");
        }
        eprintln!("{READY}");
        match role {
            "clif" => {
                ensure!(matches!(mode.as_str(), "interpreter" | "none" | "speed" | "speed_and_size"), "Unknown CLIF mode");
                let case: Case = serde_json::from_slice(&fs::read("/case.json")?)?;
                case.validate()?;
                let values = engine::run(&case, mode)?;
                super::super::write_worker_report(Some(values), None, 0, 0, None)?;
                Ok(true)
            }
            "build" => build_c(mode),
            "execute" => {
                let error = Command::new("/program").env_clear().exec();
                Err(error).context("Execute the compiled C artifact")
            },
            "cleanup-probe" => {
                // The private test uses a descendant with the same process rules as a C build.
                // SAFETY: The child calls only pause and does not return from the fork.
                let pid = unsafe { libc::fork() };
                ensure!(pid >= 0, "Cannot start the private descendant control");
                if pid > 0 {
                    eprintln!("compiler-lab private descendant started");
                }
                loop {
                    // SAFETY: pause takes no arguments and touches no shared memory.
                    unsafe { libc::pause() };
                }
            }
            _ => unreachable!(),
        }
    }

    fn launch_failed(error: io::Error) -> ! {
        eprintln!("{LAUNCH_ERROR}{error}");
        std::process::exit(125);
    }

    fn build_c(mode: &str) -> Result<bool> {
        ensure!(matches!(mode, "0" | "2"), "Unknown C optimization");
        let status = Command::new(CLANG).env_clear().env("LC_ALL", "C").env("LD_LIBRARY_PATH", "/libraries")
            .env("TMPDIR", "/tmp").current_dir("/tmp").stdout(Stdio::from(io::stderr()))
            .args(["--no-default-config", "--target=aarch64-unknown-linux-musl", "-fintegrated-as", "-std=c11",
                "-nostdinc", "-isystem", "/sdk/clang", "-isystem", "/sdk/musl", &format!("-O{mode}"),
                "-fno-stack-protector", "-fno-pie", "-static", "-no-pie", "-nostdlib", "--ld-path=/tools/ld.lld",
                "-Wl,--threads=1,-z,noexecstack", "/sdk/crt1.o", "/sdk/crti.o", "/case.c", "/sdk/libc.a",
                "/sdk/libgcc.a", "/sdk/crtn.o", "-o", "/tmp/program"])
            .status().unwrap_or_else(|error| launch_failed(error));
        if !status.success() { return Ok(false); }
        let file = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open("/tmp/program")?;
        let meta = file.metadata()?;
        ensure!(meta.is_file() && meta.len() > 0 && meta.len() <= FILE_BYTES, "The compiler artifact is not a bounded regular file");
        io::copy(&mut file.take(FILE_BYTES), &mut io::stdout().lock())?;
        Ok(true)
    }

    fn check_namespaces(host_ids: &[u64]) -> Result<()> {
        ensure!(std::process::id() == 1, "The worker is not the PID namespace init");
        ensure!(namespace_inodes()?.iter().zip(host_ids).all(|(guest, host)| guest != host), "A worker namespace is shared with the host");
        let network = fs::read_to_string("/proc/net/dev")?;
        let mut interfaces = network.lines().skip(2).filter_map(|line| line.split_once(':').map(|(name, _)| name.trim()));
        ensure!(interfaces.next() == Some("lo") && interfaces.next().is_none(), "The worker network has a non-loopback interface");
        Ok(())
    }

    fn check_mounts(expected: &[String], build: bool) -> Result<()> {
        use std::collections::BTreeSet;
        let mut required: BTreeSet<_> = expected.iter().map(String::as_str).collect();
        let mut masks: BTreeSet<_> = ["/proc/sys", "/proc/sysrq-trigger", "/proc/irq", "/proc/bus"].into_iter().collect();
        for line in fs::read_to_string("/proc/self/mountinfo")?.lines() {
            let mut columns = line.split_ascii_whitespace().skip(4);
            let path = columns.next().context("Missing mount point")?;
            let flags = columns.next().context("Missing mount flags")?;
            let contains = |wanted| flags.split(',').any(|flag| flag == wanted);
            ensure!(required.remove(path) || masks.remove(path), "Unexpected worker mount: {path}");
            let writable = build && path == "/jail/tmp";
            ensure!(contains("nosuid") && contains("nodev") && contains(if writable { "rw" } else { "ro" }), "Unsafe worker mount flags at {path}: {flags}");
        }
        ensure!(required.is_empty(), "Missing worker mounts: {required:?}");
        ensure!(fs_type(c"/")? == libc::TMPFS_MAGIC && fs_type(c"/proc")? == libc::PROC_SUPER_MAGIC,
            "The worker root or proc mount has the wrong type");
        Ok(())
    }

    fn fs_type(path: &CStr) -> Result<libc::c_long> {
        let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: statfs writes a statfs structure on success.
        if unsafe { libc::statfs(path.as_ptr(), info.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error()).context("Read worker filesystem type");
        }
        Ok(unsafe { info.assume_init() }.f_type)
    }

    fn check_files(private: &Path, build: bool) -> Result<()> {
        ensure!(private.is_absolute() && private.file_name().is_some_and(|name| name == "private"), "Invalid private control path");
        ensure!(fs::read("/policy-sentinel")? == ALLOWED, "The worker cannot read the allowed control");
        for path in ["/proc", "/dev", "/etc", "/home", "/root"] {
            ensure!(fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound), "The worker can inspect {path}");
        }
        ensure!(fs::File::open(private).is_err_and(|error| error.kind() == io::ErrorKind::NotFound), "The worker can read the private control");
        ensure!(fs::OpenOptions::new().write(true).open("/policy-sentinel").is_err_and(|error| error.raw_os_error() == Some(libc::EROFS)), "The worker can write to the allowed control");
        ensure!(fs::OpenOptions::new().write(true).create_new(true).open("/.write-control").is_err_and(|error| error.raw_os_error() == Some(libc::EROFS)), "The worker can write to its root");
        if build {
            ensure!(fs_type(c"/tmp")? == libc::TMPFS_MAGIC, "The worker scratch is not tmpfs");
            let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
            // SAFETY: statvfs writes a statvfs structure on success.
            ensure!(unsafe { libc::statvfs(c"/tmp".as_ptr(), info.as_mut_ptr()) } == 0, "Cannot read the scratch limit");
            let info = unsafe { info.assume_init() };
            ensure!(info.f_frsize > 0 && info.f_blocks <= SCRATCH_BYTES / info.f_frsize, "The scratch limit exceeds the policy");
            fs::OpenOptions::new().write(true).create_new(true).open("/tmp/.write-control")?;
            fs::remove_file("/tmp/.write-control")?;
        } else {
            ensure!(fs::symlink_metadata("/tmp").is_err_and(|error| error.kind() == io::ErrorKind::NotFound), "Only the build worker can access scratch");
        }
        Ok(())
    }

    fn drop_privileges() -> Result<()> {
        #[repr(C)]
        struct CapHeader { version: u32, pid: i32 }
        let header = CapHeader { version: 0x2008_0522, pid: 0 };
        let caps = [[0_u32; 3]; 2];
        // SAFETY: These calls affect the current process only. The capset structures use the kernel ABI.
        ensure!(unsafe {
            libc::umask(0o077);
            libc::prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_CLEAR_ALL, 0, 0, 0) == 0
                && libc::syscall(libc::SYS_capset, &header, &caps) == 0
                && libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) == 0
                && libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
        }, "Cannot drop worker privileges");
        for (which, limit) in [(libc::RLIMIT_AS, MEMORY_BYTES), (libc::RLIMIT_FSIZE, FILE_BYTES),
            (libc::RLIMIT_CPU, 60), (libc::RLIMIT_NPROC, 64), (libc::RLIMIT_NOFILE, 128),
            (libc::RLIMIT_CORE, 0), (libc::RLIMIT_MEMLOCK, 0), (libc::RLIMIT_STACK, 8 * 1024 * 1024)] {
            let mut current = std::mem::MaybeUninit::<libc::rlimit>::uninit();
            // SAFETY: getrlimit writes a limit structure on success.
            ensure!(unsafe { libc::getrlimit(which, current.as_mut_ptr()) } == 0, "Cannot read resource limit {which}");
            let bound = unsafe { current.assume_init() }.rlim_cur.min(limit);
            let limited = libc::rlimit { rlim_cur: bound, rlim_max: bound };
            // SAFETY: setrlimit reads the initialized limit structure.
            ensure!(unsafe { libc::setrlimit(which, &limited) } == 0, "Cannot set resource limit {which}");
        }
        Ok(())
    }

    fn filter(build: bool) -> Result<()> {
        const LOAD: u16 = 0x20;
        const JEQ: u16 = 0x15;
        const AND: u16 = 0x54;
        const RET: u16 = 0x06;
        const ALLOW: u32 = 0x7fff_0000;
        const ERRNO: u32 = 0x0005_0000;
        const DENY: u32 = ERRNO | libc::EPERM as u32;
        const AUDIT_ARCH_AARCH64: u32 = 0xc000_00b7;
        let instruction = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
        let mut code = vec![instruction(LOAD, 0, 0, 4), instruction(JEQ, 1, 0, AUDIT_ARCH_AARCH64),
            instruction(RET, 0, 0, 0x8000_0000), instruction(LOAD, 0, 0, 0)];
        // Deny network and alternate syscall paths. Keep descendants in the PID namespace and process group.
        for syscall in [libc::SYS_socket, libc::SYS_socketpair, libc::SYS_io_uring_setup,
            libc::SYS_io_uring_enter, libc::SYS_io_uring_register, libc::SYS_bpf,
            libc::SYS_setsid, libc::SYS_setpgid, libc::SYS_unshare, libc::SYS_setns,
            libc::SYS_ptrace, libc::SYS_process_vm_readv, libc::SYS_process_vm_writev,
            libc::SYS_pidfd_getfd, libc::SYS_open_by_handle_at, libc::SYS_keyctl, libc::SYS_add_key,
            libc::SYS_request_key, libc::SYS_perf_event_open, libc::SYS_userfaultfd] {
            code.push(instruction(JEQ, 0, 1, syscall as u32));
            code.push(instruction(RET, 0, 0, DENY));
        }
        code.extend([instruction(JEQ, 0, 1, libc::SYS_clone3 as u32), instruction(RET, 0, 0, ERRNO | libc::ENOSYS as u32)]);
        // Let glibc fork and posix_spawn create children only during a C build.
        if build {
            let flags = (libc::CSIGNAL | libc::CLONE_VM | libc::CLONE_VFORK | libc::CLONE_CHILD_SETTID | libc::CLONE_CHILD_CLEARTID) as u32;
            code.extend([instruction(JEQ, 0, 4, libc::SYS_clone as u32), instruction(LOAD, 0, 0, 16),
                instruction(AND, 0, 0, !flags), instruction(JEQ, 1, 0, 0), instruction(RET, 0, 0, DENY)]);
        } else {
            code.extend([instruction(JEQ, 0, 1, libc::SYS_clone as u32), instruction(RET, 0, 0, DENY)]);
        }
        code.push(instruction(RET, 0, 0, ALLOW));
        let program = libc::sock_fprog { len: code.len() as u16, filter: code.as_mut_ptr() };
        // SAFETY: prctl reads the filter instructions during this call.
        ensure!(unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) } == 0,
            "Cannot install the worker syscall filter");
        Ok(())
    }

    #[cfg(test)]
    #[test]
    #[ignore = "needs a built CLI and an eligible native Linux AArch64 host"]
    fn native_campaign_workers() -> Result<()> {
        let executable = fs::canonicalize(std::env::var_os("COMPILER_LAB_NATIVE_TEST_BINARY").context("Set COMPILER_LAB_NATIVE_TEST_BINARY to the built CLI")?)?;
        let dir = tempfile::tempdir()?;
        for (lane, name) in [(Lane::Clif, "clif"), (Lane::C, "c")] {
            let collect = |policy| -> Result<Vec<Vec<u64>>> {
                let out = dir.path().join(format!("{name}-{policy}"));
                let mut run = Command::new(&executable);
                run.args(["run", "--lane", name, "--seed", "14", "--size", "3", "--cases", "1", "--out"]).arg(&out);
                if lane == Lane::C {
                    run.args(["--c-compiler", "/usr/bin/clang-19"]);
                }
                if policy == "linux" {
                    run.args(["--execution-policy", "linux"]);
                }
                let result = run_command(&mut run, Duration::from_secs(120))?;
                ensure!(result.status == ProcessStatus::Success, "{name} {policy}: {}\n{}", result.stdout, result.stderr);
                let bytes = fs::read(out.join("campaign-cases.jsonl"))?;
                let report: CaseReport = serde_json::from_slice(&bytes)?;
                if policy == "linux" {
                    let evidence = report.isolation.as_ref().context("Missing isolated case evidence")?;
                    ensure!(evidence.stages.len() == 4 && evidence.stages.iter().all(|stage| stage.effective.is_some()), "Missing effective stage policy");
                }
                report.observations.into_iter().map(|item| item.values.context("Missing comparison values")).collect()
            };
            assert_eq!(collect("trusted")?, collect("linux")?);
        }

        let boundary = Boundary::prepare_from(Lane::Clif, &executable)?;
        let config = RunConfig { execution_policy: Some(RunPolicy::Linux), ..RunConfig::default() };
        let case = compiler_lab::case::generate_with_profile(14, 3, config.generation);
        let bytes = serde_json::to_vec_pretty(&case)?;
        let mut evidence = Evidence::new(&case, &config)?;
        evidence.manifest = Some(boundary.manifest.clone());
        let mut report = CaseReport { schema: 1, seed: case.seed, expected: case.expected(), observations: Vec::new(),
            semantic: None, compilations: Default::default(), isolation: Some(evidence) };
        let (process, truncated) = boundary.stage("private-control", "execute", "cleanup-probe", "none", ("/case.json", &bytes),
            5000, &mut report).with_context(|| format!("{:?}", report.observations))?;
        ensure!(process.stderr.contains("compiler-lab private descendant started"), "The private control did not start its child");
        let observation = process_observation("private-control", "execute", process, truncated);
        assert_eq!(observation.outcome, Outcome::Timeout);
        report.observations.push(observation);
        let bundle = dir.path().join("timeout");
        fs::create_dir(&bundle)?;
        super::super::save_bundle(&bundle, &case, &config, Some(&report))?;
        let replay = dir.path().join("replay");
        let result = run_command(Command::new(executable).arg("replay").arg(bundle).arg("--out").arg(replay), Duration::from_secs(120))?;
        ensure!(result.status == ProcessStatus::Success, "Timeout replay: {}\n{}", result.stdout, result.stderr);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(lane: Lane) -> RunConfig {
        RunConfig { lane, execution_policy: Some(RunPolicy::Linux), ..RunConfig::default() }
    }

    #[test]
    fn unsupported_stage_never_discovers_tools() {
        let root = tempfile::tempdir().unwrap();
        let out = root.path().join("campaign");
        let mut selected = config(Lane::Native);
        selected.c_compiler = root.path().join("unavailable-compiler").display().to_string();
        assert!(!super::super::campaign(&out, 14, 1, 3, selected).unwrap());
        let failure = out.join("failures/case-000000-seed-14");
        let report: CaseReport = serde_json::from_slice(&fs::read(failure.join("report.json")).unwrap()).unwrap();
        assert_eq!(report.verdict().outcome(), Outcome::Unavailable);
        assert_eq!(report.observations[0].phase, "stage_policy");
        assert!(report.observations[0].process.is_none());
        assert!(fs::read_dir(out.join("work")).unwrap().next().is_none());
        assert!(!failure.join("case.clif").exists());
    }

    #[cfg(not(all(target_os = "linux", target_arch = "aarch64")))]
    #[test]
    fn unavailable_host_replay_cannot_downgrade() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        let replay = root.path().join("replay");
        assert!(!super::super::campaign(&source, 14, 1, 3, config(Lane::Clif)).unwrap());
        let failure = source.join("failures/case-000000-seed-14");
        assert!(!super::super::replay(&failure, &replay).unwrap());
        let report: CaseReport = serde_json::from_slice(&fs::read(replay.join("report.json")).unwrap()).unwrap();
        assert_eq!(report.verdict().outcome(), Outcome::Unavailable);
        assert_eq!(report.observations[0].phase, "isolation");
        assert!(report.observations[0].process.is_none());
        assert_eq!(fs::read(replay.join(RECEIPT)).unwrap(), fs::read(failure.join(RECEIPT)).unwrap());

        let original = fs::read(failure.join("config.json")).unwrap();
        let mut changed = original.clone();
        changed.push(b'\n');
        fs::write(failure.join("config.json"), changed).unwrap();
        let invalid = root.path().join("invalid");
        let error = super::super::replay(&failure, &invalid).unwrap_err();
        assert!(error.to_string().contains("exact case and configuration"));

        super::super::write_json(&failure.join("config.json"), &RunConfig::default()).unwrap();
        let error = super::super::replay(&failure, &invalid).unwrap_err();
        assert!(error.to_string().contains("cannot replay in trusted mode"));
        fs::remove_file(failure.join(RECEIPT)).unwrap();
        let error = super::super::replay(&failure, &invalid).unwrap_err();
        assert!(error.to_string().contains("cannot run with a trusted configuration"));
        assert!(!invalid.exists());
    }

    #[test]
    fn trusted_config_has_no_execution_policy_field() {
        let trusted = RunConfig::default();
        let value = serde_json::to_value(&trusted).unwrap();
        assert!(value.get("execution_policy").is_none());
        let decoded: RunConfig = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), value);
    }
}
