//! The pinned parser-enabled `mm0-c` checker: closure authentication, bounded runs, and verdicts.

use super::super::{Session, process_passed, tools};
use super::{Check, Stage, Verdict};
use crate::process::{OUTPUT_LIMIT, ProcessOutput, ProcessStatus, TerminationState};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub(super) const PINS: &str = include_str!("pins.json");
const EXPRESSION: &[u8] = include_bytes!("../../../nix/mm0-certificate.nix");

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pins {
    pub schema: u32,
    pub profile: String,
    pub mm0: SourcePins,
    pub nixpkgs: NixpkgsPins,
    pub checker: CheckerPins,
    pub negative_checker: CheckerPins,
    pub measurement: ToolPins,
    pub producer: ProducerPins,
    pub limits: Limits,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SourcePins {
    pub repository: String,
    pub revision: String,
    pub source_nar_hash: String,
    pub git_archive_sha256: String,
    pub format: String,
    pub checker_sources: BTreeMap<String, String>,
    pub base_theory: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NixpkgsPins {
    pub revision: String,
    pub nar_hash: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CheckerPins {
    pub program: String,
    pub build: String,
    pub flags: Vec<String>,
    pub defines: Vec<String>,
    pub parser_enabled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prohibited_defines: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiler: Option<String>,
    pub build_log: String,
    pub binary_sha256: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ToolPins {
    pub program: String,
    pub package: String,
    pub binary_sha256: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProducerPins {
    pub program: String,
    pub build: String,
    pub cargo_lock_sha256: String,
    pub cargo_vendor_hash: String,
    pub trusted_for_admission: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Limits {
    pub address_space_bytes: u64,
    pub cpu_seconds: u64,
    pub file_size_bytes: u64,
    pub core_bytes: u64,
}

pub(super) fn pins() -> Result<Pins> {
    let pins: Pins = serde_json::from_str(PINS).context("Parse the MM0 pins")?;
    ensure!(pins.schema == 1, "Unsupported MM0 pin schema");
    ensure!(
        pins.checker.parser_enabled
            && pins
                .checker
                .defines
                .iter()
                .all(|define| !pins.checker.prohibited_defines.contains(define)),
        "The qualified checker pin must keep the parser and avoid prohibited defines"
    );
    Ok(pins)
}

pub(super) fn host_system() -> String {
    format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS)
}

pub(super) fn sha256_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn sha256_file(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("Read {}", path.display()))?;
    Ok(sha256_bytes(&bytes))
}

/// One authenticated executable inside the pinned closure.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Executable {
    pub path: PathBuf,
    pub sha256: String,
    /// The pinned digest for this host system, when the profile qualifies the host.
    pub pinned_sha256: Option<String>,
    pub parser_enabled: bool,
    pub build: String,
    pub flags: Vec<String>,
    pub defines: Vec<String>,
}

impl Executable {
    pub(super) fn qualified(&self) -> bool {
        self.pinned_sha256.as_deref() == Some(self.sha256.as_str())
    }
}

/// The authenticated tool closure.
pub(super) struct Tools {
    pub root: PathBuf,
    pub checker: Executable,
    pub negative: Executable,
    pub time: Executable,
    /// Base theory file name to text, authenticated against the pins.
    pub base: BTreeMap<String, String>,
    pub identity: Value,
}

fn authentication_failure(process: &ProcessOutput, detail: &str) -> Check {
    let verdict = match process.status {
        ProcessStatus::Timeout => Verdict::Timeout,
        ProcessStatus::StorageLimit => Verdict::StorageLimit,
        _ => Verdict::Unavailable,
    };
    let detail = if matches!(verdict, Verdict::Timeout | Verdict::StorageLimit) {
        format!("{detail}: {}", process.status.label())
    } else {
        detail.to_owned()
    };
    Check::with(Stage::CheckerIdentity, verdict, detail)
}

/// Authenticate a supplied closure as the canonical pinned derivation.
///
/// `Ok(Err(check))` preserves the identity refusal and its resource outcome.
pub(super) fn authenticate(
    session: &mut Session,
    root: &Path,
    pins: &Pins,
) -> Result<std::result::Result<Tools, Check>> {
    let Ok(root) = root.canonicalize() else {
        return Ok(Err(Check::with(
            Stage::CheckerIdentity,
            Verdict::Unavailable,
            format!("The MM0 checker closure is absent at {}", root.display()),
        )));
    };
    if !root.starts_with("/nix/store") {
        return Ok(Err(Check::with(
            Stage::CheckerIdentity,
            Verdict::Unavailable,
            "The MM0 checker closure is not in the Nix store",
        )));
    }
    write_tooling(session, "tooling/nix/mm0-certificate.nix", EXPRESSION)?;
    write_tooling(
        session,
        "tooling/src/validation/mm0_certificate/pins.json",
        PINS.as_bytes(),
    )?;
    let mut programs = BTreeMap::new();
    for name in ["nix", "nix-store", "nix-instantiate"] {
        match tools::locate(None, name) {
            Ok(path) => {
                programs.insert(name, path);
            }
            Err(error) => {
                return Ok(Err(Check::with(
                    Stage::CheckerIdentity,
                    Verdict::Unavailable,
                    format!("{error:#}"),
                )));
            }
        }
    }
    let mut command = Command::new(&programs["nix-store"]);
    command
        .args(["--print-fixed-path", "--recursive", "sha256"])
        .arg(&pins.nixpkgs.nar_hash)
        .arg("source");
    let process = session.run("mm0-pinned-nixpkgs-path", &mut command)?;
    if !process_passed(&process) {
        return Ok(Err(authentication_failure(
            &process,
            "The pinned Nix source identity is unavailable",
        )));
    }
    let nixpkgs = PathBuf::from(process.stdout.trim());
    if !nixpkgs.is_dir() {
        return Ok(Err(Check::with(
            Stage::CheckerIdentity,
            Verdict::Unavailable,
            "The pinned Nix source is absent. Admission does not download sources",
        )));
    }
    let nix = programs["nix"].clone();
    let mut command = Command::new(&nix);
    command
        .args(["store", "verify", "--no-trust"])
        .arg(&nixpkgs);
    let process = session.run("mm0-authenticated-nixpkgs", &mut command)?;
    if !process_passed(&process) {
        return Ok(Err(authentication_failure(
            &process,
            "The pinned Nix source did not pass content verification",
        )));
    }
    let mut command = Command::new(&programs["nix-instantiate"]);
    command
        .args(["--eval", "--strict", "--json", "--expr"])
        .arg(format!(
            "(import (builtins.toPath {}) {{nixpkgsSource = builtins.storePath {};}}).outPath",
            serde_json::to_string(&session.root.join("tooling/nix/mm0-certificate.nix"))?,
            serde_json::to_string(&nixpkgs)?
        ))
        .args([
            "--option",
            "pure-eval",
            "false",
            "--option",
            "nix-path",
            "",
            "--option",
            "substitute",
            "false",
            "--option",
            "restrict-eval",
            "true",
        ])
        .arg("-I")
        .arg(session.root.join("tooling"))
        .arg("-I")
        .arg(&nixpkgs);
    let process = session.run("mm0-canonical-closure", &mut command)?;
    if !process_passed(&process) {
        return Ok(Err(authentication_failure(
            &process,
            "The canonical pinned MM0 derivation is unavailable",
        )));
    }
    let canonical: String = serde_json::from_str(&process.stdout)?;
    if Path::new(&canonical) != root {
        return Ok(Err(Check::with(
            Stage::CheckerIdentity,
            Verdict::Unavailable,
            format!(
                "The supplied closure {} differs from the canonical pinned derivation {canonical}",
                root.display()
            ),
        )));
    }
    let retained: Value = serde_json::from_slice(
        &fs::read(root.join("share/compiler-lab/pins.json")).context("Read the closure pins")?,
    )?;
    if retained != serde_json::from_str::<Value>(PINS)? {
        return Ok(Err(Check::with(
            Stage::CheckerIdentity,
            Verdict::Unavailable,
            "The closure pins differ from this lane's pins",
        )));
    }
    let mut command = Command::new(&nix);
    command
        .args(["store", "verify", "--recursive", "--no-trust"])
        .arg(&root);
    let process = session.run("mm0-authenticated-closure", &mut command)?;
    if !process_passed(&process) {
        return Ok(Err(authentication_failure(
            &process,
            "The pinned MM0 closure did not pass content verification",
        )));
    }
    let mut command = Command::new(&nix);
    command
        .args(["path-info", "--recursive", "--json"])
        .arg(&root);
    let process = session.run("mm0-closure-identity", &mut command)?;
    if !process_passed(&process) {
        return Ok(Err(authentication_failure(
            &process,
            "The pinned MM0 closure identity is unavailable",
        )));
    }
    let closure: Value = serde_json::from_str(&process.stdout)?;
    session.write("closure-identity.json", &closure)?;
    let system = host_system();
    let executable = |pin: &CheckerPins| -> Result<Executable> {
        let path = root.join(&pin.program);
        Ok(Executable {
            sha256: sha256_file(&path)?,
            path,
            pinned_sha256: pin.binary_sha256.get(&system).cloned(),
            parser_enabled: pin.parser_enabled,
            build: pin.build.clone(),
            flags: pin.flags.clone(),
            defines: pin.defines.clone(),
        })
    };
    let checker = executable(&pins.checker)?;
    let negative = executable(&pins.negative_checker)?;
    let time_path = root.join(&pins.measurement.program);
    let time = Executable {
        sha256: sha256_file(&time_path)?,
        path: time_path,
        pinned_sha256: pins.measurement.binary_sha256.get(&system).cloned(),
        parser_enabled: false,
        build: pins.measurement.package.clone(),
        flags: Vec::new(),
        defines: Vec::new(),
    };
    let mut base = BTreeMap::new();
    for (name, digest) in &pins.mm0.base_theory {
        let path = root.join("share/mm0/examples").join(name);
        let bytes = fs::read(&path).with_context(|| format!("Read {}", path.display()))?;
        if sha256_bytes(&bytes) != *digest {
            return Ok(Err(Check::with(
                Stage::CheckerIdentity,
                Verdict::Unavailable,
                format!("The base theory {name} differs from its pinned digest"),
            )));
        }
        base.insert(
            name.clone(),
            String::from_utf8(bytes).context("A base theory file is not UTF-8")?,
        );
    }
    let build_logs = [&pins.checker.build_log, &pins.negative_checker.build_log]
        .into_iter()
        .map(|log| Ok((log.clone(), sha256_file(&root.join(log))?)))
        .collect::<Result<BTreeMap<String, String>>>()?;
    let identity = json!({
        "root": root,
        "system": system,
        "nixpkgs_source": nixpkgs,
        "closure_identity_sha256": sha256_bytes(process.stdout.as_bytes()),
        "pins_sha256": sha256_bytes(PINS.as_bytes()),
        "expression_sha256": sha256_bytes(EXPRESSION),
        "compiler": fs::read_to_string(root.join("share/compiler-lab/compiler-version.txt"))
            .map(|text| text.trim().to_owned()).ok(),
        "compiler_path": fs::read_to_string(root.join("share/compiler-lab/compiler-path.txt"))
            .map(|text| text.trim().to_owned()).ok(),
        "checker_derivation_output": fs::read_to_string(root.join("share/compiler-lab/checker-derivation-output.txt"))
            .map(|text| text.trim().to_owned()).ok(),
        "build_logs_sha256": build_logs,
    });
    Ok(Ok(Tools {
        root,
        checker,
        negative,
        time,
        base,
        identity,
    }))
}

fn write_tooling(session: &Session, relative: &str, bytes: &[u8]) -> Result<()> {
    let path = session.root.join(relative);
    fs::create_dir_all(path.parent().context("The tooling path has no parent")?)?;
    fs::write(&path, bytes).with_context(|| format!("Write {}", path.display()))
}

/// The checker sub-stage that refused, named from the pinned source messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum CheckerStage {
    /// The MMB header or table bounds.
    MmbHeader,
    /// Verification of the MMB proof stream.
    MmbProof,
    /// Parsing the specification or matching it against the proof statements.
    SpecificationMatch,
    /// The message occurs in both the proof verifier and the specification matcher.
    ProofOrSpecification,
    /// A proof used the MMB Sorry opcode.
    Sorry,
    /// The rejection message is not in the pinned message table.
    Unknown,
}

impl CheckerStage {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::MmbHeader => "mmb-header",
            Self::MmbProof => "mmb-proof",
            Self::SpecificationMatch => "specification-match",
            Self::ProofOrSpecification => "proof-or-specification",
            Self::Sorry => "sorry",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "verdict")]
pub(super) enum CheckerVerdict {
    Accepted,
    Rejected {
        stage: CheckerStage,
        message: String,
    },
    ResourceExhausted {
        detail: String,
    },
    Timeout,
    StorageLimit,
    ToolFailure {
        detail: String,
    },
}

impl CheckerVerdict {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Rejected { .. } => "rejected",
            Self::ResourceExhausted { .. } => "resource-exhausted",
            Self::Timeout => "timeout",
            Self::StorageLimit => "storage-limit",
            Self::ToolFailure { .. } => "tool-failure",
        }
    }
}

