use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use compiler_lab::{
    process::{ProcessOutput, run_command},
    source_backend::executable_artifact,
    validation::{find_tool, hash_file, process_passed, write_json},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    time::Duration,
};

#[cfg(test)]
mod tests;
mod c_family;
mod rust;

#[derive(Parser)]
#[command(about = "Verify, review, and copy local upstream evidence. No upload or issue creation.")]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    CFamily,
    Rust,
    Clif,
}

#[derive(clap::Args)]
struct Verify {
    #[arg(long, value_enum)]
    format: Format,
    #[arg(long)]
    evidence: PathBuf,
    #[arg(long)]
    out: PathBuf,
    /// Explicitly trusted local tool. The command never selects a tool from evidence.
    #[arg(long)]
    candidate_tool: Option<PathBuf>,
    /// Independent local rustc with a successful build or run of the same source.
    #[arg(long)]
    reference_tool: Option<PathBuf>,
    /// Confirm that the Rust source is safe to compile and run locally.
    #[arg(long)]
    trust_rust_source: bool,
    /// Mark a known deliberate fault, even if the evidence does not label it.
    #[arg(long)]
    control: bool,
    #[arg(long, default_value_t = 30000, value_parser = clap::value_parser!(u64).range(1..=120000))]
    timeout_ms: u64,
}

#[derive(Subcommand)]
enum Action {
    /// Check retained evidence and create a new unapproved local packet.
    Verify(Verify),
    /// Print the digest of the exact proposed shareable files.
    Inspect { packet: PathBuf },
    /// Approve the inspected files with their exact digest.
    Approve {
        packet: PathBuf,
        #[arg(long)]
        digest: String,
    },
    /// Copy only the approved files to a new local directory.
    Share {
        packet: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Print an offline source-only link for the exact approved bytes.
    CompilerExplorer { packet: PathBuf },
}

fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn bytes(path: &Path) -> Result<Vec<u8>> {
    let metadata = path.symlink_metadata().with_context(|| format!("Read {}", path.display()))?;
    ensure!(metadata.is_file(), "Not a regular file: {}", path.display());
    Ok(fs::read(path)?)
}


fn text(value: &Value) -> Result<&str> {
    value.as_str().context("Expected a string in retained evidence")
}

fn words(value: &Value) -> Result<Vec<u64>> {
    Ok(serde_json::from_value(value.clone())?)
}

fn process(value: &Value) -> Result<ProcessOutput> {
    Ok(serde_json::from_value(value.clone())?)
}

fn unsupported(reason: &str) -> anyhow::Error {
    anyhow::anyhow!(Refusal("unsupported", reason.to_owned()))
}

fn unavailable(error: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!(Refusal("unavailable", format!("{error:#}")))
}

#[derive(Debug)]
struct Refusal(&'static str, String);
impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}
impl std::error::Error for Refusal {}

#[derive(Default)]
struct Evidence {
    tools: BTreeMap<&'static str, Value>,
    inputs: BTreeMap<String, String>,
    runs: Vec<Value>,
}

impl Evidence {
    fn input(&mut self, root: &Path, name: &str) -> Result<Vec<u8>> {
        let data = bytes(&root.join(name)).map_err(unavailable)?;
        self.inputs.insert(name.into(), digest(&data));
        Ok(data)
    }

    fn json(&mut self, root: &Path, name: &str) -> Result<Value> {
        serde_json::from_slice(&self.input(root, name)?).with_context(|| format!("Decode {name}"))
    }

    fn run(&mut self, label: &str, command: &mut Command, timeout: Duration) -> Result<ProcessOutput> {
        let argv: Vec<_> = std::iter::once(command.get_program())
            .chain(command.get_args())
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let output = run_command(command.stdin(Stdio::null()), timeout);
        self.runs.push(match &output {
            Ok(result) => json!({"label": label, "argv": argv, "process": result}),
            Err(error) => json!({"label": label, "argv": argv, "error": format!("{error:#}")}),
        });
        output
    }
}

struct Tool {
    path: PathBuf,
    hash: String,
    script: bool,
}

impl Tool {
    fn open(request: Option<&Path>, role: &str) -> Result<Self> {
        let path = request.with_context(|| format!("Supply the trusted local {role} tool"))?;
        let path = find_tool(path.to_str().context("Tool path is not UTF-8")?).map_err(unavailable)?;
        let hash = hash_file(&path).map_err(unavailable)?;
        let mut header = [0; 2];
        File::open(&path)?.read_exact(&mut header)?;
        Ok(Self { path, hash, script: header == *b"#!" })
    }

