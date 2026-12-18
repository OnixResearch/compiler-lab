use super::{Options, stop};
use crate::validation::Session;
use anyhow::Result;
use serde_json::{Value, json};

const AARCH64_TARGET: &str = "aarch64-unknown-linux-gnu";
const X86_64_TARGET: &str = "x86_64-unknown-linux-gnu";
pub(super) const TARGET: &str = if cfg!(target_arch = "aarch64") {
    AARCH64_TARGET
} else {
    X86_64_TARGET
};
const HOST_REQUIREMENT: &str = "Linux isolation requires a non-root Linux x86-64 or AArch64 host with unprivileged user namespaces and the Debian 13 toolchain";

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[doc(hidden)]
pub use supported::{namespace_inodes, pid_exited, system_file};

pub(super) fn prepare(
    session: &mut Session,
    options: &Options,
    report: &mut Value,
) -> Result<Boundary> {
    let result = Boundary::prepare(session, options);
    let policy = match &result {
        Ok(_) => json!({"target": TARGET, "status": "available", "probe": "isolation-linux-policy-probe.json"}),
        Err(error) => json!({"target": TARGET, "status": "unavailable", "detail": format!("{error:#}")}),
    };
    session.write("linux-isolation.json", &policy)?;
    report["linux_isolation"] = policy;
    result.map_err(|error| stop("isolation_unavailable", format!("{error:#}")))
}

#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
)))]
pub(super) enum Boundary {}

#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
)))]
impl Boundary {
    fn prepare(_: &mut Session, _: &Options) -> Result<Self> {
        anyhow::bail!(
            "{HOST_REQUIREMENT}. This host is {} {}. On Apple AArch64 use --isolation darwin or --isolation apple-container",
            std::env::consts::OS,
            std::env::consts::ARCH,
        )
    }

    pub(super) fn assemble(
        &self,
        _: &mut Session,
        _: &mut Value,
    ) -> Result<(crate::process::ProcessOutput, Vec<String>, Vec<u8>)> {
        match *self {}
    }

    pub(super) fn inspect(&self, _: &mut Session, _: &mut Value, _: &[u8]) -> Result<()> {
        match *self {}
    }

