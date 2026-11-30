mod manifest;

use super::{EvidenceMode, FileIdentity, Mode, Observation, Options, Outcome, Session};
use crate::validation::Backend;
use anyhow::{Context, Result, ensure};
use crate::{case::Case, process::ProcessOutput};
use manifest::{ElfIdentity, Manifest, Profile, profile, verify_static_runner};
use serde::{Deserialize, Serialize};
use std::{fmt::Write as _, fs, io::Write as _, path::{Path, PathBuf}, process::Command};

// Session closes stdin. An argv element carries these four non-NUL bytes unchanged.
const WITNESS: &str = "\x01\x23\x45\x67";
const MAX_INPUT_BYTES: u64 = 1024 * 1024;

#[derive(Serialize)]
struct Receipt {
    schema: u32,
    target: String,
    evidence_mode: EvidenceMode,
    native_hardware_proof: bool,
    endian_negative_control: bool,
    compilation_proved: bool,
    execution_proved: bool,
    outcome: Outcome,
    detail: Option<String>,
    profile: Option<Profile>,
    manifest: Option<FileIdentity>,
    case: Option<FileIdentity>,
    source: Option<FileIdentity>,
    rustc: Option<FileIdentity>,
    linker: Option<FileIdentity>,
    runner: Option<FileIdentity>,
    loader: Option<FileIdentity>,
    libc: Option<FileIdentity>,
    libgcc: Option<FileIdentity>,
    expected: Option<GuestOutput>,
    artifacts: Vec<Artifact>,
    observations: Vec<Observation>,
}