const HEADER_MESSAGES: [&str; 7] = [
    "header not long enough",
    "Not a MM0B file",
    "Wrong version",
    "Too many sorts",
    "Term table out of range",
    "Theorem table out of range",
    "Proof section out of range",
];

/// Static capacity limits of the pinned checker. A proof that reaches one is not checked.
const LIMIT_MESSAGES: [&str; 13] = [
    "stack overflow",
    "heap overflow",
    "store overflow",
    "hypothesis stack overflow",
    "unify stack overflow",
    "unify heap overflow",
    "too many bound variables, please rewrite the verifier",
    "Input buffer overflow",
    "parser store overflow",
    "prec assoc overflow",
    "trie overflow",
    "variable number overflow",
    "literal number overflow",
];

/// Every `ENSURE` message in the pinned `mm0-c/verifier.c`.
const VERIFIER_MESSAGES: &[&str] = &[
    "bad args pointer",
    "bad binder deps",
    "bad binder sort",
    "bad dummy sort",
    "bad ref step",
    "bad return type",
    "bad sort",
    "bad stack slot",
    "bad statement command",
    "bound variable in strict sort",
    "Can't save proof obligation",
    "command out of range",
    "conclusion should have provable sort",
    "Cong unify error",
    "ConvRef unify error",
    "disjoint variable violation",
    "Dummy command not allowed in theorem statements",
    "dummy disjoint variable violation",
    "dummy variable in strict or free sort",
    "header not long enough",
    "heap overflow",
    "Hyp command not allowed in definition statements",
    "hypothesis should have provable sort",
    "hypothesis stack overflow",
    "hypothesis stack underflow",
    "invalid opcode in def",
    "Next statement incorrect",
    "not all sorts proved",
    "not all terms proved",
    "not all theorems proved",
    "Not a MM0B file",
    "proof command out of range",
    "Proof section out of range",
    "Refl unify failure",
    "stack has != one element",
    "stack overflow",
    "stack underflow",
    "Step sort overflow",
    "Step term overflow",
    "Step theorem overflow",
    "store overflow",
    "store type error",
    "term in pure sort",
    "term out of range",
    "Term table out of range",
    "theorem out of range",
    "Theorem table out of range",
    "too many bound variables, please rewrite the verifier",
    "Too many sorts",
    "type has unaccounted dependencies",
    "type mismatch",
    "unfinished hypothesis stack",
    "unfinished unify stack",
    "Unfold: not a definition",
    "unify failure at dummy",
    "unify failure at ref",
    "unify failure at term",
    "unify heap overflow",
    "unify stack overflow",
    "unify stack underflow",
    "unknown opcode in def",
    "unknown opcode in def statement",
    "unknown opcode in theorem",
    "unknown opcode in theorem statement",
    "Wrong version",
];