    pub(super) fn execute(
        &self,
        _: &mut Session,
        _: &mut Value,
        _: &[u8],
    ) -> Result<crate::process::ProcessOutput> {
        match *self {}
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
pub(super) use supported::Boundary;

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
mod supported {
    use super::{HOST_REQUIREMENT, Options, Result, Session, TARGET, Value, json, stop};
    use crate::dataset::{digest, file_digest};
    use crate::native_candidate::{classify, read_limited};
    use crate::process::{OUTPUT_LIMIT, ProcessOutput, ProcessStatus};
    use anyhow::{Context, ensure};
    use serde::Serialize;
    use std::collections::BTreeMap;
    use std::fs;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};

    const BWRAP: &str = "/usr/bin/bwrap";
    const GCC: &str = if cfg!(target_arch = "aarch64") {
        "/usr/bin/aarch64-linux-gnu-gcc"
    } else {
        "/usr/bin/x86_64-linux-gnu-gcc"
    };
    const CLANG: &str = "/usr/bin/clang-19";
    const OBJDUMP: &str = "/usr/bin/llvm-objdump-19";
    const LLD: &str = "/usr/bin/ld.lld-19";
    const LOADER: &str = if cfg!(target_arch = "aarch64") {
        "/lib/ld-linux-aarch64.so.1"
    } else {
        "/lib64/ld-linux-x86-64.so.2"
    };
    const RUNNER_TARGET: &str = if cfg!(target_arch = "aarch64") {
        "aarch64-unknown-linux-musl"
    } else {
        "x86_64-unknown-linux-musl"
    };
    const MUSL_INCLUDE: &str = if cfg!(target_arch = "aarch64") {
        "/usr/include/aarch64-linux-musl"
    } else {
        "/usr/include/x86_64-linux-musl"
    };
    const MUSL_LIB: &str = if cfg!(target_arch = "aarch64") {
        "/usr/lib/aarch64-linux-musl"
    } else {
        "/usr/lib/x86_64-linux-musl"
    };
    const LIBGCC: &str = if cfg!(target_arch = "aarch64") {
        "/usr/lib/gcc/aarch64-linux-gnu/14/libgcc.a"
    } else {
        "/usr/lib/gcc/x86_64-linux-gnu/14/libgcc.a"
    };
    const OUTPUT_BYTES: u64 = 4 * 1024 * 1024;
    const SCRATCH_BYTES: &str = "33554432";
    const READY: &str = "compiler-lab Linux boundary ready";
    const GATE_SOURCE: &[u8] = include_bytes!("linux_gate.c");
    const ASSEMBLER: &str = "/tools/clang-19";
    const INSPECTOR: &str = "/tools/llvm-objdump-19";
    const LINKER: &str = "/tools/ld.lld";
    const NAMESPACES: &[&str] = &["user", "mnt", "pid", "net", "ipc", "uts"];
    const LINKER_ARG: &str = "--ld-path=/tools/ld.lld";

    #[derive(Clone, Serialize)]
    struct Binding {
        source: PathBuf,
        destination: String,
    }

    impl Binding {
        fn new(source: impl Into<PathBuf>, destination: impl Into<String>) -> Self {
            Self { source: source.into(), destination: destination.into() }
        }
    }

    pub(in crate::native_candidate) struct Boundary {
        root: PathBuf,
        bwrap: PathBuf,
        gate: PathBuf,
        bwrap_sha256: String,
        gate_sha256: String,
        host_namespaces: [u64; 6],
        tools: [Vec<Binding>; 3],
        sdk: Vec<Binding>,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Stage {
        Probe,
        Tool,
        Build,
        Execute,
    }

    impl Stage {
        fn name(self) -> &'static str {
            match self {
                Self::Probe => "probe",
                Self::Tool => "tool",
                Self::Build => "build",
                Self::Execute => "execute",
            }
        }
    }

    /// Toolchain and bootstrap dependencies are trusted system packages, not candidate inputs.
    pub fn system_file(path: &str, directory: bool) -> Result<PathBuf> {
        let path = fs::canonicalize(path).with_context(|| format!("Locate Linux prerequisite {path}"))?;
        ensure!(path.starts_with("/usr"), "The Linux prerequisite is outside /usr: {}", path.display());
        for ancestor in path.ancestors() {
            let metadata = fs::metadata(ancestor)?;
            ensure!(metadata.uid() == 0 && metadata.mode() & 0o022 == 0,
                "The Linux prerequisite or its parent is not root-owned and write-protected: {}", ancestor.display());
        }
        let metadata = fs::metadata(&path)?;
        ensure!(if directory { metadata.is_dir() } else { metadata.is_file() && metadata.mode() & 0o6000 == 0 },
            "Invalid Linux prerequisite: {}", path.display());
        Ok(path)
    }

    fn run_bounded(session: &mut Session, label: &str, command: &mut Command, file: Option<&Path>) -> Result<ProcessOutput> {
        let original = session.timeout;
        session.timeout = original.min(Duration::from_secs(30));
        let result = match file {
            Some(file) => session.run_to_file(label, command, file),
            None => session.run(label, command),
        };
        session.timeout = original;
        result
    }

    fn trusted_command(path: &Path) -> Command {
        let mut command = Command::new(path);
        command.env_clear().env("PATH", "/usr/bin:/bin").env("LC_ALL", "C").current_dir("/");
        command
    }

    pub fn pid_exited(pid: libc::pid_t) -> Result<()> {
        ensure!(pid > 1, "Invalid owned process ID");
        let descriptor = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0_u32) };
        if descriptor < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ESRCH) {
                return Ok(());
            }
            return Err(error).context("Check the owned PID namespace init");
        }
        // Poll only. Never signal a reused PID.
        let descriptor = unsafe { OwnedFd::from_raw_fd(descriptor as libc::c_int) };
        let mut poll = libc::pollfd { fd: descriptor.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        ensure!(unsafe { libc::poll(&mut poll, 1, 1000) } == 1 && poll.revents & libc::POLLIN != 0,
            "Could not verify that the owned PID namespace init exited");
        Ok(())
    }

    pub fn namespace_inodes() -> Result<[u64; 6]> {
        let mut inodes = [0; 6];
        for (inode, name) in inodes.iter_mut().zip(NAMESPACES) {
            *inode = fs::metadata(format!("/proc/self/ns/{name}"))?.ino();
        }
        Ok(inodes)
    }

    fn tool_bindings(session: &mut Session, label: &str, program: &str, guest: &str) -> Result<Vec<Binding>> {
        let program = system_file(program, false)?;
        let loader = system_file(LOADER, false)?;
        let output = run_bounded(session, label, trusted_command(&loader).arg("--list").arg(&program), None)?;
        ensure!(output.status == ProcessStatus::Success, "Cannot resolve the runtime libraries for {}: {}", program.display(), output.stderr.trim());
        let mut bindings = vec![Binding::new(program, guest), Binding::new(loader.clone(), LOADER)];
        for line in output.stdout.lines().map(str::trim) {
            if line.is_empty() || line.starts_with("linux-vdso.so.1 ") { continue; }
            if let Some((soname, rest)) = line.split_once(" => ") {
                let path = rest.split_ascii_whitespace().next().context("The runtime library path is absent")?;
                ensure!(path.starts_with("/lib/") || path.starts_with("/usr/lib/"), "The runtime library is outside the system toolchain: {path}");
                let library = system_file(path, false)?;
                if library == loader {
                    // A merged-/usr host prints the program interpreter as
                    // `/lib64/ld-linux-x86-64.so.2 => <canonical loader>`. The loader
                    // is already bound at its canonical path under LOADER.
                    ensure!(soname.starts_with('/'), "Unrecognized loader entry: {line}");
                    continue;
                }
                ensure!(!soname.is_empty() && soname.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b)) && soname != "." && soname != "..", "Invalid runtime library name: {soname}");
                bindings.push(Binding::new(library, format!("/libraries/{soname}")));
            } else {
                let path = line.split_ascii_whitespace().next().context("The loader entry is absent")?;
                ensure!(path.starts_with('/') && system_file(path, false)? == loader, "Unrecognized loader entry: {line}");
            }
        }
        Ok(bindings)
    }

    fn sdk_bindings() -> Result<Vec<Binding>> {
        // Only the trusted build stage can see these two package header trees.
        let mut bindings = vec![
            Binding::new(system_file("/usr/lib/llvm-19/lib/clang/19/include", true)?, "/sdk/clang"),
            Binding::new(system_file(MUSL_INCLUDE, true)?, "/sdk/musl"),
            Binding::new(system_file(LIBGCC, false)?, "/sdk/libgcc.a"),
        ];
        for name in ["crt1.o", "crti.o", "crtn.o", "libc.a"] {
            let source = system_file(&format!("{MUSL_LIB}/{name}"), false)?;
            bindings.push(Binding::new(source, format!("/sdk/{name}")));
        }
        Ok(bindings)
    }

    struct StageSpec<'a> {
        label: &'static str,
        stage: Stage,
        bindings: &'a [Binding],
        argv: &'a [&'a str],
        output_file: Option<&'a Path>,
        identity: Value,
    }

    impl Boundary {
        pub(in crate::native_candidate) fn prepare(session: &mut Session, options: &Options) -> Result<Self> {
            // Do not run a privileged Bubblewrap or bootstrap tool.
            ensure!(unsafe { libc::getuid() } != 0 && unsafe { libc::getuid() == libc::geteuid() && libc::getgid() == libc::getegid() }, "{HOST_REQUIREMENT}");
            ensure!(matches!(options.assembler.to_str(), Some("clang" | "clang-19" | CLANG)) &&
                    matches!(options.objdump.to_str(), Some("llvm-objdump" | "llvm-objdump-19" | OBJDUMP)),
                "Linux isolation accepts the system clang-19 and llvm-objdump-19 only");
            let bwrap = system_file(BWRAP, false)?;
            let gcc = system_file(GCC, false)?;
            let root = session.root.join("linux-stages");
            fs::DirBuilder::new().mode(0o700).create(&root)?;
            let gate = root.join("gate");
            let source = root.join("gate.c");
            fs::write(&source, GATE_SOURCE)?;
            fs::write(root.join("allowed-input"), b"compiler-lab synthetic allowed input\n")?;
            fs::write(root.join("private-input"), b"compiler-lab synthetic private input\n")?;
            let compiled = run_bounded(session, "linux-gate-build", trusted_command(&gcc)
                .args(["-static", "-O2", "-Wall", "-Wextra", "-Werror", "-o"])
                .arg(&gate).arg(&source), None)?;
            ensure!(compiled.status == ProcessStatus::Success, "Cannot build the trusted Linux policy gate: {}", compiled.stderr.trim());
            let host_namespaces = namespace_inodes()?;
            let mut boundary = Self {
                root, bwrap_sha256: file_digest(&bwrap)?, gate_sha256: file_digest(&gate)?, bwrap, gate, host_namespaces,
                tools: Default::default(), sdk: Vec::new(),
            };
            let probe = boundary.stage(
                session,
                StageSpec {
                    label: "linux-policy-probe",
                    stage: Stage::Probe,
                    bindings: &[],
                    argv: &[],
                    output_file: None,
                    identity: json!({}),
                },
            )?;
            ensure!(probe.status == ProcessStatus::Success, "The Linux boundary probe did not pass");
            boundary.tools = [
                tool_bindings(session, "linux-clang-dependencies", CLANG, ASSEMBLER)?,
                tool_bindings(session, "linux-objdump-dependencies", OBJDUMP, INSPECTOR)?,
                tool_bindings(session, "linux-linker-dependencies", LLD, LINKER)?,
            ];
            boundary.sdk = sdk_bindings()?;
            Ok(boundary)
        }

        fn stage(&self, session: &mut Session, spec: StageSpec<'_>) -> Result<ProcessOutput> {
            let StageSpec {
                label,
                stage,
                bindings,
                argv,
                output_file,
                identity,
            } = spec;
            let mut command = trusted_command(&self.bwrap);
            let info_path = self.root.join(format!("{label}-namespace.json"));
            let info_file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&info_path)?;
            let fd = info_file.as_raw_fd();
            command.arg("--info-fd").arg(fd.to_string());
            unsafe {
                command.pre_exec(move || {
                    // SAFETY: The child only changes its own umask before exec.
                    // The call uses no allocation or shared state.
                    libc::umask(0o077);
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 { return Err(io::Error::last_os_error()); }
                    Ok(())
                });
            }
            // Session owns the process group. Keep PID 1 in that group and bind its lifetime
            // to the monitor as well. The syscall filter denies changing process groups.
            command.args([
                "--unshare-user", "--unshare-pid", "--unshare-net", "--unshare-ipc", "--unshare-uts",
                "--disable-userns", "--as-pid-1", "--die-with-parent", "--cap-drop", "ALL",
                "--cap-add", "CAP_SYS_CHROOT", "--clearenv", "--chdir", "/",
                "--proc", "/proc", "--remount-ro", "/proc",
            ]);
            if stage == Stage::Build {
                command.args(["--size", SCRATCH_BYTES, "--tmpfs", "/jail/tmp"]);
            }
            let allowed = Binding::new(self.root.join("allowed-input"), "/policy-sentinel");
            let mut mounts = vec!["/".to_owned(), "/proc".to_owned(), "/gate".to_owned()];
            command.arg("--ro-bind").arg(&self.gate).arg("/gate");
            // Deduplicate shared tool dependencies. Conflicting sources are not allowed.
            let mut unique = BTreeMap::new();
            for binding in bindings.iter().chain([&allowed]) {
                if let Some(previous) = unique.insert(&binding.destination, &binding.source) {
                    ensure!(previous == &binding.source, "Conflicting Linux bindings for {}", binding.destination);
                }
            }
            for (destination, source) in &unique {
                let path = format!("/jail{destination}");
                command.arg("--ro-bind").arg(source).arg(&path);
                mounts.push(path);
            }
            if stage == Stage::Build { mounts.push("/jail/tmp".to_owned()); }
            let private = self.root.join("private-input");
            ensure!(fs::metadata(&private)?.is_file(), "The synthetic private control is absent");
            command.args(["--remount-ro", "/", "--", "/gate", stage.name()]).arg(private);
            command.args(self.host_namespaces.iter().map(u64::to_string));
            command.args(&mounts).arg("--").args(argv);
            let mut policy = json!({
                "schema": 1, "boundary": "Linux user, mount, PID, network, IPC and UTS namespaces plus chroot and seccomp",
                "target": TARGET, "kind": stage.name(), "status": "unverified", "expected_mounts": mounts,
                "optional_proc_masks": ["/proc/sys", "/proc/sysrq-trigger", "/proc/irq", "/proc/bus"],
                "read_only_bindings": unique, "host_namespace_inodes": self.host_namespaces,
                "gate_sha256": self.gate_sha256, "gate_source_sha256": digest(GATE_SOURCE), "bubblewrap_sha256": self.bwrap_sha256,
                "network": "isolated loopback only and no socket system calls", "identity": identity,
                "filesystem": "private empty root, no proc in tool or runner, no inherited descriptors other than captured stdio",
                "process_limits_are_not_isolation": true,
                "limits": {"wall_ms": session.timeout.as_millis().min(30_000) as u64,
                    "address_space_bytes_per_process": 1024_u64 * 1024 * 1024, "cpu_seconds_per_process": 60,
                    "process_creation": if stage == Stage::Build {"64 UID tasks, only simple clone flags"} else {"denied"},
                    "output_file_bytes": OUTPUT_BYTES, "capture_bytes_per_pipe": OUTPUT_LIMIT,
                    "scratch_bytes": if stage == Stage::Build {32 * 1024 * 1024} else {0},
                    "core_bytes": 0, "locked_memory_bytes": 0, "stack_bytes": 8 * 1024 * 1024, "open_files_per_process": 128},
            });
            let policy_path = format!("isolation-{label}.json");
            policy["policy_sha256"] = json!(digest(&serde_json::to_vec(&policy)?));
            session.write(&policy_path, &policy)?;
            let result = run_bounded(session, label, &mut command, output_file);
            drop(info_file);
            let ready = result.as_ref().is_ok_and(|output| output.stderr.lines().any(|line| line == READY));
            let cleanup = if ready {
                (|| -> Result<()> {
                    let info: Value = serde_json::from_slice(&read_limited(&info_path, 4096)?)?;
                    let pid = info["child-pid"].as_i64().context("The owned PID is absent")?;
                    let pid = libc::pid_t::try_from(pid)?;
                    policy["owned_init_host_pid"] = json!(pid);
                    pid_exited(pid)
                })()
            } else {
                Ok(())
            };
            policy["status"] = json!(if ready && cleanup.is_ok() {"verified"} else {"unavailable"});
            if ready {
                policy["cleanup"] = match &cleanup {
                    Ok(()) => json!("verified_init_exit"),
                    Err(error) => json!({"error": format!("{error:#}")}),
                };
            }
            session.write(&policy_path, &policy)?;
            cleanup.map_err(|error| stop("isolation_unavailable", format!("{error:#}")))?;
            let output = result.map_err(|error| stop("isolation_unavailable", format!("{error:#}")))?;
            if !ready {
                if output.status == ProcessStatus::StorageLimit {
                    classify(&output, "isolation_unavailable", label)?;
                }
                return Err(stop("isolation_unavailable", format!("Linux boundary checks failed for {label}: {}", super::super::exit_detail(&output))));
            }
            if output.exit_code == Some(125)
                && let Some(message) = output.stderr.lines().find(|line| line.starts_with("Linux stage cannot start: "))
            {
                return Err(stop("toolchain_unavailable", message));
            }
            Ok(output)
        }

        pub(in crate::native_candidate) fn assemble(&self, session: &mut Session, report: &mut Value) -> Result<(ProcessOutput, Vec<String>, Vec<u8>)> {
            let version = self.stage(
                session,
                StageSpec {
                    label: "compiler-identity",
                    stage: Stage::Tool,
                    bindings: &self.tools[0],
                    argv: &[ASSEMBLER, "--version"],
                    output_file: None,
                    identity: json!({}),
                },
            )?;
            classify(&version, "toolchain_unavailable", "the compiler identity probe")?;
            report["tools"] = json!({"assembler": CLANG, "version": version.stdout,
                "executable_sha256": file_digest(&self.tools[0][0].source)?,
                "compiler_lab_executable_sha256": file_digest(&std::env::current_exe()?)?});
            let started = Instant::now();
            let argv = [ASSEMBLER, "-cc1as", "-triple", TARGET, "-filetype", "obj", "/work/candidate.s", "-o", "-"];
            let source = session.root.join("candidate.s");
            let mut bindings = self.tools[0].clone();
            bindings.push(Binding::new(&source, "/work/candidate.s"));
            let object = session.root.join("candidate.o");
            let output = self.stage(
                session,
                StageSpec {
                    label: "assembly",
                    stage: Stage::Tool,
                    bindings: &bindings,
                    argv: &argv,
                    output_file: Some(&object),
                    identity: json!({"assembly_sha256": report["assembly_sha256"]}),
                },
            )?;
            report["timings_ms"]["assembly"] = json!(started.elapsed().as_secs_f64() * 1000.0);
            classify(&output, "malformed_assembly", "the assembler")?;
            let object = read_limited(&object, OUTPUT_BYTES)?;
            report["object_sha256"] = json!(digest(&object));
            Ok((version, argv[1..].iter().map(|arg| (*arg).to_owned()).collect(), object))
        }

        pub(in crate::native_candidate) fn inspect(&self, session: &mut Session, report: &mut Value, object: &[u8]) -> Result<()> {
            let version = self.stage(
                session,
                StageSpec {
                    label: "inspection-tool-identity",
                    stage: Stage::Tool,
                    bindings: &self.tools[1],
                    argv: &[INSPECTOR, "--version"],
                    output_file: None,
                    identity: json!({}),
                },
            )?;
            classify(&version, "inspection_unavailable", "the inspection tool identity probe")?;
            report["tools"]["inspection"] = json!({"path": OBJDUMP, "version": version.stdout,
                "sha256": file_digest(&self.tools[1][0].source)?});
            // Use the same byte snapshot as the in-process ELF admission check.
            let snapshot = self.root.join("admitted.o");
            fs::write(&snapshot, object)?;
            let mut bindings = self.tools[1].clone();
            bindings.push(Binding::new(snapshot, "/work/admitted.o"));
            let output = self.stage(
                session,
                StageSpec {
                    label: "assembly-inspection",
                    stage: Stage::Tool,
                    bindings: &bindings,
                    argv: &[INSPECTOR, "--disassemble", "--reloc", "--section-headers", "--syms", "/work/admitted.o"],
                    output_file: None,
                    identity: json!({"object_sha256": digest(object)}),
                },
            )?;
            classify(&output, "inspection_unavailable", "the inspection tool")?;
            fs::write(session.root.join("assembly-inspection.txt"), output.stdout)?;
            Ok(())
        }

        pub(in crate::native_candidate) fn execute(&self, session: &mut Session, report: &mut Value, bytes: &[u8]) -> Result<ProcessOutput> {
            let started = Instant::now();
            let mut bindings = self.tools[0].clone();
            bindings.extend(self.tools[2].iter().cloned());
            bindings.extend(self.sdk.iter().cloned());
            for file in ["runner.c", "abi.S"] {
                bindings.push(Binding::new(session.root.join(file), format!("/work/{file}")));
            }
            let output_file = session.root.join("runner");
            let identity = json!({"object_sha256": report["object_sha256"], "text_sha256": digest(bytes),
                "runner_source_sha256": file_digest(&session.root.join("runner.c"))?,
                "abi_source_sha256": file_digest(&session.root.join("abi.S"))?});
            // The tool boundary has no /proc. Without -no-canonical-prefixes the
            // driver cannot read /proc/self/exe and loses its own cc1 path.
            let output = self.stage(
                session,
                StageSpec {
                    label: "runner-build",
                    stage: Stage::Build,
                    bindings: &bindings,
                    argv: &[
                        ASSEMBLER, "--no-default-config", "-target", RUNNER_TARGET, "-fintegrated-as",
                        "-nostdinc", "-isystem", "/sdk/clang", "-isystem", "/sdk/musl", "-O2", "-fno-omit-frame-pointer",
                        "-fno-stack-protector", "-fno-pie", "-static", "-no-pie", "-nostdlib",
                        "-no-canonical-prefixes",
                        LINKER_ARG,
                        "-Wl,--threads=1,-z,noexecstack", "/sdk/crt1.o", "/sdk/crti.o", "/work/runner.c", "/work/abi.S",
                        "/sdk/libc.a", "/sdk/libgcc.a", "/sdk/crtn.o", "-o", "/tmp/runner",
                    ],
                    output_file: Some(&output_file),
                    identity: identity.clone(),
                },
            )?;
            classify(&output, "toolchain_unavailable", "the runner build")?;
            let runner = read_limited(&output_file, OUTPUT_BYTES)?;
            ensure!(!runner.is_empty(), "The built runner is empty");
            fs::set_permissions(&output_file, fs::Permissions::from_mode(0o500))?;
            let mut identity = identity;
            identity["runner_sha256"] = json!(digest(&runner));
            report["timings_ms"]["isolation_setup"] = json!(report["timings_ms"]["isolation_setup"].as_f64().unwrap_or(0.0) + started.elapsed().as_secs_f64() * 1000.0);
            self.stage(
                session,
                StageSpec {
                    label: "execution",
                    stage: Stage::Execute,
                    bindings: &[Binding::new(output_file, "/runner")],
                    argv: &["/runner"],
                    output_file: None,
                    identity,
                },
            )
        }
    }
}
