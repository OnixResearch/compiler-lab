//! Optional native Linux comparisons with an explicit static relibc sysroot.

use super::{CommonOptions, Outcome, Session, find_tool};
use crate::case::{MAX_STEPS, generate};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const PINS: &[u8] = include_bytes!("relibc/pins.json");
const LIBC: &[u8] = include_bytes!("relibc/libc.c");
const CONTROL: &[u8] = include_bytes!("relibc/false-expectation.c");
const CONTROL_NAME: &str = "false-expectation";
const CONTROL_DIAGNOSTIC: &str = "compiler-lab relibc false-expectation: strlen=6 expected=7\n";
const LIBC_OUTPUT: &str = "allocation=2016\nmemmove=abcdefghgh\nstrings=alpha:beta\nconversion=-12345,255,overflow\nsorting=min,-7,-7,0,42,max\nformatted=item:-17:002a,37,255,word,record 73\n";
const MANIFEST: &str = "share/compiler-lab/relibc.json";
const STATIC_FILES: [&str; 4] = ["lib/libc.a", "lib/crt0.o", "lib/crti.o", "lib/crtn.o"];
const REQUIRED_HEADERS: [&str; 7] = [
    "include/stdio.h",
    "include/stdlib.h",
    "include/string.h",
    "include/errno.h",
    "include/limits.h",
    "include/stdint.h",
    "include/inttypes.h",
];
const MAX_MANIFEST: u64 = 4 * 1024 * 1024;
const MAX_ARTIFACT: u64 = 1024 * 1024 * 1024;
const MAX_FILES: usize = 8192;

#[derive(clap::Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Select the authenticated native Linux relibc sysroot.
    #[arg(long)]
    pub sysroot: PathBuf,
    #[arg(long, default_value = "cc")]
    pub c_compiler: String,
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    #[arg(long, default_value_t = 32, value_parser = clap::value_parser!(u32).range(1..=100000))]
    pub cases: u32,
    #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u32).range(3..=256))]
    pub size: u32,
}

#[derive(Deserialize)]
struct Pins {
    schema: u32,
    source_revision: String,
    source_sha256: String,
    allocator_revision: String,
    allocator_sha256: String,
    runtime_channel: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Identity {
    schema: u32,
    target: String,
    source_revision: String,
    source_sha256: String,
    allocator_revision: String,
    allocator_sha256: String,
    runtime_channel: String,
    math_backend: String,
    files: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
struct Artifact {
    path: PathBuf,
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct Sysroot {
    root: PathBuf,
    manifest: Artifact,
    identity: Identity,
    artifacts: BTreeMap<String, Artifact>,
}

#[derive(Serialize)]
struct Compiler {
    artifact: Artifact,
    version: ProcessOutput,
}

#[derive(Debug, Serialize)]
struct ElfEvidence {
    architecture: &'static str,
    machine: u16,
    elf_type: u16,
    entry: u64,
    program_headers: u16,
    interpreter: bool,
    dynamic_segment: bool,
}

#[derive(Serialize)]
struct Build {
    name: String,
    libc: &'static str,
    optimization: u8,
    source: Artifact,
    expected: String,
    compilation: Option<ProcessOutput>,
    compilation_outcome: Outcome,
    dependency_file: Option<Artifact>,
    headers: Vec<PathBuf>,
    header_outcome: Outcome,
    binary: Option<Artifact>,
    static_elf: Option<ElfEvidence>,
    static_elf_outcome: Outcome,
    link_map: Option<Artifact>,
    link_map_outcome: Outcome,
    execution: Option<ProcessOutput>,
    execution_outcome: Outcome,
    comparison_outcome: Outcome,
    outcome: Outcome,
    detail: String,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    detail: String,
    target: Option<&'static str>,
    scope: &'static str,
    trust: &'static str,
    non_claims: [&'static str; 4],
    compiler: Option<Compiler>,
    sysroot_before: Option<Sysroot>,
    sysroot_after: Option<Sysroot>,
    sysroot_unchanged: bool,
    identity_outcome: Outcome,
    identity_detail: String,
    negative_control: &'static str,
    builds: Vec<Build>,
}

#[derive(Debug)]
struct Rejected(String);

impl std::fmt::Display for Rejected {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.0)
    }
}
impl std::error::Error for Rejected {}

fn admit(condition: bool, message: impl Into<String>) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Rejected(message.into()).into())
    }
}

fn error_outcome(error: &anyhow::Error) -> Outcome {
    if error.downcast_ref::<Rejected>().is_some() {
        Outcome::Fail
    } else {
        Outcome::from_error(error)
    }
}

fn native_target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-gnu"),
        _ => None,
    }
}