/// Every `ENSURE` and `EENSURE` message in the pinned `mm0-c/parser.c`.
const PARSER_MESSAGES: &[&str] = &[
    "bound variables should not have dependencies",
    "coercion cycle detected",
    "coercion diamond detected",
    "coercion diamond to provable detected",
    "dummies are only allowed in defs",
    "dummies should not have dependencies",
    "duplicate sort name",
    "duplicate term/def name",
    "expected a binary operator",
    "expected a dummy",
    "expected a number or 'max'",
    "expected a unary operator",
    "expecting ';'",
    "expecting ':'",
    "expecting '('",
    "expecting ')'",
    "expecting '='",
    "expecting '>'",
    "expecting '$'",
    "expecting '$)'",
    "expecting '$' or ';'",
    "expecting a def",
    "expecting an argument binder",
    "expecting an axiom",
    "expecting an identifier, not '_'",
    "expecting a sort",
    "expecting a term",
    "expecting a term/def",
    "expecting a theorem",
    "expecting bound variable",
    "expecting identifier",
    "expecting notation token",
    "expecting 'prec'",
    "expecting prefix expression, precedence mismatch",
    "expecting prefix expression, unrecognized token",
    "expecting sort",
    "expecting token",
    "expecting token character",
    "expecting variable",
    "expression mismatch",
    "hypotheses are only allowed in axioms/theorems",
    "hypotheses are only allowed in regular binders",
    "hypotheses must follow variables",
    "hypothesis number mismatch",
    "incorrect number of arguments",
    "Input buffer overflow",
    "invalid command keyword",
    "invalid number",
    "IO error",
    "literal number overflow",
    "modifiers not expected at this position",
    "multi-character delimiters not supported",
    "Null character in input",
    "number out of range",
    "parentheses are not valid tokens",
    "parser store overflow",
    "prec assoc overflow",
    "precedence level is both left and right assoc",
    "precedence mismatch",
    "precedence out of range",
    "return type does not match theorem",
    "sort modifiers do not match",
    "store type error",
    "the return type of a theorem should end be a statement",
    "too many arguments",
    "trie overflow",
    "type mismatch",
    "unexpected application at this precedence",
    "unfinished hypothesis stack",
    "unify failure at dummy",
    "unify failure at term",
    "unify stack overflow",
    "unknown term",
    "variable number overflow",
    "variable shadowing is not allowed",
    "variable type does not match theorem",
];

