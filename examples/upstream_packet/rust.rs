use super::*;
use compiler_lab::validation::regression::{preserves_assertion, preserves_ice};

fn admitted_flags(values: &[String]) -> bool {
    let mut rest = values;
    while let Some((flag, tail)) = rest.split_first() {
        rest = tail;
        if matches!(flag.as_str(), "--edition=2021" | "--edition=2024") {
            continue;
        }
        let opt = if *flag == "-C" {
            let Some((next, tail)) = rest.split_first() else {
                return false;
            };
            rest = tail;
            next.as_str()
        } else if let Some(opt) = flag.strip_prefix("-C") {
            opt
        } else {
            return false;
        };
        if !matches!(opt, "opt-level=0" | "opt-level=1" | "opt-level=2" | "opt-level=3" | "opt-level=s" | "opt-level=z") {
            return false;
        }
    }
    true
}

/// The self-comparison isolates an environment failure from a different panic.
fn ice_rejection(build: &ProcessOutput, diagnostic: &str, exit: Option<i32>) -> Option<&'static str> {
    if process_passed(build) {
        return Some("The candidate build succeeds, so the candidate is fixed");
    }
    if build.exit_code != exit
        || !(build.stderr.contains("internal compiler error")
            || build.stderr.contains("panicked at"))
    {
        return Some("The candidate build does not fail with the selected internal compiler error");
    }
    if !preserves_ice(build, &build.stderr, exit) {
        return Some("The candidate build reports an environment failure");
    }
    if !preserves_ice(build, diagnostic, exit) {
        return Some("The candidate build reports a different panic");
    }
    None
}

pub(super) fn verify(request: &Verify, dir: &Path, evidence: &mut Evidence) -> Result<Draft> {
    if !request.trust_rust_source {
        return Err(unsupported("Local Rust compilation and execution need --trust-rust-source"));
    }
    let root = &request.evidence;
    let report = evidence.json(root, "report.json")?;
    let predicate = evidence.json(root, "predicate.json")?;
    let assertion = match text(&predicate["kind"])? {
        "assertion" => true,
        "ice" => false,
        _ => return Err(unsupported("The Rust predicate is not a standalone assertion or ICE")),
    };
    if !predicate["exact"].is_null() || !report["request"]["bundle"].is_null() {
        return Err(unsupported("Select a standalone Rust source without external build inputs"));
    }
    ensure!(report["schema"] == 1 && predicate["schema"] == 1 && report["passed"] == true
        && report["outcome"] == "pass" && report["standalone_supported"] == true
        && report["standalone_reproduced"] == true && report["original_reproduced"] == true,
        "The old regression report does not pass its standalone check");
    let diagnostic = text(&predicate["diagnostic"])?;
    let exit = predicate["expected_exit"].as_i64().and_then(|n| i32::try_from(n).ok());
    // An ICE predicate can omit the exit code. The selected contract still requires 101.
    let exit = if assertion { exit } else { exit.or(Some(101)) };
    ensure!(!diagnostic.trim().is_empty() && exit == Some(101)
        && report["request"]["diagnostic"] == diagnostic, "The Rust predicate is not bound");
    let args: Vec<String> = serde_json::from_value(predicate["args"].clone())?;
    if !admitted_flags(&args) || report["request"]["rustc_args"] != json!(args) {
        return Err(unsupported("Only explicit Rust edition and optimization settings are supported"));
    }
    let source = evidence.input(root, "regression.rs")?;
    ensure!(source == evidence.input(root, "original/source.rs")?, "The standalone source differs from the original bytes");
    let own = &report["standalone"]["compiler"];
    let roles = ["original", "standalone"];
    let retained = roles.map(|role| process(&report[role]["build"]));
    let [first, standalone] = retained;
    let retained = [first?, standalone?];
    for (role, build) in roles.into_iter().zip(&retained) {
        let item = &report[role];
        let matched = if assertion {
            preserves_assertion(build, &process(&item["execution"])?, diagnostic, exit)
        } else {
            item["execution"].is_null() && preserves_ice(build, diagnostic, exit)
        };
        ensure!(item["compiler"] == *own && item["reproduced"] == true && matched,
            "The retained {role} result does not match the selected predicate");
    }
    let candidate = Tool::open(request.candidate_tool.as_deref(), "candidate rustc").map_err(unavailable)?;
    let reference = Tool::open(request.reference_tool.as_deref(), "reference rustc").map_err(unavailable)?;
    let timeout = Duration::from_millis(request.timeout_ms);
    ensure!(own["rustc_blake3"] == candidate.hash && candidate.hash != reference.hash, "Rust compiler identities do not match the selected roles");
    let version = candidate.probe(&["-vV"], dir, timeout, "candidate", evidence)?;
    let baseline = reference.probe(&["-vV"], dir, timeout, "reference", evidence)?;
    ensure!(version.trim() == text(&own["version"])?.trim(), "The candidate version changed");
    let host = version.lines().find_map(|line| line.strip_prefix("host: ")).context("Rust version does not identify the target")?;
    ensure!(baseline.lines().any(|line| line.strip_prefix("host: ") == Some(host)), "The reference target differs");
    let argv: Vec<String> = std::iter::once("regression.rs".to_owned()).chain(args)
        .chain(["-o".to_owned(), "program".to_owned()]).collect();
    let build_options = || BuildOptions { args: &argv, timeout, execute: assertion };
    let (build, run) = build_run(evidence, "reference", &dir.join("reference"), ("regression.rs", &source), &reference, build_options())?;
    ensure!(process_passed(&build) && (!assertion || run.as_ref().is_some_and(process_passed)), "The reference does not pass the selected check");
    ensure!(assertion || run.is_none(), "The ICE reference must not execute the program");
    for (role, before) in roles.into_iter().zip(&retained) {
        let (build, run) = build_run(evidence, role, &dir.join(role), ("regression.rs", &source), &candidate, build_options())?;
        if assertion {
            ensure!(run.as_ref().is_some_and(|run| preserves_assertion(&build, run, diagnostic, exit)),
                "The fresh {role} result does not match the selected assertion");
        } else {
            ensure!(run.is_none(), "The ICE check must not execute the program");
            if let Some(reason) = ice_rejection(&build, diagnostic, exit) {
                bail!("{role}: {reason}.");
            }
            ensure!(preserves_ice(&build, &before.stderr, exit)
                && preserves_ice(before, &build.stderr, exit),
                "{role}: The fresh candidate panic differs from the retained panic");
        }
    }
    let (title, execute, behavior) = if assertion {
        ("Rust runtime assertion differs by compiler version", "\n./program", "The reference program exits 0. The candidate program exits 101 with this assertion:")
    } else {
        ("Rust internal compiler error differs by compiler version", "", "The reference build exits 0. The candidate build exits 101 with this diagnostic:")
    };
    let body = format!("{title}\n\nCompile the reviewed regression.rs from a new directory.\n\nReference:\n{}{execute}\n\nCandidate (remove program before the build):\n{}{execute}\n\n{behavior}\n{diagnostic:?}\nTarget: {host}\n\nReference rustc:\n{}\nReference BLAKE3: {}\n\nCandidate rustc:\n{}\nCandidate BLAKE3: {}\n\nThe reference passed. Two fresh candidate checks matched the selected predicate.\n", command_line("REFERENCE_RUSTC", &argv), command_line("RUSTC", &argv), baseline.trim(), reference.hash, version.trim(), candidate.hash);
    Ok(Draft { source: "regression.rs", bytes: source, text: body, control: request.control || report["control"] == true || candidate.script || reference.script })
}