pub fn run(options: Options) -> Result<bool> {
    let target = native_target();
    // Unsupported hosts must not resolve a lifecycle checker or inspect the sysroot.
    let mut common = options.common.clone();
    if target.is_none() {
        common.check_lifecycle = false;
    }
    let mut session = common.session()?;
    session.write("request.json", &options)?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Unverified,
        detail: String::new(),
        target,
        scope: "Concrete native Linux integer and libc comparisons at O0 and O2.",
        trust: "The identity records declared build inputs and exact artifacts. It is not independent build attestation.",
        non_claims: [
            "No universal libc correctness claim.",
            "No complete POSIX coverage.",
            "No Redox execution.",
            "No proof acceptance or compiler correctness proof.",
        ],
        compiler: None,
        sysroot_before: None,
        sysroot_after: None,
        sysroot_unchanged: false,
        identity_outcome: Outcome::Unverified,
        identity_detail: String::new(),
        negative_control: CONTROL_NAME,
        builds: Vec::new(),
    };
    let Some(target) = target else {
        report.outcome = Outcome::Unsupported;
        report.detail = "This command needs native x86_64 or AArch64 Linux.".into();
        return session.finish(&report, false);
    };
    match execute(&options, target, &mut session, &mut report) {
        Ok(outcome) => report.outcome = outcome,
        Err(error) => {
            report.outcome = error_outcome(&error);
            report.detail = format!("{error:#}");
        }
    }
    // Repeat identity and complete file-set admission even after a command failure.
    if let Some(before) = &report.sysroot_before {
        let checked = verify_sysroot(&options.sysroot, target, &session, "identity-after.json");
        match checked {
            Ok(after) => {
                report.sysroot_unchanged = before == &after;
                report.sysroot_after = Some(after);
                report.identity_outcome = if report.sysroot_unchanged {
                    Outcome::Pass
                } else {
                    Outcome::Fail
                };
                if !report.sysroot_unchanged {
                    report.identity_detail = "The sysroot identity or an artifact changed.".into();
                    if !matches!(report.outcome, Outcome::Timeout | Outcome::StorageLimit) {
                        report.outcome = Outcome::Fail;
                    }
                }
            }
            Err(error) => {
                report.identity_outcome = error_outcome(&error);
                report.identity_detail = format!("{error:#}");
                if !matches!(report.outcome, Outcome::Timeout | Outcome::StorageLimit) {
                    report.outcome = report.identity_outcome;
                }
            }
        }
    }
    session.finish(
        &report,
        report.outcome == Outcome::Pass && report.sysroot_unchanged,
    )
}

