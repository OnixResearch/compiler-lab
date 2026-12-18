use super::{Control, Manifest, compare, write_json};
use anyhow::{Context, Result, ensure};
use compiler_lab::process::{ProcessOutput, ProcessStatus, run_command_with_capture_budget};
use compiler_lab::source_backend::{parse_values, tool_identity};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const TIMEOUT_MS: u64 = 30_000;
const REFERENCE_FLAGS: [&str; 3] = ["--edition=2024", "--crate-name=branch_variant_case", "-Copt-level=0"];
const CANDIDATE_FLAGS: [&str; 3] = ["--edition=2024", "--crate-name=branch_variant_case", "-Copt-level=3"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    rustc: String,
    timeout_ms: u64,
    reference_flags: Vec<String>,
    candidate_flags: Vec<String>,
}

impl Settings {
    pub(super) fn new(rustc: String) -> Self {
        Self {
            rustc,
            timeout_ms: TIMEOUT_MS,
            reference_flags: REFERENCE_FLAGS.map(str::to_owned).into(),
            candidate_flags: CANDIDATE_FLAGS.map(str::to_owned).into(),
        }
    }

    pub(super) fn validate(&self) -> Result<()> {
        ensure!(!self.rustc.is_empty(), "Compiler name is empty");
        ensure!(self.timeout_ms == TIMEOUT_MS
            && self.reference_flags.iter().map(String::as_str).eq(REFERENCE_FLAGS)
            && self.candidate_flags.iter().map(String::as_str).eq(CANDIDATE_FLAGS),
            "Unsupported branch variant tool settings");
        Ok(())
    }
}

#[derive(Serialize)]
struct Capture {
    command: String,
    output: Option<ProcessOutput>,
    truncated: bool,
    error: Option<String>,
}

impl Capture {
    fn run(command: &mut Command, timeout: Duration) -> Self {
        let description = format!("{command:?}");
        let mut budget = 1024 * 1024;
        match run_command_with_capture_budget(command, timeout, &mut budget) {
            Ok((output, truncated)) => Self {
                command: description,
                output: Some(output),
                truncated,
                error: None,
            },
            Err(error) => Self {
                command: description,
                output: None,
                truncated: false,
                error: Some(format!("{error:#}")),
            },
        }
    }

    fn successful(&self) -> bool {
        !self.truncated && self.output.as_ref().is_some_and(|output| output.status == ProcessStatus::Success)
    }

    fn words(&self, count: usize) -> Result<Vec<u64>> {
        ensure!(self.successful(), "Execution failed or output exceeded the capture limit");
        let output = self.output.as_ref().context("No execution output")?;
        ensure!(output.stdout_utf8 != Some(false), "Execution output is not UTF-8");
        parse_values(&output.stdout, count)
    }
}

#[derive(Serialize)]
struct BuildRun {
    compile: Capture,
    execution: Option<Capture>,
    words: Option<Vec<u64>>,
    observation_error: Option<String>,
}

fn compile_run(
    rustc: &Path,
    flags: &[String],
    dir: &Path,
    binary_name: &str,
    timeout: Duration,
    count: usize,
) -> BuildRun {
    let binary = dir.join(binary_name);
    let compile = Capture::run(
        Command::new(rustc).args(flags).arg(dir.join("case.rs")).arg("-o").arg(&binary),
        timeout,
    );
    if !compile.successful() {
        return BuildRun { compile, execution: None, words: None, observation_error: Some("Build failed or output exceeded the capture limit".into()) };
    }
    let execution = Capture::run(&mut Command::new(&binary), timeout);
    let (words, observation_error) = match execution.words(count) {
        Ok(words) => (Some(words), None),
        Err(error) => (None, Some(format!("{error:#}"))),
    };
    BuildRun { compile, execution: Some(execution), words, observation_error }
}

pub(super) fn check_pair(out: &Path, manifest: &Manifest, variant_model: &[u64]) -> Result<&'static str> {
    let settings = &manifest.settings;
    let frozen = &manifest.frozen;
    let timeout = Duration::from_millis(settings.timeout_ms);
    let identity = tool_identity(&settings.rustc, &["-vV"], timeout);
    write_json(&out.join("tools.json"), &json!({"rustc": identity}))?;
    let Some(path) = identity["path"].as_str().filter(|_| {
        identity["version"]["status"] == "success" && identity["blake3"].is_string()
    }) else { return Ok("unavailable_compiler") };
    let path = Path::new(path);
    let count = frozen.expected.len();
    let original_dir = out.join("original");
    let variant_dir = out.join("variant");
    let original_ref = compile_run(path, &settings.reference_flags, &original_dir, "reference", timeout, count);
    let variant_ref = compile_run(path, &settings.reference_flags, &variant_dir, "reference", timeout, count);
    let original = compile_run(path, &settings.candidate_flags, &original_dir, "candidate", timeout, count);
    let variant = compile_run(path, &settings.candidate_flags, &variant_dir, "candidate", timeout, count);

    let original_ref_diff = original_ref.words.as_ref().and_then(|words| compare(&frozen.expected, words, frozen));
    let variant_ref_diff = variant_ref.words.as_ref().and_then(|words| compare(variant_model, words, frozen));
    let reference_pair_diff = original_ref.words.as_deref().zip(variant_ref.words.as_deref())
        .and_then(|(left, right)| compare(left, right, frozen));
    let references_ok = original_ref.words.is_some() && variant_ref.words.is_some()
        && original_ref_diff.is_none() && variant_ref_diff.is_none();
    let mut injected = None;
    if references_ok
        && manifest.control == Control::BufferOnly
        && let (Some(original), Some(words)) = (&original.words, &variant.words)
        && original == &frozen.expected
        && words.as_slice() == variant_model
    {
        // The final word of the final row is a buffer word. Preserve the raw output.
        let mut words = words.clone();
        words[count - 1] ^= 1;
        injected = Some(words);
    }
    let variant_words = injected.as_deref().or(variant.words.as_deref());
    let original_diff = original.words.as_deref().and_then(|words| compare(&frozen.expected, words, frozen));
    let raw_variant_diff = variant.words.as_deref().and_then(|words| compare(variant_model, words, frozen));
    let injected_diff = injected.as_deref().and_then(|words| compare(variant_model, words, frozen));
    let variant_diff = injected_diff.as_ref().or(raw_variant_diff.as_ref());
    let pair_diff = original.words.as_deref().zip(variant_words).and_then(|(left, right)| compare(left, right, frozen));
    let status = if !references_ok {
        "unusable_reference"
    } else if original.words.is_none() || variant.words.is_none() {
        "unusable_compilation"
    } else if injected.is_some() {
        "synthetic_buffer_discrepancy"
    } else if original_diff.is_some() || variant_diff.is_some() || pair_diff.is_some() {
        "compiled_discrepancy"
    } else {
        "frozen_agreement"
    };
    write_json(&out.join("compiled.json"), &json!({
        "status": status,
        "original": {
            "reference": original_ref,
            "candidate": original,
            "reference_vs_model": original_ref_diff,
            "candidate_vs_model": original_diff,
        },
        "variant": {
            "reference": variant_ref,
            "candidate": variant,
            "reference_vs_model": variant_ref_diff,
            "candidate_vs_model": variant_diff,
            "raw_candidate_vs_model": raw_variant_diff,
            "injected_buffer_control_words": injected,
        },
        "original_vs_variant_reference": reference_pair_diff,
        "original_vs_variant_candidate": pair_diff,
    }))?;
    Ok(status)
}
