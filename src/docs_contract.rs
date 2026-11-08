//! Compare the documented defaults with the command that clap parses.
//!
//! The tests read `docs/cli-reference.md` at run time. An `include_str!` there would
//! enter the build-input copy set, and the fixtures copy `src` without `docs`.

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use std::collections::BTreeMap;

    /// Each documented default must match the default that the run command parses.
    #[test]
    fn documented_defaults_match_the_run_command() {
        let text = reference();
        let documented = documented_defaults(&text);
        // Name a few rows so a parse failure cannot pass through a length check.
        for flag in ["--cases", "--size", "--lane", "--toolchain", "--leanc"] {
            assert!(
                documented.contains_key(flag),
                "The reference table must list {flag}"
            );
        }
        let command = crate::Cli::command();
        let run = command
            .get_subcommands()
            .find(|sub| sub.get_name() == "run")
            .expect("The run subcommand exists");
        let mut mismatches = Vec::new();
        for (flag, value) in documented {
            let Some(argument) = run
                .get_arguments()
                .find(|argument| argument.get_long() == Some(flag.trim_start_matches("--")))
            else {
                continue;
            };
            let Some(actual) = argument.get_default_values().first() else {
                continue;
            };
            if actual.to_string_lossy() != value {
                mismatches.push(format!("{flag}: docs {value}, cli {actual:?}"));
            }
        }
        assert!(
            mismatches.is_empty(),
            "Documented defaults differ from the CLI: {mismatches:?}"
        );
    }

    /// The timeout table must match each command that exposes the option.
    #[test]
    fn documented_timeout_defaults_match_the_commands() {
        let text = reference();
        let documented = documented_timeouts(&text);
        // A silent parse failure would make this test pass, so name every expected command.
        let covered: Vec<&str> = documented
            .iter()
            .flat_map(|(names, _)| names.clone())
            .collect();
        for expected in ["run", "guided", "self-test", "benchmark"] {
            assert!(
                covered.contains(&expected),
                "The timeout table must list {expected}. Found {covered:?}"
            );
        }
        let command = crate::Cli::command();
        let mut mismatches = Vec::new();
        for (names, value) in documented {
            for name in names {
                let Some(sub) = command.get_subcommands().find(|sub| sub.get_name() == name) else {
                    continue;
                };
                let Some(argument) = sub
                    .get_arguments()
                    .find(|argument| argument.get_long() == Some("timeout-ms"))
                else {
                    continue;
                };
                let Some(actual) = argument.get_default_values().first() else {
                    continue;
                };
                if actual.to_string_lossy() != value {
                    mismatches.push(format!("{name}: docs {value}, cli {actual:?}"));
                }
            }
        }
        assert!(
            mismatches.is_empty(),
            "Documented timeouts differ from the CLI: {mismatches:?}"
        );
    }

    /// Each documented storage default must match every command that exposes the option.
    #[test]
    fn documented_storage_defaults_match_the_commands() {
        let text = workflows();
        let documented = documented_storage(&text);
        // Name each row, because a silent parse failure would look like agreement.
        for flag in ["--max-storage-mib", "--min-free-mib"] {
            assert!(
                documented.contains_key(flag),
                "The storage table must list {flag}"
            );
        }
        let command = crate::Cli::command();
        let mut compared = 0;
        let mut mismatches = Vec::new();
        for (flag, value) in documented {
            for sub in command.get_subcommands() {
                let Some(argument) = sub
                    .get_arguments()
                    .find(|argument| argument.get_long() == Some(flag.trim_start_matches("--")))
                else {
                    continue;
                };
                let Some(actual) = argument.get_default_values().first() else {
                    continue;
                };
                compared += 1;
                if actual.to_string_lossy() != value {
                    mismatches.push(format!(
                        "{} {flag}: docs {value}, cli {actual:?}",
                        sub.get_name()
                    ));
                }
            }
        }
        assert!(
            compared > 10,
            "The storage options cover several commands, saw {compared}"
        );
        assert!(
            mismatches.is_empty(),
            "Documented storage defaults differ from the CLI: {mismatches:?}"
        );
    }

    /// The reference says that guided and coverage share the run case count.
    #[test]
    fn guided_and_coverage_share_the_run_case_count() {
        let text = reference();
        assert!(
            text.contains(
                "`coverage` and `guided` use the same case-count default and range as `run`"
            ),
            "The case-count sentence must stay in the reference"
        );
        let command = crate::Cli::command();
        let cases = |name: &str| {
            command
                .get_subcommands()
                .find(|sub| sub.get_name() == name)
                .and_then(|sub| {
                    sub.get_arguments()
                        .find(|argument| argument.get_long() == Some("cases"))
                })
                .and_then(|argument| argument.get_default_values().first().cloned())
                .map(|value| value.to_string_lossy().into_owned())
        };
        let reference = cases("run");
        assert!(reference.is_some(), "The run command exposes --cases");
        for name in ["guided", "coverage"] {
            assert_eq!(
                cases(name),
                reference,
                "{name} must keep the run case-count default"
            );
        }
    }

    /// The repair acceptance table must list every checked property.
    #[test]
    fn repair_acceptance_table_lists_every_property() {
        let text = validation();
        assert!(
            text.contains("### Repair acceptance protocol"),
            "The repair section must stay in the validation guide"
        );
        for property in [
            "AcceptedRequiresFrozenClaims",
            "AcceptedRequiresExecutablePolicy",
            "AcceptedRequiresCandidateIdentity",
            "AcceptedRequiresBothVerifiers",
            "AcceptedRequiresAssumptionAudit",
            "EventuallyDecides",
        ] {
            assert!(
                text.contains(&format!("| `{property}` |")),
                "The acceptance table must list {property}"
            );
        }
    }

    /// The source-fuzz defaults in the validation guide must match the campaign.
    #[test]
    fn documented_source_fuzz_defaults_match_the_campaign() {
        let text = validation();
        let documented = documented_source_fuzz(&text);
        for flag in ["--trials", "--seed", "--max-source-bytes", "--reduce-steps"] {
            assert!(
                documented.contains_key(flag),
                "The guide must name the default of {flag}"
            );
        }
        let command = crate::Cli::command();
        let campaign = command
            .get_subcommands()
            .find(|sub| sub.get_name() == "validate")
            .and_then(|sub| {
                sub.get_subcommands()
                    .find(|sub| sub.get_name() == "source-fuzz")
            })
            .and_then(|sub| {
                sub.get_subcommands()
                    .find(|sub| sub.get_name() == "campaign")
            })
            .expect("The source-fuzz campaign exists");
        let mut mismatches = Vec::new();
        for (flag, value) in documented {
            let Some(argument) = campaign
                .get_arguments()
                .find(|argument| argument.get_long() == Some(flag.trim_start_matches("--")))
            else {
                mismatches.push(format!("{flag}: the campaign does not expose it"));
                continue;
            };
            let Some(actual) = argument.get_default_values().first() else {
                mismatches.push(format!("{flag}: the campaign has no default"));
                continue;
            };
            if actual.to_string_lossy().replace('_', "") != value {
                mismatches.push(format!("{flag}: docs {value}, cli {actual:?}"));
            }
        }
        assert!(
            mismatches.is_empty(),
            "Documented source-fuzz defaults differ from the CLI: {mismatches:?}"
        );
    }

    /// Every lane that the CLI accepts must have a table row, and every row must parse.
    #[test]
    fn the_lane_table_lists_every_lane() {
        let text = workflows();
        let documented = documented_lanes(&text);
        assert!(
            documented.len() > 15,
            "The table needs every lane, saw {documented:?}"
        );
        for expected in [
            "clif", "rust", "verilog", "datalog", "prolog", "chicken", "lean", "all",
        ] {
            assert!(
                documented.contains(expected),
                "The lane table must list {expected}"
            );
        }
        let command = crate::Cli::command();
        let argument = command
            .get_subcommands()
            .find(|sub| sub.get_name() == "run")
            .and_then(|sub| {
                sub.get_arguments()
                    .find(|argument| argument.get_long() == Some("lane"))
            })
            .expect("The run command exposes --lane");
        let accepted: Vec<String> = argument
            .get_possible_values()
            .into_iter()
            .map(|value| value.get_name().to_owned())
            .collect();
        let mut missing: Vec<&String> = accepted
            .iter()
            .filter(|lane| !documented.contains(*lane))
            .collect();
        let unknown: Vec<&String> = documented
            .iter()
            .filter(|lane| !accepted.contains(*lane))
            .collect();
        missing.sort();
        assert!(
            missing.is_empty() && unknown.is_empty(),
            "The lane table and the CLI differ: missing {missing:?}, unknown {unknown:?}"
        );
    }

    /// Every flag in the reference must exist somewhere in the command tree.
    #[test]
    fn documented_flags_exist_in_the_command_tree() {
        let text = reference();
        let documented = documented_flags(&text);
        assert!(
            documented.len() > 30,
            "The reference names many flags, saw {documented:?}"
        );
        let mut known = std::collections::BTreeSet::new();
        collect_flags(&crate::Cli::command(), &mut known);
        // Clap generates `--help` without an argument entry, so accept it directly.
        known.insert("--help".to_owned());
        // Nested options such as `--trials` belong to an action, so the tree supplies them.
        let missing: Vec<&String> = documented
            .iter()
            .filter(|flag| !known.contains(*flag))
            .collect();
        assert!(
            missing.is_empty(),
            "The reference names absent flags: {missing:?}"
        );
    }

    /// The reference and the CLI must agree on the Rust backend values.
    #[test]
    fn documented_rust_backends_match_the_cli() {
        let text = reference();
        let line = text
            .lines()
            .find(|line| line.contains("`run --rust-backend` accepts"))
            .expect("The reference names the Rust backends");
        let tail = line
            .split_once("accepts")
            .map(|(_, tail)| tail)
            .expect("The sentence says accepts");
        let documented: Vec<&str> = tail
            .split('`')
            .filter(|value| {
                value
                    .chars()
                    .all(|character| character.is_ascii_lowercase() || character == '-')
            })
            .filter(|value| !value.is_empty())
            .collect();
        assert_eq!(
            documented.len(),
            4,
            "The reference must name four Rust backends, saw {documented:?}"
        );
        let command = crate::Cli::command();
        let argument = command
            .get_subcommands()
            .find(|sub| sub.get_name() == "run")
            .and_then(|sub| {
                sub.get_arguments()
                    .find(|argument| argument.get_long() == Some("rust-backend"))
            })
            .expect("The run command exposes --rust-backend");
        let accepted: Vec<String> = argument
            .get_possible_values()
            .into_iter()
            .map(|value| value.get_name().to_owned())
            .collect();
        let mut missing: Vec<&&str> = documented
            .iter()
            .filter(|value| !accepted.iter().any(|name| name == *value))
            .collect();
        missing.sort();
        assert!(
            missing.is_empty(),
            "The reference names absent Rust backends: {missing:?}"
        );
    }

    /// The documented failure control keeps one unavailable observation and replay.
    #[test]
    fn the_documented_failure_control_keeps_an_unavailable_observation() {
        let directory = tempfile::tempdir().expect("A temporary directory");
        // The path arrives at run time, because this file is a module of the binary itself.
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let binary = std::path::PathBuf::from(binary);
        assert!(
            binary.exists(),
            "Build the CLI before this test, because it drives {binary:?}"
        );
        let campaign = directory.path().join("campaign");
        let run = std::process::Command::new(&binary)
            .args([
                "run",
                "--lane",
                "c",
                "--c-compiler",
                directory.path().join("missing-cc").to_str().unwrap(),
                "--cases",
                "1",
                "--seed",
                "1",
                "--size",
                "3",
                "--out",
                campaign.to_str().unwrap(),
            ])
            .output()
            .expect("The run command starts");
        assert_eq!(run.status.code(), Some(1), "The control run returns 1");
        let report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(campaign.join("campaign.json")).unwrap())
                .unwrap();
        let observations = report["results"][0]["observations"].as_array().unwrap();
        assert!(
            observations
                .iter()
                .any(|observation| observation["outcome"] == "unavailable"),
            "The control records an unavailable observation"
        );
        assert!(
            !observations
                .iter()
                .any(|observation| observation["backend"] == "c-o2"),
            "No O2 candidate runs without a valid O0 reference"
        );
        let replay = directory.path().join("replay");
        let status = std::process::Command::new(&binary)
            .args([
                "replay",
                campaign
                    .join("failures/case-000000-seed-1")
                    .to_str()
                    .unwrap(),
                "--out",
                replay.to_str().unwrap(),
            ])
            .status()
            .expect("The replay command starts");
        assert_eq!(status.code(), Some(1), "The replay returns 1");
        let replayed: serde_json::Value =
            serde_json::from_slice(&std::fs::read(replay.join("report.json")).unwrap()).unwrap();
        assert!(
            replayed["observations"]
                .as_array()
                .unwrap()
                .iter()
                .all(|observation| observation["outcome"] == "unavailable"),
            "The replay keeps the unavailable outcome"
        );
    }

    /// The documented fixnum control must disagree with the model when CHICKEN exists.
    #[test]
    #[cfg(unix)]
    fn the_documented_fixnum_control_disagrees_with_the_model() {
        if compiler_lab::validation::find_tool("csc").is_err()
            || compiler_lab::validation::find_tool("csi").is_err()
        {
            // A machine without CHICKEN cannot exercise the control at all.
            return;
        }
        let directory = tempfile::tempdir().expect("A temporary directory");
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let output = std::process::Command::new(&binary)
            .args([
                "run",
                "--lane",
                "chicken",
                "--cases",
                "1",
                "--size",
                "6",
                "--chicken-inject-fixnum-arithmetic",
                "--out",
                directory.path().join("chicken").to_str().unwrap(),
            ])
            .output()
            .expect("The run command starts");
        assert_eq!(output.status.code(), Some(1), "The control run returns 1");
        let report: serde_json::Value = serde_json::from_slice(
            &std::fs::read(directory.path().join("chicken/campaign.json")).unwrap(),
        )
        .unwrap();
        let observations = report["results"][0]["observations"].as_array().unwrap();
        let control = observations
            .iter()
            .find(|observation| observation["backend"] == "chicken-O3-fixnum")
            .expect("The control adds a fourth backend");
        assert_eq!(control["outcome"], "oracle_disagreement");
        assert_eq!(
            observations
                .iter()
                .filter(|observation| observation["outcome"] == "pass")
                .count(),
            3,
            "The other three backends keep the oracle comparison"
        );
    }

    /// Every run option must appear in the reference.
    #[test]
    fn every_run_option_appears_in_the_reference() {
        let text = reference();
        let mut documented = documented_flags(&text);
        // The reference writes `run --rust-backend`, so collect that word form too.
        documented.insert("--rust-backend".to_owned());
        let command = crate::Cli::command();
        let run = command
            .get_subcommands()
            .find(|sub| sub.get_name() == "run")
            .expect("The run subcommand exists");
        let mut missing: Vec<String> = run
            .get_arguments()
            .filter_map(|argument| argument.get_long())
            .map(|long| format!("--{long}"))
            .filter(|flag| !documented.contains(flag))
            .collect();
        missing.sort();
        assert!(
            missing.is_empty(),
            "The reference does not name run options: {missing:?}"
        );
    }

    /// The documented timeout bounds must match the parser, without starting a run.
    #[test]
    fn documented_timeout_bounds_match_the_parser() {
        let text = reference();
        assert!(
            text.contains("`--timeout-ms` accepts `1` through `3600000` milliseconds"),
            "The reference must state the timeout bounds"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        for (value, accepted) in [
            ("0", false),
            ("1", true),
            ("3600000", true),
            ("3600001", false),
        ] {
            // The accepted values would start a run, so check only the parse result.
            let directory = tempfile::tempdir().expect("A temporary directory");
            let finished = std::process::Command::new(&binary)
                .args([
                    "run",
                    "--timeout-ms",
                    value,
                    "--lane",
                    "clif",
                    "--cases",
                    "1",
                ])
                .arg("--out")
                .arg(directory.path().join("run"))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .output()
                .expect("The run command starts");
            assert!(
                !(finished.status.code() == Some(2) && accepted),
                "The parser rejected {value}: {}",
                String::from_utf8_lossy(&finished.stderr)
            );
            let rejected = finished.status.code() == Some(2);
            assert_eq!(
                rejected,
                !accepted,
                "The parser must {} the bound {value}",
                if accepted { "accept" } else { "reject" }
            );
        }
    }

    /// The documented seed range must accept the largest unsigned value.
    #[test]
    fn documented_seed_bounds_match_the_parser() {
        let text = reference();
        assert!(
            text.contains("`0` through `18446744073709551615`"),
            "The reference must state the seed range"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        for (value, accepted) in [
            ("18446744073709551615", true),
            ("18446744073709551616", false),
        ] {
            let directory = tempfile::tempdir().expect("A temporary directory");
            let finished = std::process::Command::new(&binary)
                .args(["run", "--seed", value, "--lane", "clif", "--cases", "1"])
                .arg("--timeout-ms")
                .arg("1")
                .arg("--out")
                .arg(directory.path().join("run"))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .output()
                .expect("The run command starts");
            assert!(
                !(finished.status.code() == Some(2) && accepted),
                "The parser rejected seed {value}: {}",
                String::from_utf8_lossy(&finished.stderr)
            );
        }
    }

    /// The documented size range must match the parser at both ends.
    #[test]
    fn documented_size_bounds_match_the_parser() {
        let text = reference();
        assert!(
            text.contains("`3` through `256` generated instructions"),
            "The reference must state the size range"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let parse = |value: &str| {
            let directory = tempfile::tempdir().expect("A temporary directory");
            std::process::Command::new(&binary)
                .args(["run", "--size", value, "--cases", "1", "--timeout-ms", "1"])
                .arg("--out")
                .arg(directory.path().join("run"))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .expect("The run command starts")
                .code()
        };
        // A rejected size parses to exit 2 before any case runs.
        for (value, rejected) in [("2", true), ("3", false), ("256", false), ("257", true)] {
            assert_eq!(
                parse(value) == Some(2),
                rejected,
                "The parser disagrees on size {value}"
            );
        }
    }

    /// The documented case range must reject both ends and accept the lowest count.
    #[test]
    fn documented_case_bounds_match_the_parser() {
        let text = reference();
        assert!(
            text.contains("`1` through `100000` generated cases"),
            "The reference must state the case range"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        // The largest accepted count would run 100000 cases, so this test omits it.
        for (value, rejected) in [("0", true), ("1", false), ("100001", true)] {
            let directory = tempfile::tempdir().expect("A temporary directory");
            let status = std::process::Command::new(&binary)
                .args([
                    "run",
                    "--cases",
                    value,
                    "--lane",
                    "clif",
                    "--timeout-ms",
                    "1",
                ])
                .arg("--out")
                .arg(directory.path().join("run"))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .expect("The run command starts");
            assert_eq!(
                status.code() == Some(2),
                rejected,
                "The parser disagrees on {value} cases"
            );
        }
    }

    /// Return the CLI reference text.
    fn reference() -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md");
        std::fs::read_to_string(path).expect("The CLI reference reads")
    }

    fn validation() -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md");
        std::fs::read_to_string(path).expect("The validation guide reads")
    }

    fn workflows() -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md");
        std::fs::read_to_string(path).expect("The workflow guide reads")
    }

    fn collect_flags(command: &clap::Command, found: &mut std::collections::BTreeSet<String>) {
        for argument in command.get_arguments() {
            if let Some(long) = argument.get_long() {
                found.insert(format!("--{long}"));
            }
        }
        for sub in command.get_subcommands() {
            collect_flags(sub, found);
        }
    }

    fn documented_flags(text: &str) -> std::collections::BTreeSet<String> {
        let mut found = std::collections::BTreeSet::new();
        for chunk in text.split('`') {
            let Some(flag) = chunk.strip_prefix("--") else {
                continue;
            };
            if flag
                .chars()
                .all(|character| character.is_ascii_lowercase() || character == '-')
            {
                found.insert(format!("--{flag}"));
            }
        }
        found
    }

    fn documented_lanes(text: &str) -> std::collections::BTreeSet<String> {
        let mut found = std::collections::BTreeSet::new();
        // Other tables share the document, so start only after the lane header.
        let Some(header) = text.find("| Lane | Reference | Candidates |") else {
            return found;
        };
        for line in text[header..].lines().skip(2) {
            if !line.starts_with('|') {
                break;
            }
            let mut fields = line.split('|').map(str::trim);
            let _ = fields.next();
            let Some(name) = fields.next() else { continue };
            let Some(name) = name
                .strip_prefix('`')
                .and_then(|name| name.strip_suffix('`'))
            else {
                continue;
            };
            if !name.is_empty() && !name.contains(' ') {
                found.insert(name.to_owned());
            }
        }
        found
    }

    fn documented_source_fuzz(text: &str) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        for line in text.lines() {
            let mut rest = line;
            // One line can name several flags, so walk each "defaults to" phrase.
            while let Some((before, after)) = rest.split_once("defaults to ") {
                let trimmed = after.trim_start_matches('`');
                let value: String = trimmed
                    .chars()
                    .take_while(|character| character.is_ascii_digit() || *character == ',')
                    .filter(|character| *character != ',')
                    .collect();
                // A prose default such as "zero" must match the numeric CLI default.
                let value = if value.is_empty() && trimmed.starts_with("zero") {
                    "0".to_owned()
                } else {
                    value
                };
                if let Some(open) = before.rfind("`--") {
                    // Take the text up to the closing backtick, because prose can follow it.
                    let tail = &before[open + 1..];
                    let flag = tail.split('`').next().unwrap_or_default().trim();
                    if flag.starts_with("--") && !flag.contains(' ') && !value.is_empty() {
                        found.insert(flag.to_owned(), value);
                    }
                }
                rest = after;
            }
        }
        found
    }

    fn documented_storage(text: &str) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        for line in text.lines() {
            let mut fields = line.split('|').map(str::trim);
            let _ = fields.next();
            let Some(flag) = fields.next() else { continue };
            let Some(value) = fields.next() else { continue };
            let flag = flag.trim_matches('`');
            let value = value.trim_matches('`');
            let Some(number) = value.split_whitespace().next() else {
                continue;
            };
            // Only the two storage rows carry a byte count and a unit.
            if flag.starts_with("--") && number.chars().all(|character| character.is_ascii_digit())
            {
                found.insert(flag.to_owned(), number.to_owned());
            }
        }
        found
    }

    fn documented_timeouts(text: &str) -> Vec<(Vec<&'static str>, String)> {
        let mut found = Vec::new();
        for line in text.lines() {
            let mut fields = line.split('|').map(str::trim);
            let _ = fields.next();
            let (Some(names), Some(value)) = (fields.next(), fields.next()) else {
                continue;
            };
            let value = value.trim_matches('`');
            if !value.chars().all(|character| character.is_ascii_digit()) || value.is_empty() {
                continue;
            }
            let mut commands = Vec::new();
            for raw in names.split(',') {
                let name = raw.trim().trim_matches('`');
                if ["run", "guided", "self-test", "benchmark"].contains(&name) {
                    commands.push(match name {
                        "run" => "run",
                        "guided" => "guided",
                        "self-test" => "self-test",
                        "benchmark" => "benchmark",
                        _ => unreachable!(),
                    });
                }
            }
            if !commands.is_empty() {
                found.push((commands, value.to_owned()));
            }
        }
        found
    }

    fn documented_defaults(text: &str) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        for line in text.lines() {
            let mut fields = line.split('|').map(str::trim);
            let _ = fields.next();
            let Some(flag) = fields.next() else { continue };
            let Some(value) = fields.next() else { continue };
            let flag = flag.trim_matches('`');
            let value = value.trim_matches('`');
            // The table uses one-word literals for defaults, and prose for flags.
            if flag.starts_with("--") && !value.contains(' ') && !value.is_empty() {
                found.insert(flag.to_owned(), value.to_owned());
            }
        }
        found
    }
}