fn execute(
    options: &Options,
    target: &str,
    session: &mut Session,
    report: &mut Report,
) -> Result<Outcome> {
    admit(
        (1..=100000).contains(&options.cases),
        "The case count must be 1 through 100000.",
    )?;
    admit(
        (3..=MAX_STEPS as u32).contains(&options.size),
        "The case size must be 3 through 256.",
    )?;
    write_bytes(session, "pins.json", PINS)?;
    match verify_sysroot(&options.sysroot, target, session, "identity-before.json") {
        Ok(sysroot) => report.sysroot_before = Some(sysroot),
        Err(error) => {
            report.identity_outcome = error_outcome(&error);
            report.identity_detail = format!("{error:#}");
            return Err(error);
        }
    }
    report.identity_outcome = Outcome::Pass;
    let compiler = find_tool(&options.c_compiler)?.canonicalize()?;
    let compiler_artifact = artifact(&compiler)?;
    let version = session.run(
        "c-compiler-version",
        compiler_command(&compiler).arg("--version"),
    )?;
    let version_outcome = Outcome::from_process(&version);
    report.compiler = Some(Compiler {
        artifact: compiler_artifact,
        version,
    });
    if version_outcome != Outcome::Pass {
        return Ok(version_outcome);
    }
    let root = report
        .sysroot_before
        .as_ref()
        .context("The sysroot identity is absent.")?
        .root
        .clone();
    let libc_source = write_bytes(session, "source/libc.c", LIBC)?;
    let control_source = write_bytes(session, "source/false-expectation.c", CONTROL)?;
    // The control receives the same compilation and execution admission as real cases.
    for (name, source, expected, control) in [
        (CONTROL_NAME, &control_source, CONTROL_DIAGNOSTIC, true),
        ("libc", &libc_source, LIBC_OUTPUT, false),
    ] {
        let outcome = compare_source(
            session, report, &compiler, &root, target, name, source, expected, control,
        )?;
        if outcome != Outcome::Pass {
            return Ok(outcome);
        }
    }
    for index in 0..options.cases {
        let case = generate(
            options.seed.wrapping_add(u64::from(index)),
            options.size as usize,
        );
        case.validate()?;
        let name = format!("integer-{index:06}");
        session.write(&format!("cases/{name}.json"), &case)?;
        let source = write_bytes(session, &format!("source/{name}.c"), case.to_c().as_bytes())?;
        let values = case.expected();
        let mut expected = String::with_capacity(values.len() * 21);
        for value in &values {
            writeln!(expected, "{value}").expect("A string write cannot fail");
        }
        session.write(&format!("cases/{name}-expected.json"), &values)?;
        let outcome = compare_source(
            session, report, &compiler, &root, target, &name, &source, &expected, false,
        )?;
        if outcome != Outcome::Pass {
            return Ok(outcome);
        }
    }
    admit(
        artifact(&compiler)?.sha256
            == report
                .compiler
                .as_ref()
                .context("The compiler identity is absent.")?
                .artifact
                .sha256,
        "The C compiler artifact changed.",
    )?;
    let expected_builds = (u64::from(options.cases) + 2) * 4;
    Ok(
        if report.builds.len() as u64 == expected_builds
            && report
                .builds
                .iter()
                .all(|build| build.outcome == Outcome::Pass)
        {
            Outcome::Pass
        } else {
            Outcome::Fail
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn compare_source(
    session: &mut Session,
    report: &mut Report,
    compiler: &Path,
    root: &Path,
    target: &str,
    name: &str,
    source: &Artifact,
    expected: &str,
    control: bool,
) -> Result<Outcome> {
    for optimization in [0, 2] {
        for relibc in [false, true] {
            report.builds.push(Build {
                name: name.into(),
                libc: if relibc { "relibc" } else { "host" },
                optimization,
                source: source.clone(),
                expected: expected.into(),
                compilation: None,
                compilation_outcome: Outcome::Unverified,
                dependency_file: None,
                headers: Vec::new(),
                header_outcome: Outcome::Unverified,
                binary: None,
                static_elf: None,
                static_elf_outcome: Outcome::Unverified,
                link_map: None,
                link_map_outcome: Outcome::Unverified,
                execution: None,
                execution_outcome: Outcome::Unverified,
                comparison_outcome: Outcome::Unverified,
                outcome: Outcome::Unverified,
                detail: String::new(),
            });
            let build = report
                .builds
                .last_mut()
                .context("The build record is absent.")?;
            match build_source(session, compiler, root, target, build, relibc, control) {
                Ok(outcome) => build.outcome = outcome,
                Err(error) => {
                    build.outcome = error_outcome(&error);
                    build.detail = format!("{error:#}");
                }
            }
            if matches!(
                build.outcome,
                Outcome::Timeout
                    | Outcome::StorageLimit
                    | Outcome::Unavailable
                    | Outcome::HarnessError
            ) {
                return Ok(build.outcome);
            }
        }
    }
    Ok(Outcome::Pass)
}

fn compiler_command(compiler: &Path) -> Command {
    let mut command = Command::new(compiler);
    for name in [
        "CPATH",
        "C_INCLUDE_PATH",
        "CPLUS_INCLUDE_PATH",
        "OBJC_INCLUDE_PATH",
        "LIBRARY_PATH",
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "GCC_EXEC_PREFIX",
        "COMPILER_PATH",
    ] {
        command.env_remove(name);
    }
    command.env("LC_ALL", "C").env("LANG", "C");
    command
}

fn build_source(
    session: &mut Session,
    compiler: &Path,
    root: &Path,
    target: &str,
    build: &mut Build,
    relibc: bool,
    control: bool,
) -> Result<Outcome> {
    let label = format!("{}-{}-O{}", build.name, build.libc, build.optimization);
    let directory = session.root.join("builds").join(&label);
    fs::create_dir_all(&directory)?;
    let binary = directory.join("program");
    let map = directory.join("program.map");
    let dependency = directory.join("program.d");
    let mut command = compiler_command(compiler);
    command
        .current_dir(&directory)
        .args(["-std=c11", "-fno-builtin"])
        .arg(format!("-O{}", build.optimization))
        .arg(&build.source.path)
        .arg("-o")
        .arg(&binary);
    if relibc {
        command
            .args([
                "-nostdinc",
                "-nostdlib",
                "-static",
                "-no-pie",
                "-fno-pie",
                "-fno-stack-protector",
            ])
            .arg("-isystem")
            .arg(root.join("include"))
            .args(["-MD", "-MT", "relibc", "-MF"])
            .arg(&dependency)
            .arg(root.join("lib/crt0.o"))
            .arg(root.join("lib/crti.o"))
            .arg(root.join("lib/libc.a"))
            .arg(root.join("lib/crtn.o"))
            .args(["-Xlinker", "-Map", "-Xlinker"])
            .arg(&map);
    }
    let compiled = match session.run(&format!("compile-{label}"), &mut command) {
        Ok(output) => output,
        Err(error) => {
            build.compilation_outcome = error_outcome(&error);
            return Err(error);
        }
    };
    build.compilation_outcome = Outcome::from_process(&compiled);
    build.compilation = Some(compiled);
    // Preserve compiler products even when the compiler rejects a source.
    if map.is_file() {
        build.link_map = Some(artifact(&map)?);
    }
    if dependency.is_file() {
        build.dependency_file = Some(artifact(&dependency)?);
    }
    if binary.is_file() {
        build.binary = Some(artifact(&binary)?);
    }
    if build.compilation_outcome != Outcome::Pass {
        return Ok(build.compilation_outcome);
    }
    admit(
        build.binary.is_some(),
        "The compiler did not create a binary.",
    )?;
    if relibc {
        admit(
            build.dependency_file.is_some(),
            "The compiler did not retain header dependencies.",
        )?;
        admit(
            build.link_map.is_some(),
            "The compiler did not retain a link map.",
        )?;
        let dependency_text = String::from_utf8(read_bounded(&dependency, MAX_MANIFEST)?)?;
        match verify_dependencies(&dependency_text, &build.source.path, root) {
            Ok(headers) => {
                build.headers = headers;
                build.header_outcome = Outcome::Pass;
            }
            Err(error) => {
                build.header_outcome = error_outcome(&error);
                return Err(error);
            }
        }
        let mut file = File::open(&binary)?;
        match inspect_elf_reader(
            &mut file,
            build
                .binary
                .as_ref()
                .context("The binary identity is absent.")?
                .bytes,
            target,
        ) {
            Ok(elf) => {
                build.static_elf = Some(elf);
                build.static_elf_outcome = Outcome::Pass;
            }
            Err(error) => {
                build.static_elf_outcome = error_outcome(&error);
                return Err(error);
            }
        }
        let map_text = String::from_utf8(read_bounded(&map, 64 * 1024 * 1024)?)?;
        match verify_link_map(&map_text, &root.join("lib/libc.a")) {
            Ok(()) => build.link_map_outcome = Outcome::Pass,
            Err(error) => {
                build.link_map_outcome = error_outcome(&error);
                return Err(error);
            }
        }
    }
    let mut command = Command::new(&binary);
    command
        .current_dir(&directory)
        .env_remove("LD_PRELOAD")
        .env_remove("LD_LIBRARY_PATH")
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("TMPDIR", &directory);
    let execution = match session.run(&format!("execute-{label}"), &mut command) {
        Ok(output) => output,
        Err(error) => {
            build.execution_outcome = error_outcome(&error);
            return Err(error);
        }
    };
    build.execution_outcome = Outcome::from_process(&execution);
    let accepted = accept_execution(&execution, &build.expected, control);
    build.execution = Some(execution);
    build.comparison_outcome = if accepted {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    if matches!(
        build.execution_outcome,
        Outcome::Timeout | Outcome::StorageLimit
    ) {
        build.comparison_outcome = Outcome::Unverified;
        return Ok(build.execution_outcome);
    }
    if !control && build.execution_outcome != Outcome::Pass {
        build.comparison_outcome = Outcome::Unverified;
        build.detail = "The program execution failed before the output comparison.".into();
        return Ok(build.execution_outcome);
    }
    if !accepted {
        build.detail = if control {
            "The named control did not reach its exact rejection status and diagnostic."
        } else if build.execution_outcome != Outcome::Pass {
            "The program execution failed."
        } else {
            "The concrete output differs from the explicit expectation."
        }
        .into();
    }
    session.check_storage()?;
    Ok(build.comparison_outcome)
}

fn accept_execution(output: &ProcessOutput, expected: &str, control: bool) -> bool {
    if control {
        output.status == ProcessStatus::Failure
            && output.exit_code == Some(86)
            && output.stdout.is_empty()
            && output.stderr == CONTROL_DIAGNOSTIC
            && expected == CONTROL_DIAGNOSTIC
    } else {
        output.status == ProcessStatus::Success
            && output.exit_code == Some(0)
            && output.stdout == expected
            && output.stderr.is_empty()
    }
}

fn verify_sysroot(path: &Path, target: &str, session: &Session, evidence: &str) -> Result<Sysroot> {
    session.check_storage()?;
    let root = path
        .canonicalize()
        .context("Resolve the explicit relibc sysroot.")?;
    admit(root.is_dir(), "The sysroot is not a directory.")?;
    let manifest_path = contained_file(&root, MANIFEST)?;
    let bytes = read_bounded(&manifest_path, MAX_MANIFEST)?;
    write_bytes(session, evidence, &bytes)?;
    let identity: Identity = serde_json::from_slice(&bytes)
        .map_err(|error| Rejected(format!("The sysroot manifest is invalid: {error}")))?;
    let pins: Pins = serde_json::from_slice(PINS)?;
    validate_identity(&identity, &pins, target)?;
    let mut installed = BTreeSet::new();
    let mut entries = 0;
    inventory(&root, &root.join("include"), &mut installed, &mut entries)?;
    for name in STATIC_FILES {
        installed.insert(name.into());
    }
    let declared: BTreeSet<_> = identity.files.keys().cloned().collect();
    admit(
        installed == declared,
        "The manifest file map differs from the installed headers and static artifacts.",
    )?;
    let mut artifacts = BTreeMap::new();
    for (name, expected) in &identity.files {
        let item = artifact(&contained_file(&root, name)?)?;
        admit(
            item.sha256 == *expected,
            format!("The artifact SHA-256 differs: {name}"),
        )?;
        artifacts.insert(name.clone(), item);
    }
    session.check_storage()?;
    Ok(Sysroot {
        root,
        manifest: Artifact {
            path: manifest_path,
            bytes: bytes.len() as u64,
            sha256: digest(&bytes),
        },
        identity,
        artifacts,
    })
}

fn validate_identity(identity: &Identity, pins: &Pins, target: &str) -> Result<()> {
    admit(
        pins.schema == 1 && identity.schema == 1,
        "The identity schema is unsupported.",
    )?;
    admit(
        identity.target == target,
        "The sysroot target differs from the native Linux target.",
    )?;
    admit(
        identity.source_revision == pins.source_revision
            && identity.source_sha256 == pins.source_sha256
            && identity.allocator_revision == pins.allocator_revision
            && identity.allocator_sha256 == pins.allocator_sha256
            && identity.runtime_channel == pins.runtime_channel
            && identity.math_backend == "rust-libm",
        "The sysroot identities differ from the pinned build inputs.",
    )?;
    admit(
        !identity.files.is_empty() && identity.files.len() <= MAX_FILES,
        "The manifest file count is invalid.",
    )?;
    for (name, hash) in &identity.files {
        safe_name(name)?;
        admit(
            (name.starts_with("include/") || STATIC_FILES.contains(&name.as_str()))
                && hash.len() == 64
                && hash
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            format!("The manifest artifact entry is invalid: {name}"),
        )?;
    }
    for name in STATIC_FILES.into_iter().chain(REQUIRED_HEADERS) {
        admit(
            identity.files.contains_key(name),
            format!("The manifest omits an artifact: {name}"),
        )?;
    }
    Ok(())
}

fn safe_name(name: &str) -> Result<()> {
    admit(
        !name.is_empty()
            && !name.contains('\\')
            && !name.contains('\0')
            && !name
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
            && Path::new(name)
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "A manifest path is not a safe relative path.",
    )
}

fn contained_file(root: &Path, name: &str) -> Result<PathBuf> {
    safe_name(name)?;
    let mut path = root.to_owned();
    let mut parts = Path::new(name).components().peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let metadata = fs::symlink_metadata(&path)?;
        admit(
            !metadata.file_type().is_symlink(),
            "A sysroot artifact path contains a symbolic link.",
        )?;
        admit(
            if parts.peek().is_some() {
                metadata.is_dir()
            } else {
                metadata.is_file()
            },
            "A sysroot artifact path has an invalid file type.",
        )?;
    }
    Ok(path)
}

fn inventory(
    root: &Path,
    directory: &Path,
    files: &mut BTreeSet<String>,
    entries: &mut usize,
) -> Result<()> {
    let metadata = fs::symlink_metadata(directory)?;
    admit(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "The header tree contains an invalid directory.",
    )?;
    // A depth limit prevents an untrusted directory tree from exhausting the stack.
    admit(
        directory.strip_prefix(root)?.components().count() <= 32,
        "The header tree exceeds the directory depth limit.",
    )?;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        *entries += 1;
        admit(
            *entries <= MAX_FILES * 2 && files.len() < MAX_FILES,
            "The header tree exceeds the entry limit.",
        )?;
        let kind = entry.file_type()?;
        admit(
            !kind.is_symlink(),
            "The header tree contains a symbolic link.",
        )?;
        if kind.is_dir() {
            inventory(root, &entry.path(), files, entries)?;
        } else {
            admit(kind.is_file(), "The header tree contains a special file.")?;
            let path = entry.path();
            let name = path
                .strip_prefix(root)?
                .to_str()
                .context("A header path is not UTF-8.")?
                .to_owned();
            safe_name(&name)?;
            files.insert(name);
        }
    }
    Ok(())
}

fn verify_dependencies(text: &str, source: &Path, root: &Path) -> Result<Vec<PathBuf>> {
    let tokens = dependency_tokens(text)?;
    let mut headers = BTreeSet::new();
    let mut source_seen = false;
    for token in tokens {
        let path = PathBuf::from(token);
        admit(path.is_absolute(), "A compiler dependency is not absolute.")?;
        if path == source {
            source_seen = true;
            continue;
        }
        let relative = path.strip_prefix(root).map_err(|_| {
            Rejected(format!(
                "A compiler header is outside the authenticated sysroot: {}",
                path.display()
            ))
        })?;
        let name = relative
            .to_str()
            .context("A compiler header path is not UTF-8.")?;
        admit(
            name.starts_with("include/"),
            "A compiler dependency is not a sysroot header.",
        )?;
        contained_file(root, name)?;
        headers.insert(path);
    }
    admit(
        source_seen && !headers.is_empty(),
        "The compiler dependency list omits the source or all headers.",
    )?;
    Ok(headers.into_iter().collect())
}

fn dependency_tokens(text: &str) -> Result<Vec<String>> {
    let text = text
        .strip_prefix("relibc:")
        .ok_or_else(|| Rejected("The dependency target is invalid.".into()))?;
    let mut chars = text.chars().peekable();
    let mut token = String::new();
    let mut result = Vec::new();
    while let Some(character) = chars.next() {
        match character {
            '\\' => {
                let next = chars
                    .next()
                    .ok_or_else(|| Rejected("The dependency escape is incomplete.".into()))?;
                if next == '\n' {
                    continue;
                }
                if next == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                    continue;
                }
                token.push(next);
            }
            '$' => {
                admit(
                    chars.next() == Some('$'),
                    "A dependency contains an unsupported Make variable.",
                )?;
                token.push('$');
            }
            '#' | ':' | '\0' => {
                return Err(Rejected("The dependency syntax is invalid.".into()).into());
            }
            character if character.is_whitespace() => {
                if !token.is_empty() {
                    result.push(std::mem::take(&mut token));
                }
            }
            character => token.push(character),
        }
    }
    if !token.is_empty() {
        result.push(token);
    }
    admit(!result.is_empty(), "The dependency list is empty.")?;
    Ok(result)
}

fn verify_link_map(text: &str, archive: &Path) -> Result<()> {
    let archive = archive.to_str().context("The archive path is not UTF-8.")?;
    let selected = text.lines().any(|line| {
        let line = line.trim_start();
        let line = line.strip_prefix("LOAD ").unwrap_or(line).trim_start();
        line.strip_prefix(archive).is_some_and(|rest| {
            rest.is_empty() || rest.starts_with('(') || rest.starts_with(char::is_whitespace)
        })
    });
    admit(
        selected,
        "The link map does not identify the selected relibc archive.",
    )?;
    for line in text.lines() {
        if let Some(loaded) = line.trim().strip_prefix("LOAD ") {
            let loaded = loaded.trim();
            if Path::new(loaded)
                .file_name()
                .is_some_and(|name| name == "libc.a" || name == "libc.so" || name == "libc.so.6")
            {
                admit(
                    loaded == archive,
                    "The link map identifies another C library.",
                )?;
            }
        }
    }
    Ok(())
}

fn inspect_elf_reader(
    reader: &mut (impl Read + Seek),
    file_len: u64,
    target: &str,
) -> Result<ElfEvidence> {
    admit(file_len >= 64, "The candidate is not an ELF image.")?;
    let mut bytes = [0u8; 64];
    reader.read_exact(&mut bytes)?;
    admit(
        &bytes[..4] == b"\x7fELF",
        "The candidate is not an ELF image.",
    )?;
    admit(
        bytes[4] == 2 && bytes[5] == 1 && bytes[6] == 1,
        "The candidate is not a little-endian ELF64 image.",
    )?;
    let u16_at = |offset| u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
    let u32_at = |offset| {
        u32::from_le_bytes(
            bytes[offset..offset + 4]
                .try_into()
                .expect("fixed ELF field"),
        )
    };
    let u64_at = |offset| {
        u64::from_le_bytes(
            bytes[offset..offset + 8]
                .try_into()
                .expect("fixed ELF field"),
        )
    };
    let machine = u16_at(18);
    let (architecture, expected_machine) = match target {
        "x86_64-unknown-linux-gnu" => ("x86_64", 62),
        "aarch64-unknown-linux-gnu" => ("aarch64", 183),
        _ => return Err(Rejected("The ELF target is unsupported.".into()).into()),
    };
    admit(
        machine == expected_machine,
        "The ELF architecture differs from the native target.",
    )?;
    admit(
        u16_at(16) == 2 && u32_at(20) == 1 && u16_at(52) == 64,
        "The candidate is not a static ELF executable.",
    )?;
    let offset = u64_at(32);
    let size = u16_at(54);
    let count = u16_at(56);
    admit(
        size == 56 && count > 0 && count < 65535,
        "The ELF program-header table is invalid.",
    )?;
    let end = offset
        .checked_add(u64::from(size) * u64::from(count))
        .context("The ELF program-header range overflows.")?;
    admit(
        offset >= 64 && end <= file_len,
        "The ELF program-header table is truncated.",
    )?;
    let entry = u64_at(24);
    let mut executable_entry = false;
    reader.seek(SeekFrom::Start(offset))?;
    let mut bytes = [0u8; 56];
    for _ in 0..count {
        reader.read_exact(&mut bytes)?;
        let u32_at = |offset| {
            u32::from_le_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .expect("fixed ELF field"),
            )
        };
        let u64_at = |offset| {
            u64::from_le_bytes(
                bytes[offset..offset + 8]
                    .try_into()
                    .expect("fixed ELF field"),
            )
        };
        let kind = u32_at(0);
        admit(
            kind != 3,
            "The relibc executable contains an ELF interpreter.",
        )?;
        admit(
            kind != 2,
            "The relibc executable contains a dynamic segment or dependencies.",
        )?;
        let file_offset = u64_at(8);
        let file_size = u64_at(32);
        admit(
            file_offset
                .checked_add(file_size)
                .is_some_and(|end| end <= file_len),
            "An ELF segment exceeds the binary.",
        )?;
        if kind == 1 {
            let virtual_address = u64_at(16);
            let memory_size = u64_at(40);
            admit(memory_size >= file_size, "An ELF load segment is invalid.")?;
            if u32_at(4) & 1 != 0
                && entry >= virtual_address
                && virtual_address
                    .checked_add(file_size)
                    .is_some_and(|end| entry < end)
            {
                executable_entry = true;
            }
        }
    }
    admit(
        executable_entry,
        "The ELF entry is outside executable file-backed memory.",
    )?;
    Ok(ElfEvidence {
        architecture,
        machine,
        elf_type: 2,
        entry,
        program_headers: count,
        interpreter: false,
        dynamic_segment: false,
    })
}