#[derive(Serialize)]
struct Artifact {
    role: &'static str,
    optimization: u8,
    binary: FileIdentity,
    elf: Option<ElfIdentity>,
    build_archive: PathBuf,
    execution_archive: Option<PathBuf>,
    observed: Option<GuestOutput>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GuestOutput {
    rows: Vec<u64>,
    witness: u32,
}

impl Receipt {
    fn observe(&mut self, stage: &str, outcome: Outcome, detail: impl Into<String>) {
        let detail = super::super::sentence(detail.into());
        if outcome != Outcome::Pass && self.detail.is_none() {
            self.outcome = outcome;
            self.detail = Some(detail.clone());
        }
        self.observations.push(Observation { stage: stage.into(), outcome, detail });
    }
}

impl Receipt {
    fn new(options: &Options) -> Self {
        Self {
        schema: 1,
        target: options.target.clone(),
        evidence_mode: options.mode.evidence(),
        native_hardware_proof: false,
        endian_negative_control: options.endian_negative_control,
        compilation_proved: false,
        execution_proved: false,
        outcome: Outcome::Unverified,
        detail: None,
        profile: None,
        manifest: None,
        case: None,
        source: None,
        rustc: None,
        linker: None,
        runner: None,
        loader: None,
        libc: None,
        libgcc: None,
        expected: None,
        artifacts: Vec::new(),
        observations: Vec::new(),
        }
    }
}

pub(super) fn run(options: &Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let mut receipt = Receipt::new(options);
    if let Err(error) = execute(options, &mut session, &mut receipt) {
        receipt.observe("harness", Outcome::from_error(&error), format!("{error:#}"));
    }
    if receipt.execution_proved {
        receipt.outcome = Outcome::Pass;
        receipt.detail = super::pass_detail(&receipt.observations);
    }
    session.finish(&receipt, receipt.execution_proved)
}

fn checked<T>(receipt: &mut Receipt, stage: &str, result: Result<T>, detail: &str) -> Option<T> {
    match result {
        Ok(value) => {
            receipt.observe(stage, Outcome::Pass, detail);
            Some(value)
        }
        Err(error) => {
            let outcome = Outcome::from_error(&error);
            let outcome = if outcome == Outcome::HarnessError { Outcome::Fail } else { outcome };
            receipt.observe(stage, outcome, format!("{error:#}"));
            None
        }
    }
}

fn snapshot<T: serde::de::DeserializeOwned>(session: &Session, path: &Path, name: &str) -> Result<(T, FileIdentity)> {
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(MAX_INPUT_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_INPUT_BYTES, "Input {} exceeds the size limit", path.display());
    let mut copy = session.budget.create_stdout(&session.root.join(name))?;
    copy.write_all(&bytes)?;
    let id = FileIdentity { path: name.into(), blake3: blake3::hash(&bytes).to_hex().to_string() };
    let value = serde_json::from_slice(&bytes).with_context(|| format!("Read {}", path.display()))?;
    Ok((value, id))
}

fn process(session: &mut Session, receipt: &mut Receipt, stage: &str, command: &mut Command) -> Option<ProcessOutput> {
    match session.run(stage, command) {
        Ok(output) => {
            receipt.observe(stage, Outcome::from_process(&output), format!("Process status: {:?}", output.status));
            super::process_passed(&output).then_some(output)
        }
        Err(error) => {
            receipt.observe(stage, Outcome::from_error(&error), format!("{error:#}"));
            None
        }
    }
}

fn command(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    command.env_clear().env("LC_ALL", "C");
    command
}

fn execute(options: &Options, session: &mut Session, receipt: &mut Receipt) -> Result<()> {
    let profile = match profile(&options.target) {
        Ok(profile) if matches!(options.mode, Mode::CompileOnly | Mode::Emulator)
            && options.compiler.backend == Backend::Rustc
            && options.compiler.gcc_backend.is_none() && options.compiler.gcc_sysroot.is_none()
            && options.compiler.gcc_library.is_none()
            && (!options.endian_negative_control || profile.endian == "big" && options.mode == Mode::Emulator) => profile,
        _ => {
            receipt.observe("profile", Outcome::Unsupported, "Saved cases need a named Linux profile, the rustc backend, and compile-only or emulator mode. The endian control needs s390x emulator mode");
            return Ok(());
        }
    };
    receipt.profile = Some(profile);
    let (manifest, id) = match snapshot::<Manifest>(session, options.target_manifest.as_deref().context("Missing target manifest")?, "target-manifest.json") {
        Ok(pair) => pair,
        Err(error) => {
            checked::<()>(receipt, "manifest", Err(error), "");
            return Ok(());
        }
    };
    receipt.manifest = Some(id);
    if checked(receipt, "manifest", manifest.check(options, profile), "Manifest agrees with the selected profile and arguments").is_none() {
        return Ok(());
    }
    let saved = snapshot::<Case>(session, options.case.as_deref().context("Missing saved case")?, "case.json").and_then(|(case, id)| {
        case.validate()?;
        ensure!(case.buffers.is_none(), "Only scalar cases are supported");
        Ok((case, id))
    });
    let Some((case, id)) = checked(receipt, "case", saved, "Saved scalar rows are recorded") else { return Ok(()); };
    receipt.case = Some(id);
    receipt.expected = Some(GuestOutput { rows: case.expected(), witness: profile.witness });

    let rustc = manifest.rust.root.join("bin/rustc");
    let rust = (|| {
        manifest.rust.verify()?;
        manifest.rust.directory(&Path::new("lib/rustlib").join(profile.target).join("lib"))?;
        manifest.rust.file(Path::new("bin/rustc"))
    })();
    let Some(rust) = checked(receipt, "rust-closure", rust, "Rust compiler and target library closure match their pin") else { return Ok(()); };
    receipt.rustc = Some(rust);
    let linker_path = manifest.linker.tree.root.join(&manifest.linker.executable);
    let linker = (|| {
        manifest.linker.tree.verify()?;
        let sysroot = manifest.linker.tree.directory(&manifest.linker.sysroot)?;
        let tool_dirs = manifest.linker.tool_dirs.iter().map(|dir| manifest.linker.tree.directory(dir)).collect::<Result<Vec<_>>>()?;
        Ok((manifest.linker.tree.file(&manifest.linker.executable)?, sysroot, std::env::join_paths(tool_dirs)?))
    })();
    let Some((linker, link_root, link_path)) = checked(receipt, "linker-closure", linker, "Linker, helpers, and build sysroot match their pin") else { return Ok(()); };
    receipt.linker = Some(linker);

    let Some(version) = process(session, receipt, "rustc-version", command(&rustc).arg("-vV")) else { return Ok(()); };
    if checked(receipt, "rustc-version-pin", exact_version(&version, &manifest.rustc_version), "Rust compiler version matches its pin").is_none() {
        return Ok(());
    }
    let source_path = session.root.join("saved-target.rs");
    session.budget.create_stdout(&source_path)?.write_all(driver(&case, options.endian_negative_control).as_bytes())?;
    receipt.source = Some(FileIdentity::read(&source_path)?);
    let scratch = session.root.join("scratch");
    fs::create_dir(&scratch)?;
    for (role, optimization) in [("reference", 0), ("candidate", 2)] {
        let binary = session.root.join(format!("{role}.bin"));
        let mut command = command(&rustc);
        command.current_dir(&session.root);
        command.env("PATH", &link_path)
            .env("TMPDIR", &scratch)
            .arg(&source_path).args(["--edition=2021", "--crate-name", "saved_target"])
            .args(["--target", profile.target]).arg("--sysroot").arg(&manifest.rust.root)
            .args(["-C", "panic=abort", "-C", "codegen-units=1", "-C", "debuginfo=0"])
            .arg(format!("-Copt-level={optimization}"))
            .arg(format!("-Clinker={}", linker_path.display()))
            .arg(format!("-Clink-arg=--sysroot={}", link_root.display()))
            .arg("-o").arg(&binary);
        let build = format!("build-{role}");
        if process(session, receipt, &build, &mut command).is_none() { continue; }
        let build_archive = archive(session, &build)?;
        let bytes = fs::read(&binary)?;
        let identity = FileIdentity { path: binary, blake3: blake3::hash(&bytes).to_hex().to_string() };
        let elf = checked(receipt, &format!("elf-{role}"), profile.verify_elf(&bytes), "ELF64 machine, byte order, and interpreter match the profile");
        receipt.artifacts.push(Artifact { role, optimization, binary: identity, elf, build_archive, execution_archive: None, observed: None });
    }
    if can_execute(receipt, options.mode) {
        run_guests(options, session, receipt, &manifest, profile)?;
    }
    Ok(())
}

fn can_execute(receipt: &mut Receipt, mode: Mode) -> bool {
    receipt.compilation_proved = receipt.artifacts.len() == 2
        && receipt.artifacts.iter().all(|artifact| artifact.elf.is_some());
    if receipt.compilation_proved && mode == Mode::CompileOnly {
        receipt.observe("execution", Outcome::Unverified, "Compilation only. No guest execution was requested");
    }
    receipt.compilation_proved && mode == Mode::Emulator
}

fn exact_version(output: &ProcessOutput, expected: &str) -> Result<()> {
    ensure!(output.stdout_utf8 != Some(false) && output.stdout.trim_end() == expected.trim_end(), "Version differs from its pin");
    Ok(())
}

fn archive(session: &Session, stage: &str) -> Result<PathBuf> {
    Ok(session.archive(stage).context("Command archive is absent")?.strip_prefix(&session.root)?.to_owned())
}

fn run_guests(options: &Options, session: &mut Session, receipt: &mut Receipt, manifest: &Manifest, profile: Profile) -> Result<()> {
    let guest = &manifest.guest;
    let Some(loader) = checked(receipt, "guest-loader", guest.tree.file(profile.loader()), "Guest interpreter exists inside the guest root") else { return Ok(()); };
    receipt.loader = Some(loader);
    let runtime = (|| {
        let libc = guest.tree.file(&guest.libc)?;
        let libgcc = guest.tree.file(&guest.libgcc)?;
        guest.tree.verify()?;
        Ok((libc, libgcc))
    })();
    let Some((libc, libgcc)) = checked(receipt, "guest-closure", runtime, "Guest loader, libc, libgcc, and sysroot match their pin") else { return Ok(()); };
    receipt.libc = Some(libc);
    receipt.libgcc = Some(libgcc);

    let Some(runner_path) = &options.runner else {
        receipt.observe("runner-closure", Outcome::Unavailable, "Emulator mode needs the manifest runner executable");
        return Ok(());
    };
    let runner = (|| {
        let identity = manifest.runner.tree.file(&manifest.runner.executable)?;
        manifest.runner.tree.verify()?;
        verify_static_runner(&identity.path)?;
        Ok(identity)
    })();
    let Some(runner) = checked(receipt, "runner-closure", runner, "Static QEMU and its closure match their pin") else { return Ok(()); };
    receipt.runner = Some(runner);
    let Some(version) = process(session, receipt, "runner-version", command(runner_path).arg("--version")) else { return Ok(()); };
    if checked(receipt, "runner-version-pin", exact_version(&version, &manifest.runner.version), "QEMU version matches its pin").is_none() {
        return Ok(());
    }
    for index in 0..receipt.artifacts.len() {
        let artifact = &receipt.artifacts[index];
        let role = artifact.role;
        let mut command = command(runner_path);
        command.current_dir(&session.root);
        for arg in manifest.runner_args(profile)? {
            if arg == "{binary}" { command.arg(&artifact.binary.path); }
            else { command.arg(arg); }
        }
        command.arg(WITNESS);
        let unchanged = FileIdentity::read(&artifact.binary.path).and_then(|identity| {
            ensure!(identity.path == artifact.binary.path && identity.blake3 == artifact.binary.blake3, "Artifact changed after ELF verification");
            Ok(())
        });
        if checked(receipt, &format!("launch-pin-{role}"), unchanged, "The exact verified binary is ready for launch").is_none() { continue; }
        let stage = format!("execute-{role}");
        let run = process(session, receipt, &stage, &mut command);
        receipt.artifacts[index].execution_archive = Some(archive(session, &stage)?);
        let Some(output) = run else { continue; };
        let decoded = decode(&output.stdout, output.stdout_utf8);
        let Some(observed) = checked(receipt, &format!("decode-{role}"), decoded, "Guest returned rows and a runtime witness") else { continue; };
        let expected = receipt.expected.as_ref().context("No case oracle")?;
        let rows = compare_rows(&expected.rows, &observed.rows);
        let endian = compare_endian(expected.witness, observed.witness);
        receipt.artifacts[index].observed = Some(observed);
        checked(receipt, &format!("model-{role}"), rows, "Every guest row matches the interpreter");
        checked(receipt, &format!("endian-{role}"), endian, "The runtime witness matches guest byte order");
    }
    receipt.execution_proved = receipt.observations.iter().all(|stage| stage.outcome == Outcome::Pass);
    Ok(())
}

fn decode(stdout: &str, utf8: Option<bool>) -> Result<GuestOutput> {
    ensure!(utf8 != Some(false), "Guest output is not UTF-8");
    serde_json::from_str(stdout).context("Expected guest JSON rows and witness")
}

fn compare_rows(expected: &[u64], actual: &[u64]) -> Result<()> {
    ensure!(expected.len() == actual.len(), "Expected {} rows, found {}", expected.len(), actual.len());
    for (i, (expected, actual)) in expected.iter().zip(actual).enumerate() {
        ensure!(expected == actual, "Row {i}: expected {expected}, observed {actual}");
    }
    Ok(())
}

fn compare_endian(expected: u32, actual: u32) -> Result<()> {
    ensure!(actual == expected, "Expected witness {expected:#010x}, observed {actual:#010x}");
    Ok(())
}

fn driver(case: &Case, negative_control: bool) -> String {
    let mut source = case.to_rust_probe("generated");
    source.push_str("\nfn main() {\n    let bytes = std::env::args().nth(1).unwrap().into_bytes();\n    let bytes: [u8; 4] = bytes.try_into().unwrap();\n    let inputs: &[[u64; 2]] = &[\n");
    for [a, b] in &case.inputs {
        writeln!(source, "        [{a}u64, {b}u64],").unwrap();
    }
    source.push_str("    ];\n    let rows: Vec<u64> = inputs.iter().map(|&[a,b]| generated(std::hint::black_box(a), std::hint::black_box(b))).collect();\n");
    let decoder = if negative_control { "from_le_bytes" } else { "from_ne_bytes" };
    writeln!(source, "    let witness = u32::{decoder}(bytes);").unwrap();
    source.push_str("    println!(\"{{\\\"rows\\\":{:?},\\\"witness\\\":{witness}}}\", rows);\n}\n");
    source
}

#[cfg(test)]
mod tests;