    fn check(&self) -> Result<()> {
        ensure!(hash_file(&self.path).map_err(unavailable)? == self.hash, "Tool bytes changed during verification");
        Ok(())
    }

    fn probe(&self, args: &[&str], dir: &Path, timeout: Duration, label: &'static str, evidence: &mut Evidence) -> Result<String> {
        self.check()?;
        let result = evidence.run(label, local_command(&self.path, dir).args(args), timeout)?;
        self.check()?;
        evidence.tools.insert(label, json!({"path": self.path, "blake3": self.hash, "probe": result}));
        ensure!(process_passed(&result) && !result.stdout.trim().is_empty(), "Tool identity probe failed: {label}");
        Ok(result.stdout)
    }
}

fn local_command(program: &Path, dir: &Path) -> Command {
    let mut command = Command::new(program);
    command.current_dir(dir).env_clear().env("LC_ALL", "C");
    if let Some(path) = std::env::var_os("PATH") {
        let absolute = std::env::split_paths(&path).filter(|entry| entry.is_absolute());
        if let Ok(path) = std::env::join_paths(absolute) {
            command.env("PATH", path);
        }
    }
    command
}

struct BuildOptions<'a> {
    args: &'a [String],
    timeout: Duration,
    execute: bool,
}

fn build_run(evidence: &mut Evidence, label: &str, directory: &Path, source: (&str, &[u8]), tool: &Tool, options: BuildOptions<'_>) -> Result<(ProcessOutput, Option<ProcessOutput>)> {
    fs::create_dir(directory)?;
    fs::write(directory.join(source.0), source.1)?;
    tool.check()?;
    let build = evidence.run(&format!("{label}: build"), local_command(&tool.path, directory).args(options.args), options.timeout)?;
    tool.check()?;
    let artifact = directory.join("program");
    let run = if options.execute && process_passed(&build) && executable_artifact(&artifact) && artifact.symlink_metadata()?.is_file() {
        Some(evidence.run(&format!("{label}: run"), &mut local_command(&artifact, directory), options.timeout)?)
    } else {
        None
    };
    ensure!(bytes(&directory.join(source.0))? == source.1, "Source bytes changed during verification");
    Ok((build, run))
}

struct Draft {
    source: &'static str,
    bytes: Vec<u8>,
    text: String,
    control: bool,
}

fn command_line(tool: &str, args: &[String]) -> String {
    std::iter::once(format!("\"${tool}\""))
        .chain(args.iter().map(|arg| format!("'{}'", arg.replace('\'', "'\\''"))))
        .collect::<Vec<_>>()
        .join(" ")
}

struct Classification {
    status: &'static str,
    reason: String,
}

fn classify(result: &Result<Draft>) -> Classification {
    match result {
        Ok(draft) if draft.control => Classification {
            status: "reproduced_control",
            reason: "Deliberate control or script driver. No upstream defect credit.".to_owned(),
        },
        Ok(_) => Classification {
            status: "reproduced",
            reason: "Fresh original and standalone checks matched the selected predicate.".to_owned(),
        },
        Err(error) => Classification {
            status: error.downcast_ref::<Refusal>().map_or("unverified", |refusal| refusal.0),
            reason: format!("{error:#}"),
        },
    }
}

fn shareable(result: &Result<Draft>, out: &Path) -> Result<BTreeMap<String, String>> {
    let draft = match result {
        Ok(draft) if !draft.control => draft,
        _ => return Ok(BTreeMap::new()),
    };
    let proposed = out.join("proposed");
    fs::create_dir(&proposed)?;
    fs::write(proposed.join(draft.source), &draft.bytes)?;
    fs::write(proposed.join("issue.txt"), draft.text.as_bytes())?;
    Ok(BTreeMap::from([
        (draft.source.to_owned(), digest(&draft.bytes)),
        ("issue.txt".to_owned(), digest(draft.text.as_bytes())),
    ]))
}