/// The checker sub-stage of one rejection message from the pinned source.
pub(super) fn message_stage(message: &str) -> CheckerStage {
    let verifier = VERIFIER_MESSAGES.contains(&message);
    let parser = PARSER_MESSAGES.contains(&message);
    if HEADER_MESSAGES.contains(&message) {
        CheckerStage::MmbHeader
    } else if verifier && parser {
        CheckerStage::ProofOrSpecification
    } else if verifier {
        CheckerStage::MmbProof
    } else if parser {
        CheckerStage::SpecificationMatch
    } else {
        CheckerStage::Unknown
    }
}

/// The message that `fail` prints after the optional `stmt`, `cmd`, and `ucmd` lines.
fn failure_message(stderr: &str) -> Option<String> {
    let line = stderr.lines().find(|line| {
        !line.is_empty()
            && !line.starts_with("stmt: ")
            && !line.starts_with("cmd: ")
            && !line.starts_with("ucmd: ")
    })?;
    let message = match line.strip_prefix("at ") {
        Some(rest) => rest.split_once(": ").map_or(line, |(_, message)| message),
        None => line,
    };
    Some(message.to_owned())
}

/// Classify one checker run from its process record and the GNU time record.
pub(super) fn classify(
    process: &ProcessOutput,
    time: Option<&TimeRecord>,
    reduced_limits: bool,
) -> CheckerVerdict {
    match process.status {
        ProcessStatus::Timeout => return CheckerVerdict::Timeout,
        ProcessStatus::StorageLimit => return CheckerVerdict::StorageLimit,
        _ => {}
    }
    let Some(time) = time else {
        return CheckerVerdict::ToolFailure {
            detail: "The pinned time wrapper wrote no resource record".into(),
        };
    };
    if let Some(signal) = time.signal {
        let detail = format!("The checker stopped with signal {signal}");
        return if reduced_limits || signal == libc::SIGXCPU || signal == libc::SIGXFSZ {
            CheckerVerdict::ResourceExhausted { detail }
        } else {
            CheckerVerdict::ToolFailure { detail }
        };
    }
    let code = match process.termination.state() {
        TerminationState::Exit { code } => *code,
        _ => {
            return CheckerVerdict::ToolFailure {
                detail: "The time wrapper stopped without an exit status".into(),
            };
        }
    };
    if time.exit != Some(code) {
        return CheckerVerdict::ToolFailure {
            detail: "The time record and the process exit status differ".into(),
        };
    }
    if process.stdout_utf8 != Some(true)
        || process.stderr_utf8 != Some(true)
        || process.stdout.len() > OUTPUT_LIMIT
        || process.stderr.len() > OUTPUT_LIMIT
    {
        return CheckerVerdict::ToolFailure {
            detail: "The checker output is incomplete or lacks UTF-8 evidence".into(),
        };
    }
    let stderr = process.stderr.as_str();
    match code {
        0 if process.stdout.is_empty() && stderr.is_empty() => CheckerVerdict::Accepted,
        0 => CheckerVerdict::ToolFailure {
            detail: "The checker succeeded but printed unexpected output".into(),
        },
        3 if stderr.contains("error: some theorems used sorry") => CheckerVerdict::Rejected {
            stage: CheckerStage::Sorry,
            message: "some theorems used sorry".into(),
        },
        3 if stderr.contains("Error: Unable to memory map file") => {
            CheckerVerdict::ResourceExhausted {
                detail: "The checker could not map the proof file".into(),
            }
        }
        _ if reduced_limits => CheckerVerdict::ResourceExhausted {
            detail: format!("The checker exited {code} under reduced resource limits"),
        },
        2 if LIMIT_MESSAGES
            .iter()
            .any(|message| stderr.contains(message)) =>
        {
            CheckerVerdict::ResourceExhausted {
                detail: failure_message(stderr).unwrap_or_default(),
            }
        }
        255 => {
            let Some(message) = failure_message(stderr) else {
                return CheckerVerdict::Rejected {
                    stage: CheckerStage::Unknown,
                    message: String::new(),
                };
            };
            if LIMIT_MESSAGES.contains(&message.as_str()) {
                return CheckerVerdict::ResourceExhausted {
                    detail: format!("Checker capacity limit: {message}"),
                };
            }
            CheckerVerdict::Rejected {
                stage: message_stage(&message),
                message,
            }
        }
        _ => CheckerVerdict::ToolFailure {
            detail: format!(
                "The checker exited {code}: {}",
                failure_message(stderr).unwrap_or_default()
            ),
        },
    }
}