#[cfg(test)]
mod tests {
    use super::{admitted_flags, ice_rejection};
    use compiler_lab::process::{ProcessOutput, ProcessStatus, ProcessTermination};

    fn build(status: ProcessStatus, exit_code: Option<i32>, stderr: &str) -> ProcessOutput {
        ProcessOutput {
            status,
            exit_code,
            termination: ProcessTermination::exit(exit_code.unwrap_or(0)),
            stdout: String::new(),
            stderr: stderr.to_owned(),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            peak_group_rss_bytes: None,
            elapsed_ms: 0,
        }
    }

    #[test]
    fn refuses_reading_standalone_flags_from_external_files() {
        assert!(admitted_flags(&["--edition=2024".into(), "-C".into(), "opt-level=2".into()]));
        assert!(admitted_flags(&["-Copt-level=z".into(), "-C".into(), "opt-level=s".into()]));
        for flag in ["@options", "--extern", "-Clink-arg=-L/tmp", "-C", "--sysroot", "--edition=2018", "-Copt-level=4"] {
            assert!(!admitted_flags(&[flag.into()]));
        }
        assert!(!admitted_flags(&["-C".into(), "debuginfo=2".into()]));
        assert!(!admitted_flags(&["-C".into(), "opt-level=2".into(), "--extern=x".into()]));
    }

    #[test]
    fn rejects_each_unrelated_ice_outcome() {
        let diagnostic = "thread 'main' panicked at compiler/rustc_x/src/lib.rs:1:1:\ninternal compiler error: selected";
        let different = "thread 'main' panicked at compiler/rustc_y/src/lib.rs:2:2:\ninternal compiler error: other";
        let environment = "thread 'main' panicked at compiler/rustc_x/src/lib.rs:1:1:\ninternal compiler error: selected\nNo such file or directory";
        assert_eq!(ice_rejection(&build(ProcessStatus::Success, Some(0), ""), diagnostic, Some(101)),
            Some("The candidate build succeeds, so the candidate is fixed"));
        assert_eq!(ice_rejection(&build(ProcessStatus::Failure, Some(1), "error: expected expression"), diagnostic, Some(101)),
            Some("The candidate build does not fail with the selected internal compiler error"));
        assert_eq!(ice_rejection(&build(ProcessStatus::Timeout, None, "No such file or directory"), diagnostic, Some(101)),
            Some("The candidate build does not fail with the selected internal compiler error"));
        assert_eq!(ice_rejection(&build(ProcessStatus::Failure, Some(101), environment), diagnostic, Some(101)),
            Some("The candidate build reports an environment failure"));
        assert_eq!(ice_rejection(&build(ProcessStatus::Failure, Some(101), different), diagnostic, Some(101)),
            Some("The candidate build reports a different panic"));
        assert_eq!(ice_rejection(&build(ProcessStatus::Failure, Some(101), diagnostic), diagnostic, Some(101)), None);
    }
}