#[cfg(test)]
fn inspect_elf(bytes: &[u8], target: &str) -> Result<ElfEvidence> {
    inspect_elf_reader(&mut std::io::Cursor::new(bytes), bytes.len() as u64, target)
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = File::open(path)?;
    let length = file.metadata()?.len();
    admit(length <= limit, "An input artifact exceeds its byte limit.")?;
    let capacity =
        usize::try_from(length).context("The artifact size exceeds the address space.")?;
    let mut bytes = Vec::with_capacity(capacity);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    admit(
        bytes.len() as u64 <= limit,
        "An input artifact exceeds its byte limit.",
    )?;
    Ok(bytes)
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn artifact(path: &Path) -> Result<Artifact> {
    let metadata = fs::symlink_metadata(path)?;
    admit(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "An artifact is not a regular file.",
    )?;
    admit(
        metadata.len() <= MAX_ARTIFACT,
        "An artifact exceeds its byte limit.",
    )?;
    let mut file = File::open(path)?.take(MAX_ARTIFACT + 1);
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    let mut bytes = 0u64;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
        bytes += count as u64;
    }
    admit(
        bytes <= MAX_ARTIFACT && bytes == metadata.len(),
        "An artifact size changed or exceeds its limit.",
    )?;
    Ok(Artifact {
        path: path.to_owned(),
        bytes,
        sha256: format!("{:x}", hash.finalize()),
    })
}