/// The GNU time record of one checker run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TimeRecord {
    pub elapsed_seconds: String,
    pub peak_rss_kib: u64,
    pub exit: Option<i32>,
    pub signal: Option<i32>,
}

pub(super) fn parse_time(text: &str) -> Option<TimeRecord> {
    let mut signal = None;
    let mut record = None;
    for line in text.lines() {
        if let Some(number) = line.strip_prefix("Command terminated by signal ") {
            signal = Some(number.trim().parse().ok()?);
        } else if line.starts_with("Command exited with non-zero status ") {
            continue;
        } else if !line.is_empty() {
            let fields: Vec<&str> = line.split(' ').collect();
            let [elapsed, rss, exit] = fields.as_slice() else {
                return None;
            };
            record = Some((
                (*elapsed).to_owned(),
                rss.parse::<u64>().ok()?,
                exit.parse::<i32>().ok()?,
            ));
        }
    }
    let (elapsed_seconds, peak_rss_kib, exit) = record?;
    Some(TimeRecord {
        elapsed_seconds,
        peak_rss_kib,
        exit: signal.is_none().then_some(exit),
        signal,
    })
}

/// The inputs and limits of one bounded checker run.
pub(super) struct Run<'a> {
    pub label: &'a str,
    pub program: &'a Executable,
    pub time: &'a Executable,
    pub specification: &'a Path,
    pub proof: &'a Path,
    pub limits: Limits,
    pub reduced_limits: bool,
    /// A specification stream that never ends, for the wall-clock control.
    pub blocked_input: bool,
    pub deadline: Option<Duration>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct RunRecord {
    pub label: String,
    pub program: PathBuf,
    pub program_sha256: String,
    pub specification_sha256: String,
    pub proof_sha256: String,
    pub limits: Limits,
    pub wall_limit_ms: u128,
    pub reduced_limits: bool,
    pub blocked_input: bool,
    pub process: ProcessOutput,
    pub time: Option<TimeRecord>,
    pub verdict: CheckerVerdict,
    pub archive: Option<PathBuf>,
}