fn verify(request: Verify) -> Result<bool> {
    fs::create_dir(&request.out).context("The packet directory must be new")?;
    let out = request.out.canonicalize()?;
    let scratch = out.join("scratch");
    fs::create_dir(&scratch)?;
    let mut evidence = Evidence::default();
    let result = match request.format {
        Format::CFamily => c_family::verify(&request, &scratch, &mut evidence),
        Format::Rust => rust::verify(&request, &scratch, &mut evidence),
        Format::Clif => Err(unsupported("Existing CLIF evidence has no standalone driver and exact portable predicate")),
    };
    let classification = classify(&result);
    let files = shareable(&result, &out)?;
    write_json(&out.join("packet.json"), &json!({
        "schema": 1, "status": classification.status, "reason": &classification.reason, "approval": "unapproved",
        "inputs_blake3": evidence.inputs, "tools": evidence.tools, "runs": evidence.runs,
        "timeout_ms": request.timeout_ms, "shareable_blake3": files,
    }))?;
    fs::remove_dir_all(scratch)?;
    println!("{}: {}", classification.status, classification.reason);
    Ok(matches!(classification.status, "reproduced" | "reproduced_control"))
}

fn review_files(packet: &Path) -> Result<(String, BTreeMap<String, Vec<u8>>)> {
    let manifest_bytes = bytes(&packet.join("packet.json"))?;
    let manifest: Value = serde_json::from_slice(&manifest_bytes)?;
    ensure!(manifest["schema"] == 1 && manifest["status"] == "reproduced", "Only reproduced candidates can be approved for sharing");
    let names = manifest["shareable_blake3"].as_object().context("Missing shareable file identities")?;
    ensure!(names.len() == 2 && names.contains_key("issue.txt"), "Unexpected shareable file set");
    let mut files = BTreeMap::new();
    for (name, hash) in names {
        ensure!(matches!(name.as_str(), "case.c" | "case.cpp" | "regression.rs" | "issue.txt"), "Unexpected shareable file name");
        let data = bytes(&packet.join("proposed").join(name))?;
        ensure!(digest(&data) == text(hash)?, "Shareable file {name} changed. Verify new bytes before approval.");
        files.insert(name.clone(), data);
    }
    // The manifest contains the name and digest of each shareable file and the verification receipt.
    Ok((digest(&manifest_bytes), files))
}

fn approved_files(packet: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let (actual, files) = review_files(packet)?;
    ensure!(bytes(&packet.join("approval"))? == format!("{actual}\n").as_bytes(), "Approval does not bind these bytes");
    Ok(files)
}

fn base64_url(data: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut encoded = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        encoded.push(char::from(DIGITS[(a >> 2) as usize]));
        encoded.push(char::from(DIGITS[(((a & 3) << 4) | (b >> 4)) as usize]));
        if chunk.len() >= 2 {
            encoded.push(char::from(DIGITS[(((b & 15) << 2) | (c >> 6)) as usize]));
        }
        if chunk.len() == 3 {
            encoded.push(char::from(DIGITS[(c & 63) as usize]));
        }
    }
    encoded
}

fn explorer_link(files: &BTreeMap<String, Vec<u8>>) -> Result<String> {
    let (name, source) = files.iter().find(|(name, _)| *name != "issue.txt").context("No reviewed source")?;
    let language = match name.as_str() {
        "case.c" => "c",
        "case.cpp" => "c++",
        "regression.rs" => "rust",
        _ => bail!("Unsupported Compiler Explorer source"),
    };
    let source = std::str::from_utf8(source)?;
    let state = serde_json::to_vec(&json!({"sessions": [{"id": 1, "language": language, "source": source}]}))?;
    Ok(format!("https://godbolt.org/clientstate/{}", base64_url(&state)))
}

fn run(action: Action) -> Result<bool> {
    match action {
        Action::Verify(request) => verify(request),
        Action::Inspect { packet } => {
            let (digest, _) = review_files(&packet)?;
            println!("{digest}");
            Ok(true)
        }
        Action::Approve { packet, digest } => {
            let (actual, _) = review_files(&packet)?;
            ensure!(actual == digest, "Approval digest differs from the inspected packet");
            use std::io::Write;
            let mut approval = File::create_new(packet.join("approval"))?;
            writeln!(approval, "{actual}")?;
            Ok(true)
        }
        Action::Share { packet, out } => {
            let files = approved_files(&packet)?;
            fs::create_dir(&out).context("The share directory must be new")?;
            for (name, contents) in files {
                fs::write(out.join(name), contents)?;
            }
            Ok(true)
        }
        Action::CompilerExplorer { packet } => {
            println!("{}", explorer_link(&approved_files(&packet)?)?);
            Ok(true)
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