fn write_bytes(session: &Session, name: &str, bytes: &[u8]) -> Result<Artifact> {
    // Session.write creates the safe parent tree before the budget writer replaces this file.
    session.write(name, &serde_json::Value::Null)?;
    let path = session.root.join(name);
    session.budget.create_stdout(&path)?.write_all(bytes)?;
    session.check_storage()?;
    artifact(&path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(
        status: ProcessStatus,
        code: Option<i32>,
        stdout: &str,
        stderr: &str,
    ) -> ProcessOutput {
        ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status,
            exit_code: code,
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: stdout.into(),
            stderr: stderr.into(),
            elapsed_ms: 0,
        }
    }

    #[test]
    fn control_requires_the_exact_program_rejection() {
        assert!(accept_execution(
            &process(ProcessStatus::Failure, Some(86), "", CONTROL_DIAGNOSTIC),
            CONTROL_DIAGNOSTIC,
            true
        ));
        for output in [
            process(ProcessStatus::Success, Some(0), "", CONTROL_DIAGNOSTIC),
            process(ProcessStatus::Failure, Some(1), "", CONTROL_DIAGNOSTIC),
            process(ProcessStatus::Failure, None, "", CONTROL_DIAGNOSTIC),
            process(ProcessStatus::Timeout, Some(86), "", CONTROL_DIAGNOSTIC),
            process(
                ProcessStatus::StorageLimit,
                Some(86),
                "",
                CONTROL_DIAGNOSTIC,
            ),
            process(
                ProcessStatus::Failure,
                Some(86),
                "unexpected\n",
                CONTROL_DIAGNOSTIC,
            ),
            process(ProcessStatus::Failure, Some(86), "", "other rejection\n"),
        ] {
            assert!(!accept_execution(&output, CONTROL_DIAGNOSTIC, true));
        }
    }

    #[test]
    fn concrete_output_requires_status_values_and_complete_output() {
        assert!(accept_execution(
            &process(ProcessStatus::Success, Some(0), "17\n", ""),
            "17\n",
            false
        ));
        for output in [
            process(ProcessStatus::Failure, Some(1), "17\n", ""),
            process(ProcessStatus::Success, Some(0), "18\n", ""),
            process(ProcessStatus::Success, Some(0), "17\n18\n", ""),
            process(ProcessStatus::Success, Some(0), "17\n", "diagnostic\n"),
        ] {
            assert!(!accept_execution(&output, "17\n", false));
        }
    }

    fn identity() -> Identity {
        let pins: Pins = serde_json::from_slice(PINS).unwrap();
        let mut files = BTreeMap::new();
        for name in STATIC_FILES.into_iter().chain(REQUIRED_HEADERS) {
            files.insert(name.into(), "0".repeat(64));
        }
        Identity {
            schema: 1,
            target: "x86_64-unknown-linux-gnu".into(),
            source_revision: pins.source_revision,
            source_sha256: pins.source_sha256,
            allocator_revision: pins.allocator_revision,
            allocator_sha256: pins.allocator_sha256,
            runtime_channel: pins.runtime_channel,
            math_backend: "rust-libm".into(),
            files,
        }
    }

    #[test]
    fn manifest_admission_rejects_missing_files_wrong_pins_and_unsafe_paths() {
        let pins: Pins = serde_json::from_slice(PINS).unwrap();
        let good = identity();
        assert!(validate_identity(&good, &pins, "x86_64-unknown-linux-gnu").is_ok());
        for required in STATIC_FILES.into_iter().chain(REQUIRED_HEADERS) {
            let mut bad = good.clone();
            bad.files.remove(required);
            assert!(validate_identity(&bad, &pins, "x86_64-unknown-linux-gnu").is_err());
        }
        let mut bad = good.clone();
        bad.files.clear();
        assert!(validate_identity(&bad, &pins, "x86_64-unknown-linux-gnu").is_err());
        let mut bad = good.clone();
        bad.source_revision = "0".repeat(40);
        assert!(validate_identity(&bad, &pins, "x86_64-unknown-linux-gnu").is_err());
        assert!(validate_identity(&good, &pins, "aarch64-unknown-linux-gnu").is_err());
        for name in [
            "/include/stdio.h",
            "include/../stdio.h",
            "include/./stdio.h",
            "include//stdio.h",
            "include\\stdio.h",
        ] {
            let mut bad = good.clone();
            bad.files.insert(name.into(), "0".repeat(64));
            assert!(validate_identity(&bad, &pins, "x86_64-unknown-linux-gnu").is_err());
        }
    }

    #[test]
    fn sysroot_admission_checks_hashes_complete_inventory_and_symbolic_links() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("sysroot");
        let mut manifest = identity();
        for (name, hash) in &mut manifest.files {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, name.as_bytes()).unwrap();
            *hash = digest(name.as_bytes());
        }
        fs::create_dir_all(root.join("share/compiler-lab")).unwrap();
        fs::write(root.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
        let session = CommonOptions {
            out: temp.path().join("evidence"),
            toolchain: "unused".into(),
            timeout_ms: 1000,
            max_storage_mib: 16,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let target = "x86_64-unknown-linux-gnu";
        assert!(verify_sysroot(&root, target, &session, "first.json").is_ok());
        fs::write(root.join("include/stdio.h"), b"changed").unwrap();
        assert!(verify_sysroot(&root, target, &session, "changed.json").is_err());
        fs::write(root.join("include/stdio.h"), b"include/stdio.h").unwrap();
        fs::write(root.join("include/extra.h"), b"extra").unwrap();
        assert!(verify_sysroot(&root, target, &session, "extra.json").is_err());
        fs::remove_file(root.join("include/extra.h")).unwrap();
        assert!(verify_sysroot(&root, target, &session, "restored.json").is_ok());
        #[cfg(unix)]
        {
            fs::remove_file(root.join("include/stdio.h")).unwrap();
            std::os::unix::fs::symlink(root.join("include/stdlib.h"), root.join("include/stdio.h"))
                .unwrap();
            assert!(verify_sysroot(&root, target, &session, "symlink.json").is_err());
        }
    }

    #[test]
    fn dependency_admission_rejects_host_headers_and_handles_make_escapes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("sysroot");
        fs::create_dir_all(root.join("include")).unwrap();
        fs::write(root.join("include/stdio.h"), b"header").unwrap();
        let source = temp.path().join("case space.c");
        let escaped = source.to_str().unwrap().replace(' ', "\\ ");
        let text = format!(
            "relibc: {escaped} \\\n {}\n",
            root.join("include/stdio.h").display()
        );
        assert_eq!(
            verify_dependencies(&text, &source, &root).unwrap(),
            vec![root.join("include/stdio.h")]
        );
        assert!(
            verify_dependencies(&format!("{text} /usr/include/stdio.h"), &source, &root).is_err()
        );
        assert!(verify_dependencies("relibc:", &source, &root).is_err());
        assert!(dependency_tokens("other: /source.c").is_err());
    }

    #[test]
    fn link_map_requires_the_exact_selected_archive() {
        let archive = Path::new("/selected/lib/libc.a");
        assert!(verify_link_map("LOAD /selected/lib/libc.a\n", archive).is_ok());
        assert!(verify_link_map("/selected/lib/libc.a(printf.o)\n", archive).is_ok());
        for text in [
            "LOAD /host/lib/libc.a\n",
            "LOAD /selected/lib/libc.a.fake\n",
            "LOAD /selected/lib/libc.a\nLOAD /host/lib/libc.so\n",
        ] {
            assert!(verify_link_map(text, archive).is_err());
        }
    }

    fn elf() -> Vec<u8> {
        let mut bytes = vec![0; 120];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&62u16.to_le_bytes());
        bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
        bytes[24..32].copy_from_slice(&0x400040u64.to_le_bytes());
        bytes[32..40].copy_from_slice(&64u64.to_le_bytes());
        bytes[52..54].copy_from_slice(&64u16.to_le_bytes());
        bytes[54..56].copy_from_slice(&56u16.to_le_bytes());
        bytes[56..58].copy_from_slice(&1u16.to_le_bytes());
        bytes[64..68].copy_from_slice(&1u32.to_le_bytes());
        bytes[68..72].copy_from_slice(&5u32.to_le_bytes());
        bytes[80..88].copy_from_slice(&0x400000u64.to_le_bytes());
        bytes[96..104].copy_from_slice(&120u64.to_le_bytes());
        bytes[104..112].copy_from_slice(&120u64.to_le_bytes());
        bytes
    }

    #[test]
    fn elf_admission_rejects_dynamic_wrong_architecture_and_truncation() {
        let good = elf();
        assert!(inspect_elf(&good, "x86_64-unknown-linux-gnu").is_ok());
        assert!(inspect_elf(&good, "aarch64-unknown-linux-gnu").is_err());
        for kind in [2u32, 3u32] {
            let mut bad = good.clone();
            bad[64..68].copy_from_slice(&kind.to_le_bytes());
            assert!(inspect_elf(&bad, "x86_64-unknown-linux-gnu").is_err());
        }
        for end in [0, 4, 63, 64, 119] {
            assert!(inspect_elf(&good[..end], "x86_64-unknown-linux-gnu").is_err());
        }
        let mut bad = good;
        bad[32..40].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(inspect_elf(&bad, "x86_64-unknown-linux-gnu").is_err());
    }
}