impl RunRecord {
    pub(super) fn summary(&self) -> Value {
        json!({"label": self.label, "verdict": self.verdict, "exit_code": self.process.exit_code,
            "elapsed_ms": self.process.elapsed_ms,
            "peak_rss_kib": self.time.as_ref().map(|time| time.peak_rss_kib),
            "program_sha256": self.program_sha256, "archive": self.archive})
    }
}

/// Run the checker as a bounded subprocess with the specification on standard input.
pub(super) fn run(session: &mut Session, run: Run<'_>) -> Result<RunRecord> {
    let directory = session.root.join("checker").join(run.label);
    fs::create_dir_all(&directory)?;
    let time_record = directory.join("time.txt");
    let specification = fs::File::open(run.specification)
        .with_context(|| format!("Open {}", run.specification.display()))?;
    let (reader, writer) = std::io::pipe()?;
    let input = if run.blocked_input {
        std::os::fd::AsRawFd::as_raw_fd(&reader)
    } else {
        std::os::fd::AsRawFd::as_raw_fd(&specification)
    };
    let mut command = Command::new(&run.time.path);
    command
        .arg("-f")
        .arg("%e %M %x")
        .arg("-o")
        .arg(&time_record)
        .arg(&run.program.path)
        .arg(run.proof)
        .current_dir(&directory)
        .env_clear()
        .env("LC_ALL", "C");
    let limits = run.limits;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: The child calls only dup2 and setrlimit before exec.
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(input, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                for (resource, value) in [
                    (libc::RLIMIT_AS, limits.address_space_bytes),
                    (libc::RLIMIT_CPU, limits.cpu_seconds),
                    (libc::RLIMIT_FSIZE, limits.file_size_bytes),
                    (libc::RLIMIT_CORE, limits.core_bytes),
                ] {
                    let limit = libc::rlimit {
                        rlim_cur: value as libc::rlim_t,
                        rlim_max: value as libc::rlim_t,
                    };
                    if libc::setrlimit(resource, &limit) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
    }
    let timeout = session.timeout;
    if let Some(deadline) = run.deadline {
        session.timeout = deadline;
    }
    let result = session.run(&format!("mm0-check-{}", run.label), &mut command);
    session.timeout = timeout;
    drop(writer);
    drop(reader);
    drop(specification);
    let process = result?;
    let time = fs::read_to_string(&time_record)
        .ok()
        .and_then(|text| parse_time(&text));
    let verdict = classify(&process, time.as_ref(), run.reduced_limits);
    Ok(RunRecord {
        label: run.label.to_owned(),
        program: run.program.path.clone(),
        program_sha256: run.program.sha256.clone(),
        specification_sha256: sha256_file(run.specification)?,
        proof_sha256: sha256_file(run.proof)?,
        limits,
        wall_limit_ms: run.deadline.unwrap_or(timeout).as_millis(),
        reduced_limits: run.reduced_limits,
        blocked_input: run.blocked_input,
        process,
        time,
        verdict,
        archive: session
            .archive(&format!("mm0-check-{}", run.label))
            .and_then(|path| path.strip_prefix(&session.root).ok().map(Path::to_owned)),
    })
}
