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
        let linker_tool = std::process::Command::new("install_name_tool").output();
        let linker_tool_works = linker_tool
            .is_ok_and(|output| !String::from_utf8_lossy(&output.stderr).contains("not found"));
        if compiler_lab::validation::find_tool("csc").is_err()
            || compiler_lab::validation::find_tool("csi").is_err()
            || !linker_tool_works
        {
            // A machine without a usable CHICKEN toolchain cannot exercise the control.
            return;
        }
        let pinned =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".tools/lane-tools/chicken/bin");
        let fallback = std::env::var("PATH").unwrap_or_default();
        let cc_dir = compiler_lab::validation::find_tool("cc")
            .ok()
            .and_then(|tool| tool.parent().map(|dir| dir.to_owned()))
            .map(|dir| dir.display().to_string());
        let path = match (std::fs::read_dir(&pinned), cc_dir) {
            (Ok(_), Some(cc_dir)) => format!("{}:{}:{}", pinned.display(), cc_dir, fallback),
            (Ok(_), None) => format!("{}:{}", pinned.display(), fallback),
            (Err(_), Some(cc_dir)) => format!("{}:{}", cc_dir, fallback),
            (Err(_), None) => fallback,
        };
        let directory = tempfile::tempdir().expect("A temporary directory");
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let output = std::process::Command::new(&binary)
            .env("PATH", path)
            .args([
                "run",
                "--lane",
                "chicken",
                "--cases",
                "1",
                "--size",
                "6",
                "--chicken-inject-fixnum-arithmetic",
                "--timeout-ms",
                "120000",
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

    /// Every documented numeric range must agree with the parser's exit code.
    #[test]
    fn documented_numeric_bounds_match_the_parser() {
        let text = reference();
        for sentence in [
            "`--timeout-ms` accepts `1` through `3600000` milliseconds",
            "`0` through `18446744073709551615`",
            "`3` through `256` generated instructions",
            "`1` through `100000` generated cases",
        ] {
            assert!(
                text.contains(sentence),
                "The reference must state {sentence}"
            );
        }
        // The accepted case maximum would run 100000 cases, so the table stops below it.
        for (flag, value, rejected_expected) in [
            ("--timeout-ms", "0", true),
            ("--timeout-ms", "1", false),
            ("--timeout-ms", "3600000", false),
            ("--timeout-ms", "3600001", true),
            ("--seed", "18446744073709551615", false),
            ("--seed", "18446744073709551616", true),
            ("--size", "2", true),
            ("--size", "3", false),
            ("--size", "256", false),
            ("--size", "257", true),
            ("--cases", "0", true),
            ("--cases", "1", false),
            ("--cases", "100001", true),
        ] {
            let finished = parse_run(flag, value);
            let rejected = finished.status.code() == Some(2);
            assert_eq!(
                rejected,
                rejected_expected,
                "{flag} {value} parses unexpectedly: {}",
                String::from_utf8_lossy(&finished.stderr)
            );
        }
    }

    /// Run one `run` parse, with a one millisecond budget so accepted values stop fast.
    fn parse_run(flag: &str, value: &str) -> std::process::Output {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let directory = tempfile::tempdir().expect("A temporary directory");
        let mut command = std::process::Command::new(&binary);
        command.args(["run", flag, value, "--lane", "clif"]);
        // Supply only the options that the row does not set.
        if flag != "--cases" {
            command.args(["--cases", "1"]);
        }
        if flag != "--timeout-ms" {
            command.args(["--timeout-ms", "1"]);
        }
        command
            .arg("--out")
            .arg(directory.path().join("run"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output()
            .expect("The run command starts")
    }

    /// The command selection table names every validation subcommand.
    #[test]
    fn the_command_selection_table_names_every_subcommand() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        let start = text
            .find("## Command selection")
            .expect("The guide keeps the selection section");
        let end = text[start..]
            .find("## Reports")
            .map(|offset| start + offset)
            .expect("The guide keeps the reports section");
        let mut named = std::collections::BTreeSet::new();
        for line in text[start..end].lines() {
            let Some(row) = line.strip_prefix("| ") else {
                continue;
            };
            let Some((first, _)) = row.split_once(" |") else {
                continue;
            };
            if first.contains("---") || first.starts_with("Command after") {
                continue;
            }
            for (index, _) in first.match_indices('`') {
                let rest = &first[index + 1..];
                let Some(close) = rest.find('`') else {
                    continue;
                };
                let name = &rest[..close];
                if name.starts_with("--") || name.contains(' ') {
                    continue;
                }
                named.insert(name.to_owned());
            }
        }
        assert!(
            named.contains("llvm-pair") && named.contains("wasm-proof"),
            "The table parser found the named rows: {named:?}"
        );
        let command = crate::Cli::command();
        let validate = command
            .get_subcommands()
            .find(|sub| sub.get_name() == "validate")
            .expect("The CLI keeps the validate command");
        let mut missing = Vec::new();
        for sub in validate.get_subcommands() {
            let name = sub.get_name();
            if !named.contains(name) {
                missing.push(name.to_owned());
            }
        }
        assert!(
            missing.is_empty(),
            "The command selection table lacks {missing:?}"
        );
    }

    /// A missing debugger cannot satisfy the validation check.
    #[test]
    fn a_missing_debugger_reports_unavailable() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let output = std::process::Command::new(&binary)
            .args([
                "validate",
                "debugger",
                "--debugger",
                "/definitely/absent",
                "--min-free-mib",
                "64",
                "--out",
            ])
            .arg(root.path().join("out"))
            .output()
            .expect("The check runs");
        assert_eq!(
            output.status.code(),
            Some(1),
            "A missing debugger is not a pass"
        );
        let raw = std::fs::read(root.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("The report decodes");
        assert_eq!(report["outcome"], "unavailable");
        assert_eq!(report["passed"], false);
    }

    /// A missing Relax host cannot satisfy either Relax check, before any corpus is read.
    #[test]
    fn a_missing_relax_host_reports_unavailable() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let corpus = root.path().join("corpus.json");
        std::fs::write(&corpus, b"{}").expect("The corpus placeholder writes");
        // Other platforms refuse before tool access.
        let expected = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            "unavailable"
        } else {
            "unsupported"
        };
        for (command, corpus) in [("relax", None), ("relax-live", Some(&corpus))] {
            let out = root.path().join(command);
            let mut run = std::process::Command::new(&binary);
            run.args([
                "validate",
                command,
                "--host",
                "/definitely/absent/compiler-lab-relax-host",
                "--min-free-mib",
                "64",
                "--out",
            ])
            .arg(&out);
            if let Some(corpus) = corpus {
                run.arg("--corpus").arg(corpus);
            }
            let output = run.output().expect("The check runs");
            assert_eq!(
                output.status.code(),
                Some(1),
                "A missing Relax host is not a pass for {command}"
            );
            let raw = std::fs::read(out.join("report.json")).expect("The report reads");
            let report: serde_json::Value =
                serde_json::from_slice(&raw).expect("The report decodes");
            assert_eq!(report["outcome"], expected, "{command}");
            assert_eq!(report["passed"], false, "{command}");
            assert_eq!(report["schema"], 1, "{command}");
        }
    }

    /// The dataset guide names the optimization modes.
    #[test]
    fn a_dataset_rejects_an_unknown_optimization_mode() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("`--optimization` accepts `none`, `speed`, or `speed_and_size`. The default is `speed`."),
            "The guide keeps the optimization rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let output = std::process::Command::new(&binary)
            .args([
                "dataset",
                "--case",
                "case.json",
                "--optimization",
                "bogus",
                "--out",
            ])
            .arg(root.path().join("out"))
            .output()
            .expect("The dataset command starts");
        assert_eq!(
            output.status.code(),
            Some(2),
            "An unknown mode is an argument error"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("[possible values: none, speed, speed_and_size]"),
            "The error lists the modes: {stderr}"
        );
    }

    /// An unreadable dataset case file names its path.
    #[test]
    fn an_unreadable_dataset_case_names_its_path() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The CLI guide reads");
        assert!(
            text.contains("An absent or unreadable case file is an invalid argument with exit `2`"),
            "The guide keeps the dataset case rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let output = std::process::Command::new(&binary)
            .args(["dataset", "--case", "/definitely/absent", "--out"])
            .arg(root.path().join("out"))
            .output()
            .expect("The export starts");
        assert_eq!(
            output.status.code(),
            Some(2),
            "The case is an invalid argument"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The case file is absent at /definitely/absent"),
            "The error names the path: {stderr}"
        );
    }

    /// A lane without C or C++ rejects the compiler matrix.
    #[test]
    fn a_matrix_needs_a_c_lane() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The CLI guide reads");
        assert!(
            text.contains("A lane without C or C++ rejects the option"),
            "The guide keeps the matrix lane rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let output = std::process::Command::new(&binary)
            .args([
                "run",
                "--lane",
                "go",
                "--compiler-matrix",
                "--cases",
                "1",
                "--out",
            ])
            .arg(root.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(2), "The lane rejects the option");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("needs a C or C++ lane"),
            "The error names the rule"
        );
    }

    /// The lane table names the Prolog tools.
    #[test]
    fn the_prolog_lane_holds_its_documented_tools() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains(
                "| `prolog` | Integer model | SWI-Prolog, Scryer Prolog, and Trealla Prolog |"
            ),
            "The lane table keeps the Prolog row"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let output = std::process::Command::new(&binary)
            .args([
                "run",
                "--lane",
                "prolog",
                "--cases",
                "1",
                "--size",
                "3",
                "--timeout-ms",
                "120000",
                "--out",
            ])
            .arg(root.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The Prolog lane passes");
        let raw = std::fs::read(root.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("The report decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(
            backends,
            [
                "prolog-swi",
                "prolog-swi-O",
                "prolog-scryer",
                "prolog-trealla"
            ]
        );
    }

    /// The lane table names the Wasm candidates.
    #[test]
    fn the_wasm_lane_holds_its_documented_candidates() {
        let text = workflows();
        assert!(
            text.contains("| `wasm` | Integer model | Wasmtime Cranelift, Winch, and the spacewasm interpreter |"),
            "The lane table keeps the Wasm row"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let output = std::process::Command::new(&binary)
            .args([
                "run",
                "--lane",
                "wasm",
                "--cases",
                "1",
                "--size",
                "3",
                "--timeout-ms",
                "120000",
                "--out",
            ])
            .arg(root.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The Wasm lane passes");
        let raw = std::fs::read(root.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("The report decodes");
        let observations = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist");
        let backends: Vec<&str> = observations
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(backends, ["wasm-cranelift", "wasm-winch", "wasm-spacewasm"]);
        let phases: Vec<&str> = observations
            .iter()
            .filter_map(|observation| observation["phase"].as_str())
            .collect();
        assert_eq!(
            phases,
            ["compile_and_execute", "compile_and_execute", "interpret"]
        );
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/results.md"),
        )
        .expect("The results guide reads");
        assert!(
            text.contains("| `interpret` | The Wasm interpreter ran the module |"),
            "The guide names the interpreter phase"
        );
    }

    /// The lane table names the Bend candidates.
    #[test]
    fn the_bend_lane_holds_its_documented_candidates() {
        let text = workflows();
        assert!(
            text.contains("| `bend` | Model | Generated C at O0 and O2 |"),
            "The lane table keeps the Bend row"
        );
        assert!(
            text.contains(
                "The backends are `bend-typecheck`, `bend-extract-c`, `bend-native-c-O0`, and `bend-native-c-O2`."
            ),
            "The guide names the Bend backends"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let output = std::process::Command::new(&binary)
            .args([
                "run",
                "--lane",
                "bend",
                "--cases",
                "1",
                "--size",
                "3",
                "--timeout-ms",
                "120000",
                "--out",
            ])
            .arg(root.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The Bend lane passes");
        let raw = std::fs::read(root.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("The report decodes");
        let observations = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist");
        let backends: Vec<&str> = observations
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(
            backends,
            [
                "bend-typecheck",
                "bend-extract-c",
                "bend-native-c-O0",
                "bend-native-c-O2"
            ]
        );
    }

    /// A self-test storage stop keeps the counts in each result note.
    #[test]
    fn a_self_test_storage_stop_keeps_the_counts() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("On `self-test`, each stopped result keeps those counts in its `note`"),
            "The guide keeps the self-test stop rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let output = std::process::Command::new(&binary)
            .args([
                "self-test",
                "--cases",
                "1",
                "--max-storage-mib",
                "1",
                "--min-free-mib",
                "0",
                "--out",
            ])
            .arg(root.path().join("out"))
            .output()
            .expect("The self test starts");
        assert_eq!(
            output.status.code(),
            Some(1),
            "A storage stop is not a pass"
        );
        let raw = std::fs::read(root.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("The report decodes");
        let results = report["results"].as_array().expect("The results exist");
        let stopped: Vec<&serde_json::Value> = results
            .iter()
            .filter(|result| result["outcome"] == "storage_limit")
            .collect();
        assert!(!stopped.is_empty(), "The stop is recorded");
        let note = stopped[0]["note"].as_str().expect("The note exists");
        assert!(
            note.contains("used "),
            "The note names the used bytes: {note}"
        );
        assert!(
            note.contains("maximum "),
            "The note names the maximum: {note}"
        );
    }

    /// Each language compiler needs its own lane.
    #[test]
    fn each_language_compiler_needs_its_own_lane() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        for (row, flag, need) in [
            (
                "| `--node` | `node` | Node.js runtime program name or path. A lane without JavaScript rejects the option |",
                "--node",
                "--node needs a JavaScript lane",
            ),
            (
                "| `--swift-compiler` | `swiftc` | Swift compiler program name or path. A lane without Swift rejects the option |",
                "--swift-compiler",
                "--swift-compiler needs a Swift lane",
            ),
            (
                "| `--kotlin-compiler` | `kotlinc` | Kotlin/JVM compiler program name or path. A lane without Kotlin rejects the option |",
                "--kotlin-compiler",
                "--kotlin-compiler needs a Kotlin lane",
            ),
            (
                "| `--haskell-compiler` | `ghc` | Haskell compiler program name or path. A lane without Haskell rejects the option |",
                "--haskell-compiler",
                "--haskell-compiler needs a Haskell lane",
            ),
        ] {
            assert!(text.contains(row), "The reference keeps {row}");
            let output = std::process::Command::new(&binary)
                .args(["run", "--lane", "clif", flag, "/absent/tool"])
                .args(["--cases", "1", "--size", "3", "--out"])
                .arg(work.path().join("out"))
                .output()
                .expect("The run starts");
            assert_eq!(output.status.code(), Some(2), "{flag} is invalid");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(need), "The error names the need: {stderr}");
        }
    }

    /// The guide and the Bend package pin one revision.
    #[test]
    fn the_guide_and_the_bend_package_pin_one_revision() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        let package = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("nix/bend.nix"),
        )
        .expect("The Bend package reads");
        let revision = "9e8d7b7958ebb3bb72464dfb6b6b5f06949fbcad";
        assert!(
            text.contains(&format!("bend/blob/{revision}/guide/GUIDE.md")),
            "The guide links the pinned revision"
        );
        assert!(
            package.contains(&format!("bend/archive/{revision}.tar.gz")),
            "The package fetches the pinned revision"
        );
    }

    /// The formal guide names the spacewasm revision in the code.
    #[test]
    fn the_formal_guide_names_the_spacewasm_revision_in_the_code() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/formal-verification.md"),
        )
        .expect("The formal guide reads");
        let revision = compiler_lab::wasm::SPACEWASM_REVISION;
        assert!(
            text.contains(&format!("spacewasm is pinned at `{revision}`")),
            "The guide names the code revision"
        );
        let architecture = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/architecture.md"),
        )
        .expect("The architecture guide reads");
        assert!(
            architecture.contains(&format!("spacewasm/tree/{revision}")),
            "The architecture guide links the code revision"
        );
    }

    /// A source corpus manifest names its path.
    #[test]
    fn a_source_corpus_manifest_names_its_path() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("A campaign also names an absent source corpus manifest in its error."),
            "The guide names the absent rule"
        );
        assert!(
            text.contains(
                "A directory manifest is invalid, and the error says it is not a file at that path."
            ),
            "The guide names the directory rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--min-free-mib", "0", "--out"])
            .arg(work.path().join("absent"))
            .args([
                "campaign",
                "--trials",
                "1",
                "--manifest",
                "/definitely/absent.json",
            ])
            .output()
            .expect("The campaign starts");
        assert_eq!(output.status.code(), Some(2), "The manifest is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The source corpus manifest is absent at /definitely/absent.json"),
            "The error names the absent path: {stderr}"
        );
        let directory = work.path().join("manifest");
        std::fs::create_dir_all(&directory).expect("The directory writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--min-free-mib", "0", "--out"])
            .arg(work.path().join("directory"))
            .args(["campaign", "--trials", "1", "--manifest"])
            .arg(&directory)
            .output()
            .expect("The campaign starts");
        assert_eq!(output.status.code(), Some(2), "The manifest is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The source corpus manifest is not a file at"),
            "The error names the directory: {stderr}"
        );
    }

    /// An absent Kani archive reports unavailable with its path.
    #[test]
    fn an_absent_kani_archive_reports_unavailable_with_its_path() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/formal-verification.md"),
        )
        .expect("The formal guide reads");
        assert!(
            text.contains("An absent archive reports `unavailable` and names the path."),
            "The guide names the absent rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "kani", "--min-free-mib", "0", "--kani-bundle"])
            .args(["/definitely/absent.tar.gz", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(
            output.status.code(),
            Some(1),
            "The report records a failure"
        );
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["outcome"], "unavailable");
        let detail = report["detail"].as_str().expect("The detail exists");
        assert!(
            detail.contains("/definitely/absent.tar.gz"),
            "The detail names the path: {detail}"
        );
    }

    /// An unknown audit fixture names the remedy.
    #[test]
    fn an_unknown_audit_fixture_names_the_remedy() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/formal-verification.md"),
        )
        .expect("The formal guide reads");
        assert!(
            text.contains(
                "An unknown identifier reports `Unknown fixture` and names the manifest remedy."
            ),
            "The guide names the remedy"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args([
                "validate",
                "statement-audit",
                "--min-free-mib",
                "0",
                "--case",
                "nope",
            ])
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The audit starts");
        assert_eq!(
            output.status.code(),
            Some(1),
            "The report records a failure"
        );
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let error = report["error"].as_str().expect("The error exists");
        assert!(
            error.contains("Unknown fixture: nope. Use a case identifier"),
            "The error names the remedy: {error}"
        );
    }

    /// A malformed regression predicate names its file.
    #[test]
    fn a_malformed_regression_predicate_names_its_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("A malformed `--predicate` file is an invalid argument, and the error names the file."),
            "The guide names the decode rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let predicate = work.path().join("predicate.json");
        std::fs::write(&predicate, b"x").expect("The file writes");
        let output = std::process::Command::new(&binary)
            .args([
                "validate",
                "regression",
                "--min-free-mib",
                "0",
                "--predicate",
            ])
            .arg(&predicate)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "The predicate is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Decode the regression predicate at")
                && stderr.contains("predicate.json"),
            "The error names the file: {stderr}"
        );
        assert!(
            text.contains(
                "An absent `--predicate` file is also invalid, and the error names the path."
            ),
            "The guide names the absent rule"
        );
        let output = std::process::Command::new(&binary)
            .args([
                "validate",
                "regression",
                "--min-free-mib",
                "0",
                "--predicate",
            ])
            .args(["/definitely/absent.json", "--out"])
            .arg(work.path().join("absent"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "The absent file is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Cannot read the regression predicate /definitely/absent.json"),
            "The error names the absent path: {stderr}"
        );
    }

    /// A malformed revision sequence names its file.
    #[test]
    fn a_malformed_revision_sequence_names_its_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("A malformed revision sequence reports an error that names the file."),
            "The guide names the decode rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let sequence = work.path().join("sequence.json");
        std::fs::write(&sequence, b"x").expect("The file writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "revisions", "--min-free-mib", "0", "--sequence"])
            .arg(&sequence)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(
            output.status.code(),
            Some(1),
            "The report records a failure"
        );
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let error = report["detail"].as_str().expect("The detail exists");
        assert!(
            error.contains("Decode the revision sequence at") && error.contains("sequence.json"),
            "The detail names the file: {error}"
        );
        assert!(
            text.contains("An absent revision sequence names its path in the report."),
            "The guide names the absent rule"
        );
        let output = std::process::Command::new(&binary)
            .args(["validate", "revisions", "--min-free-mib", "0", "--sequence"])
            .args(["/definitely/absent.json", "--out"])
            .arg(work.path().join("absent"))
            .output()
            .expect("The check starts");
        assert_eq!(
            output.status.code(),
            Some(1),
            "The report records a failure"
        );
        let raw = std::fs::read(work.path().join("absent/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let error = report["detail"].as_str().expect("The detail exists");
        assert!(
            error.contains("The revision sequence is absent at /definitely/absent.json"),
            "The error names the absent path: {error}"
        );
    }

    /// A repair trace directory is not a file.
    #[test]
    fn a_repair_trace_directory_is_not_a_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("The same rule holds for the lifecycle and repair trace imports."),
            "The guide keeps the shared rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let trace = work.path().join("trace");
        std::fs::create_dir_all(&trace).expect("The directory writes");
        let output = std::process::Command::new(&binary)
            .args([
                "validate",
                "repair-protocol",
                "--min-free-mib",
                "0",
                "--trace",
            ])
            .arg(&trace)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "The trace is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The repair trace is not a file at"),
            "The error names the rule: {stderr}"
        );
    }

    /// A trace directory is not a file.
    #[test]
    fn a_trace_directory_is_not_a_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("A trace that is not a file is invalid too, and the error says it is not a file at that path."),
            "The guide names the trace rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let trace = work.path().join("trace");
        std::fs::create_dir_all(&trace).expect("The directory writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "lifecycle", "--min-free-mib", "0", "--trace"])
            .arg(&trace)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "The trace is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The lifecycle trace is not a file at"),
            "The error names the rule: {stderr}"
        );
    }

    /// An absent supplied proof names its path.
    #[test]
    fn an_absent_supplied_proof_names_its_path() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/formal-verification.md"),
        )
        .expect("The formal guide reads");
        assert!(
            text.contains(
                "An absent `--proofs` file records an error that names the path, with exit `1`."
            ),
            "The guide names the absent rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "statement-audit", "--min-free-mib", "0"])
            .args(["--proofs", "/definitely/absent.json", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The audit starts");
        assert_eq!(
            output.status.code(),
            Some(1),
            "The report records a failure"
        );
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let error = report["error"].as_str().expect("The error exists");
        assert!(
            error.contains("The supplied proofs are absent at /definitely/absent.json"),
            "The error names the path: {error}"
        );
    }

    /// A malformed Verus case names its file.
    #[test]
    fn a_malformed_verus_case_names_its_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/formal-verification.md"),
        )
        .expect("The formal guide reads");
        assert!(
            text.contains("A malformed `--case` file records an error that names the file."),
            "The guide names the decode rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let case = work.path().join("case.json");
        std::fs::write(&case, b"x").expect("The file writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "verus-artifact", "--min-free-mib", "0"])
            .args(["--proofs-root", ".tools/assembly-proof-checker"])
            .args(["--verus-root", "/definitely/absent"])
            .arg("--case")
            .arg(&case)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(
            output.status.code(),
            Some(1),
            "The report records a failure"
        );
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let detail = report["detail"].as_str().expect("The detail exists");
        assert!(
            detail.contains("Decode the Verus case at") && detail.contains("case.json"),
            "The error names the file: {detail}"
        );
        assert!(
            text.contains("An absent `--case` file records the same kind of error with exit `1`."),
            "The guide names the absent rule"
        );
        let output = std::process::Command::new(&binary)
            .args(["validate", "verus-artifact", "--min-free-mib", "0"])
            .args(["--proofs-root", ".tools/assembly-proof-checker"])
            .args(["--verus-root", "/definitely/absent"])
            .args(["--case", "/definitely/absent.json", "--out"])
            .arg(work.path().join("absent"))
            .output()
            .expect("The check starts");
        assert_eq!(
            output.status.code(),
            Some(1),
            "The report records a failure"
        );
        let raw = std::fs::read(work.path().join("absent/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let detail = report["detail"].as_str().expect("The detail exists");
        assert!(
            detail.contains("Read the Verus case at /definitely/absent.json"),
            "The error names the absent path: {detail}"
        );
    }

    /// A malformed supplied proof names its file.
    #[test]
    fn a_malformed_supplied_proof_names_its_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/formal-verification.md"),
        )
        .expect("The formal guide reads");
        assert!(
            text.contains("A malformed `--proofs` file records an error that names the file."),
            "The guide names the decode rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let proofs = work.path().join("proofs.json");
        std::fs::write(&proofs, b"x").expect("The file writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "statement-audit", "--proofs"])
            .arg(&proofs)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The audit starts");
        assert_eq!(
            output.status.code(),
            Some(1),
            "The report records a failure"
        );
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let error = report["error"].as_str().expect("The error exists");
        assert!(
            error.contains("Decode the supplied proofs") && error.contains("proofs.json"),
            "The error names the file: {error}"
        );
    }

    /// A dataset case directory is not a file.
    #[test]
    fn a_dataset_case_directory_is_not_a_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains("A directory in place of a case file is invalid, and the error says it is not a file at that path."),
            "The reference names the directory rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .arg("dataset")
            .arg("--case")
            .arg(work.path())
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The export starts");
        assert_eq!(output.status.code(), Some(2), "The case is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The case file is not a file at"),
            "The error names the rule: {stderr}"
        );
    }

    /// A malformed dataset case names its file.
    #[test]
    fn a_malformed_dataset_case_names_its_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains("A malformed case file is invalid too, and the error names the file."),
            "The reference names the decode rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let case = work.path().join("case.json");
        std::fs::write(&case, b"x").expect("The file writes");
        let output = std::process::Command::new(&binary)
            .arg("dataset")
            .arg("--case")
            .arg(&case)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The export starts");
        assert_eq!(output.status.code(), Some(2), "The case is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The case file does not decode at ") && stderr.contains("case.json"),
            "The error names the file: {stderr}"
        );
    }

    /// A source manifest directory is not a file.
    #[test]
    fn a_source_manifest_directory_is_not_a_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains(
                "A directory manifest is invalid, and the error says it is not a file at that path."
            ),
            "The guide names the manifest rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let directory = work.path().join("manifest");
        std::fs::create_dir_all(&directory).expect("The directory writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--min-free-mib", "0", "--out"])
            .arg(work.path().join("out"))
            .args(["campaign", "--trials", "1", "--manifest"])
            .arg(&directory)
            .output()
            .expect("The campaign starts");
        assert_eq!(output.status.code(), Some(2), "The manifest is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The source corpus manifest is not a file at"),
            "The error names the rule: {stderr}"
        );
    }

    /// The benchmark rejects misplaced language tools.
    #[test]
    fn the_benchmark_rejects_misplaced_language_tools() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("A lane that does not run a selected language rejects that language's compiler option."),
            "The guide names the language rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        for (flag, need) in [
            ("--go-compiler", "--go-compiler needs a Go lane"),
            ("--node", "--node needs a JavaScript lane"),
            ("--kotlin-compiler", "--kotlin-compiler needs a Kotlin lane"),
        ] {
            let output = std::process::Command::new(&binary)
                .args(["benchmark", "--lane", "clif", flag, "/absent/tool"])
                .args(["--group", "components", "--out"])
                .arg(work.path().join("out"))
                .output()
                .expect("The benchmark starts");
            assert_eq!(output.status.code(), Some(2), "{flag} is invalid");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(need), "The error names the need: {stderr}");
        }
    }

    /// The benchmark rejects lane-scoped options.
    #[test]
    fn the_benchmark_rejects_lane_scoped_options() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("A lane without C or C++ rejects `--compiler-matrix`."),
            "The guide names the matrix rule"
        );
        assert!(
            text.contains(
                "A lane without Rust rejects `--rust-backend` and a changed `--toolchain`."
            ),
            "The guide names the Rust rules"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        for (args, need) in [
            (
                vec![
                    "benchmark",
                    "--lane",
                    "clif",
                    "--compiler-matrix",
                    "--group",
                    "components",
                    "--out",
                ],
                "The compiler matrix needs a C or C++ lane",
            ),
            (
                vec![
                    "benchmark",
                    "--lane",
                    "clif",
                    "--toolchain",
                    "1.80.0",
                    "--group",
                    "components",
                    "--out",
                ],
                "Rust candidates need a Rust lane",
            ),
        ] {
            let mut command = std::process::Command::new(&binary);
            command.args(&args).arg(work.path().join("out"));
            let output = command.output().expect("The benchmark starts");
            assert_eq!(output.status.code(), Some(2), "{args:?} is invalid");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(need), "The error names the need: {stderr}");
        }
    }

    /// The CHICKEN fault control needs a CHICKEN lane.
    #[test]
    fn the_chicken_fault_control_needs_a_chicken_lane() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains("A lane without CHICKEN rejects the option"),
            "The reference names the CHICKEN rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args([
                "run",
                "--lane",
                "clif",
                "--chicken-inject-fixnum-arithmetic",
            ])
            .args(["--cases", "1", "--size", "3", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(2), "The option is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("--chicken-inject-fixnum-arithmetic needs a CHICKEN lane"),
            "The error names the need: {stderr}"
        );
    }

    /// The C matrix adds the documented drivers.
    #[test]
    fn the_c_matrix_adds_the_documented_drivers() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains("Add Clang, GCC, TinyCC, and Zig C drivers."),
            "The reference names the C drivers"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "c", "--compiler-matrix"])
            .args([
                "--cases",
                "1",
                "--size",
                "3",
                "--timeout-ms",
                "120000",
                "--out",
            ])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_ne!(output.status.code(), Some(2), "The arguments are valid");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(
            backends,
            [
                "c-o0",
                "c-o2",
                "c-clang-o0",
                "c-clang-o2",
                "c-gcc-o0",
                "c-gcc-o2",
                "c-tcc-o0",
                "c-zig-cc-o0",
                "c-zig-cc-o2"
            ]
        );
    }

    /// The C++ matrix adds the documented drivers.
    #[test]
    fn the_cpp_matrix_adds_the_documented_drivers() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains("The C++ lane adds Clang, GCC, and Zig drivers."),
            "The reference names the C++ drivers"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "cpp", "--compiler-matrix"])
            .args([
                "--cases",
                "1",
                "--size",
                "3",
                "--timeout-ms",
                "120000",
                "--out",
            ])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The matrix run passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(
            backends,
            [
                "cpp-o0",
                "cpp-o2",
                "cpp-clang++-o0",
                "cpp-clang++-o2",
                "cpp-g++-o0",
                "cpp-g++-o2",
                "cpp-zig-cpp-o0",
                "cpp-zig-cpp-o2"
            ]
        );
    }

    /// The source size limit needs a positive bound.
    #[test]
    fn the_source_size_limit_needs_a_positive_bound() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("`--max-source-bytes` defaults to 262,144 and accepts `1` or more."),
            "The guide names the source byte bound"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--min-free-mib", "0", "--out"])
            .arg(work.path().join("out"))
            .args(["campaign", "--trials", "1", "--max-source-bytes", "0"])
            .output()
            .expect("The campaign starts");
        assert_eq!(output.status.code(), Some(2), "The bound is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The source size limit must exceed zero"),
            "The error names the rule: {stderr}"
        );
    }

    /// A campaign needs at least one trial.
    #[test]
    fn a_campaign_needs_at_least_one_trial() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains(
                "A campaign needs at least one trial, and a zero count is an invalid argument."
            ),
            "The guide names the trial rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--min-free-mib", "0", "--out"])
            .arg(work.path().join("out"))
            .args(["campaign", "--trials", "0"])
            .output()
            .expect("The campaign starts");
        assert_eq!(output.status.code(), Some(2), "The count is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("A campaign needs at least one trial"),
            "The error names the rule: {stderr}"
        );
    }

    /// The reduce evaluation bound matches the guide.
    #[test]
    fn the_reduce_evaluation_bound_matches_the_guide() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("`--max-evaluations` defaults to `128` and accepts `1` through `10000`."),
            "The guide names the reduce bound"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .arg("reduce")
            .arg(work.path().join("bundle"))
            .arg("--max-evaluations")
            .arg("0")
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The reduce starts");
        assert_eq!(output.status.code(), Some(2), "The count is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("is not in 1..=10000"),
            "The error names the bound"
        );
    }

    /// The dataset budgets keep their documented bounds.
    #[test]
    fn the_dataset_budgets_keep_their_documented_bounds() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains("`--attempt-budget N` defaults to 1 and accepts `1` through `1000`."),
            "The reference names the attempt bound"
        );
        assert!(
            text.contains(
                "`--feedback-budget N` defaults to 0 and accepts `0` through `4294967295`."
            ),
            "The reference names the feedback bound"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["dataset", "--out"])
            .arg(work.path().join("out"))
            .args(["--case", "/absent/case.json", "--attempt-budget", "0"])
            .output()
            .expect("The export starts");
        assert_eq!(
            output.status.code(),
            Some(2),
            "The attempt count is invalid"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("is not in 1..=1000"),
            "The error names the attempt bound"
        );
    }

    /// The candidate options keep their documented bounds.
    #[test]
    fn the_candidate_options_keep_their_documented_bounds() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("`--isolation` accepts `darwin`, `apple-container`, or `unavailable`."),
            "The guide names the isolation values"
        );
        assert!(
            text.contains("`--max-steps` accepts `1` through `1000000`."),
            "The guide names the step bound"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["native-candidate", "--out"])
            .arg(work.path().join("out"))
            .args(["--case", "/absent/case.json", "--assembly", "/absent/a.s"])
            .args(["--max-steps", "0"])
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "The step count is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("is not in 1..=1000000"),
            "The error names the bound"
        );
        let output = std::process::Command::new(&binary)
            .args(["native-candidate", "--out"])
            .arg(work.path().join("out"))
            .args(["--case", "/absent/case.json", "--assembly", "/absent/a.s"])
            .args(["--isolation", "absent"])
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "The isolation is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("possible values"),
            "The error names the values: {stderr}"
        );
    }

    /// A file parent names its path.
    #[test]
    fn a_file_parent_names_its_path() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/getting-started.md"),
        )
        .expect("The setup guide reads");
        assert!(
            text.contains("| Output parent is a file | Select a path below a directory. The error names the parent path. |"),
            "The guide names the parent rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let parent = work.path().join("parent");
        std::fs::write(&parent, b"x").expect("The file writes");
        let output = std::process::Command::new(&binary)
            .args(["generate", "--seed", "1", "--size", "3", "--out"])
            .arg(parent.join("out"))
            .output()
            .expect("The generate starts");
        assert_eq!(output.status.code(), Some(2), "The path is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The output parent path is not a directory at")
                && stderr.contains("parent"),
            "The error names the parent: {stderr}"
        );
    }

    /// A file output path is not a directory.
    #[test]
    fn a_file_output_path_is_not_a_directory() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/getting-started.md"),
        )
        .expect("The setup guide reads");
        assert!(
            text.contains("| Output path is a file | Select a directory path. The error says it is not a directory at that path. |"),
            "The guide names the file rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let file = work.path().join("out");
        std::fs::write(&file, b"x").expect("The file writes");
        let output = std::process::Command::new(&binary)
            .args(["generate", "--seed", "1", "--size", "3", "--out"])
            .arg(&file)
            .output()
            .expect("The generate starts");
        assert_eq!(output.status.code(), Some(2), "The path is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The output path is not a directory at"),
            "The error names the file: {stderr}"
        );
    }

    /// A bundle entry that is a directory is invalid.
    #[test]
    fn a_bundle_entry_that_is_a_directory_is_invalid() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains("A bundle entry that is a directory is invalid, and the error says it is not a file at that path."),
            "The reference names the bundle rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let bundle = work.path().join("bundle");
        std::fs::create_dir_all(bundle.join("case.json")).expect("The directory writes");
        let output = std::process::Command::new(&binary)
            .arg("replay")
            .arg(&bundle)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The replay starts");
        assert_eq!(output.status.code(), Some(2), "The bundle is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("is not a file at") && stderr.contains("case.json"),
            "The error names the entry: {stderr}"
        );
    }

    /// A manifest directory is not a file.
    #[test]
    fn a_manifest_directory_is_not_a_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/coverage.md"),
        )
        .expect("The coverage guide reads");
        assert!(
            text.contains("A directory manifest is also invalid, and the error says it is not a file at that path."),
            "The guide names the directory rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["guided", "--manifest-path"])
            .arg(work.path())
            .args(["--cases", "1", "--size", "3", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The guided check starts");
        assert_eq!(output.status.code(), Some(2), "The path is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The lab manifest is not a file at"),
            "The error names the rule: {stderr}"
        );
    }

    /// An absent manifest names its path.
    #[test]
    fn an_absent_manifest_names_its_path() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/coverage.md"),
        )
        .expect("The coverage guide reads");
        assert!(
            text.contains(
                "An absent `--manifest-path` is an invalid argument, and the error names the path."
            ),
            "The guide names the manifest rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["guided", "--manifest-path", "/definitely/absent/Cargo.toml"])
            .args(["--cases", "1", "--size", "3", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The guided check starts");
        assert_eq!(output.status.code(), Some(2), "The path is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The lab manifest is absent at /definitely/absent/Cargo.toml"),
            "The error names the path: {stderr}"
        );
    }

    /// The self-test case bound matches the guide.
    #[test]
    fn the_self_test_case_bound_matches_the_guide() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains("`self-test --cases` defaults to `8` and accepts `1` through `32`."),
            "The reference names the self-test bound"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["self-test", "--cases", "33", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The self-test starts");
        assert_eq!(output.status.code(), Some(2), "The count is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("is not in 1..=32"),
            "The error names the bound"
        );
    }

    /// The storage limits accept their documented bounds.
    #[test]
    fn the_storage_limits_accept_their_documented_bounds() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("`--max-storage-mib` accepts `1` or more."),
            "The guide names the storage bound"
        );
        assert!(
            text.contains("`--min-free-mib` accepts `0` or more."),
            "The guide names the free-space bound"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["guided", "--cases", "1", "--size", "3"])
            .args(["--max-storage-mib", "0", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The guided check starts");
        assert_eq!(output.status.code(), Some(2), "The size is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("--max-storage-mib") && stderr.contains("is not in 1.."),
            "The error names the option and its bound"
        );
    }

    /// The cache size needs a positive limit.
    #[test]
    fn the_cache_size_needs_a_positive_limit() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/coverage.md"),
        )
        .expect("The coverage guide reads");
        assert!(
            text.contains(
                "| `--max-cache-mib N` | 512 MiB | Limit logical cache bytes, at least 1 MiB |"
            ),
            "The guide names the cache bound"
        );
        assert!(
            text.contains("`--max-cache-mib` accepts `1` or more."),
            "The guide states the cache bound"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["guided", "--cases", "1", "--size", "3"])
            .args(["--max-cache-mib", "0", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The guided check starts");
        assert_eq!(output.status.code(), Some(2), "The size is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("--max-cache-mib") && stderr.contains("is not in 1.."),
            "The error names the option and its bound"
        );
    }

    /// The coverage guide states the reduction bound.
    #[test]
    fn the_coverage_guide_states_the_reduction_bound() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/coverage.md"),
        )
        .expect("The coverage guide reads");
        assert!(
            text.contains("`--max-reduction-evaluations` accepts `1` through `10000`."),
            "The guide names the reduction bound"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["guided", "--cases", "1", "--size", "3"])
            .args(["--max-reduction-evaluations", "0", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The guided check starts");
        assert_eq!(output.status.code(), Some(2), "The count is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("is not in 1..=10000"),
            "The error names the bound"
        );
    }

    /// Every reproducer that the defect record cites stays in the repository.
    #[test]
    fn the_upstream_defect_record_keeps_its_reproducers() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(root.join("docs/upstream-defects.md"))
            .expect("The defect record reads");
        for link in [
            "https://github.com/souffle-lang/souffle/issues/2601",
            "https://github.com/souffle-lang/souffle/pull/2602",
            "https://github.com/llvm/llvm-project/issues/124387",
        ] {
            assert!(text.contains(link), "The record links {link}");
        }
        let prefix = "tests/fixtures/upstream-defects/";
        let mut cited = 0;
        for line in text.lines() {
            let mut rest = line;
            while let Some(start) = rest.find(prefix) {
                rest = &rest[start..];
                let end = rest
                    .find(|character: char| {
                        !(character.is_ascii_alphanumeric() || "._-/".contains(character))
                    })
                    .unwrap_or(rest.len());
                let path = &rest[..end];
                assert!(
                    root.join(path).exists(),
                    "The record cites a missing reproducer: {path}"
                );
                cited += 1;
                rest = &rest[end..];
            }
        }
        assert!(
            cited >= 2,
            "The record cites its reproducer and its expected rows"
        );
        let expected = std::fs::read_to_string(
            root.join("tests/fixtures/upstream-defects/souffle-2601.expected.csv"),
        )
        .expect("The expected rows read");
        assert_eq!(expected.trim(), "1", "The record keeps the expected row");
    }

    /// The benchmark guide states its sample bounds.
    #[test]
    fn the_benchmark_guide_states_its_sample_bounds() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("It accepts `1` through `1000000`."),
            "The guide names the iteration bound"
        );
        assert!(
            text.contains("`--samples` accepts `2` through `10000`."),
            "The guide names the sample bound"
        );
        assert!(
            text.contains("`--warmup` accepts `1` through `100`."),
            "The guide names the warm-up bound"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["benchmark", "--lane", "c", "--group", "components"])
            .args(["--samples", "0", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The benchmark starts");
        assert_eq!(output.status.code(), Some(2), "The sample count is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("is not in 2..=10000"),
            "The error names the bound"
        );
        let output = std::process::Command::new(&binary)
            .args(["benchmark", "--lane", "c", "--group", "components"])
            .args(["--warmup", "0", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The benchmark starts");
        assert_eq!(
            output.status.code(),
            Some(2),
            "The warm-up count is invalid"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("is not in 1..=100"),
            "The error names the warm-up bound"
        );
    }

    /// The guide states the lane rejection rule.
    #[test]
    fn the_guide_states_the_lane_rejection_rule() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains("A lane that does not run a selected language rejects that language's compiler option."),
            "The reference states the rule"
        );
        assert!(
            text.contains("The error names the need, such as `--go-compiler needs a Go lane`."),
            "The reference names an example"
        );
        assert!(
            !text.contains("ignores that language's compiler option"),
            "The reference no longer claims silence"
        );
    }

    /// A Rust toolchain needs a Rust lane.
    #[test]
    fn a_rust_toolchain_needs_a_rust_lane() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains(
                "| `--toolchain` | `1.99.0` | Rust toolchain for the Rust lane. A lane without Rust rejects the option |"
            ),
            "The reference names the Rust toolchain rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "clif", "--toolchain", "1.80.0"])
            .args(["--cases", "1", "--size", "3", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(2), "The option is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("--toolchain needs a Rust lane"),
            "The error names the need: {stderr}"
        );
    }

    /// The C family tool paths need a lane that uses them.
    #[test]
    fn the_c_family_tool_paths_need_a_matching_lane() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        for (row, flag, need) in [
            (
                "| `--c-compiler` | `cc` | C compiler program name or path. A lane that generates no C rejects the option |",
                "--c-compiler",
                "--c-compiler needs a lane that generates C",
            ),
            (
                "| `--cpp-compiler` | `c++` | C++ compiler program name or path. A lane without C++ rejects the option |",
                "--cpp-compiler",
                "--cpp-compiler needs a C++ lane",
            ),
            (
                "| `--zig-compiler` | `zig` | Zig 0.14 compiler program name or path. A lane without Zig or an enabled C/C++ compiler matrix rejects the option |",
                "--zig-compiler",
                "--zig-compiler needs a Zig lane or a C/C++ compiler matrix",
            ),
        ] {
            assert!(text.contains(row), "The reference keeps {row}");
            let output = std::process::Command::new(&binary)
                .args(["run", "--lane", "clif", flag, "/absent/tool"])
                .args(["--cases", "1", "--size", "3", "--out"])
                .arg(work.path().join("out"))
                .output()
                .expect("The run starts");
            assert_eq!(output.status.code(), Some(2), "{flag} is invalid");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(need), "The error names the need: {stderr}");
        }
    }

    /// The proof, hardware, and logic tool paths need their own lanes.
    #[test]
    fn the_remaining_tool_paths_need_their_own_lanes() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        for (row, flag, need) in [
            (
                "OCaml native compiler program name or path. A lane without OCaml, Rocq, or F* rejects the option",
                "--ocaml-compiler",
                "--ocaml-compiler needs an OCaml, Rocq, or F* lane",
            ),
            (
                "Package driver for extracted OCaml and Zarith. A lane without OCaml, Rocq, or F* rejects the option",
                "--ocamlfind",
                "--ocamlfind needs an OCaml, Rocq, or F* lane",
            ),
            (
                "Rocq compiler program name or path. A lane without Rocq rejects the option",
                "--rocq-compiler",
                "--rocq-compiler needs a Rocq lane",
            ),
            (
                "F* frontend program name or path. A lane without F* rejects the option",
                "--fstar-compiler",
                "--fstar-compiler needs an F* lane",
            ),
            (
                "Lean frontend program name or path. A lane without Lean rejects the option",
                "--lean-compiler",
                "--lean-compiler needs a Lean lane",
            ),
            (
                "Lake driver for Lean projects. A lane without Lean rejects the option",
                "--lake",
                "--lake needs a Lean lane",
            ),
            (
                "Lean C compiler driver. A lane without Lean rejects the option",
                "--leanc",
                "--leanc needs a Lean lane",
            ),
            (
                "Icarus Verilog program path for the Verilog lane. A lane without Verilog rejects the option",
                "--iverilog",
                "--iverilog needs a Verilog lane",
            ),
            (
                "Icarus runtime program path for the Verilog lane. A lane without Verilog rejects the option",
                "--vvp",
                "--vvp needs a Verilog lane",
            ),
            (
                "Verilator program path for the Verilog lane. A lane without Verilog rejects the option",
                "--verilator",
                "--verilator needs a Verilog lane",
            ),
            (
                "Souffle engine path for the Datalog lane. A lane without Datalog rejects the option",
                "--souffle",
                "--souffle needs a Datalog lane",
            ),
            (
                "SWI-Prolog program path for the Prolog lane. A lane without Prolog rejects the option",
                "--swipl",
                "--swipl needs a Prolog lane",
            ),
            (
                "Scryer Prolog program path for the Prolog lane. A lane without Prolog rejects the option",
                "--scryer-prolog",
                "--scryer-prolog needs a Prolog lane",
            ),
            (
                "Trealla Prolog program path for the Prolog lane. A lane without Prolog rejects the option",
                "--tpl",
                "--tpl needs a Prolog lane",
            ),
            (
                "CHICKEN compiler program path for the CHICKEN lane. A lane without CHICKEN rejects the option",
                "--csc",
                "--csc needs a CHICKEN lane",
            ),
            (
                "CHICKEN interpreter program path for the CHICKEN lane. A lane without CHICKEN rejects the option",
                "--csi",
                "--csi needs a CHICKEN lane",
            ),
        ] {
            assert!(text.contains(row), "The reference keeps {row}");
            let output = std::process::Command::new(&binary)
                .args(["run", "--lane", "clif", flag, "/absent/tool"])
                .args(["--cases", "1", "--size", "3", "--out"])
                .arg(work.path().join("out"))
                .output()
                .expect("The run starts");
            assert_eq!(output.status.code(), Some(2), "{flag} is invalid");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(need), "The error names the need: {stderr}");
        }
    }

    /// Java tool paths need a Java lane.
    #[test]
    fn java_tool_paths_need_a_java_lane() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains(
                "| `--javac` | `javac` | Java compiler program name or path. A lane without Java rejects the option |"
            ),
            "The reference names the Java compiler rule"
        );
        assert!(
            text.contains(
                "| `--java` | `java` | Java executable for Java and Kotlin/JVM execution. A lane without Java or Kotlin rejects the option |"
            ),
            "The reference names the Java runtime rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        for (flag, need) in [
            ("--javac", "--javac needs a Java lane"),
            ("--java", "--java needs a Java or Kotlin lane"),
        ] {
            let output = std::process::Command::new(&binary)
                .args(["run", "--lane", "clif", flag, "/absent/tool"])
                .args(["--cases", "1", "--size", "3", "--out"])
                .arg(work.path().join("out"))
                .output()
                .expect("The run starts");
            assert_eq!(output.status.code(), Some(2), "{flag} is invalid");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(need), "The error names the need: {stderr}");
        }
    }

    /// A Go compiler needs a Go lane.
    #[test]
    fn a_go_compiler_needs_a_go_lane() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The option reference reads");
        assert!(
            text.contains(
                "| `--go-compiler` | `go` | Go compiler program name or path. A lane without Go rejects the option |"
            ),
            "The reference names the Go lane rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "clif", "--go-compiler", "/absent/go"])
            .args(["--cases", "1", "--size", "3", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(2), "The option is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("--go-compiler needs a Go lane"),
            "The error names the need: {stderr}"
        );
    }

    /// An explicit tool option needs its consumer even at the default value.
    #[test]
    fn an_explicit_default_tool_option_still_needs_its_consumer() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        for (args, need) in [
            (["--go-compiler", "go"], "--go-compiler needs a Go lane"),
            (
                ["--toolchain", compiler_lab::PINNED_RUST],
                "--toolchain needs a Rust lane",
            ),
            (
                ["--verilator", "verilator"],
                "--verilator needs a Verilog lane",
            ),
            (
                ["--zig-compiler", "/opt/zig/zig"],
                "--zig-compiler needs a Zig lane or a C/C++ compiler matrix",
            ),
        ] {
            let output = std::process::Command::new(&binary)
                .args(["run", "--lane", "clif"])
                .args(args)
                .args(["--cases", "1", "--size", "3", "--out"])
                .arg(work.path().join("rejected"))
                .output()
                .expect("The run starts");
            assert_eq!(output.status.code(), Some(2), "{args:?} is invalid");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(need), "The error names the need: {stderr}");
        }
        // A C lane consumes the Zig override only through an enabled matrix.
        for lane in ["c", "cpp"] {
            let output = std::process::Command::new(&binary)
                .args(["run", "--lane", lane, "--zig-compiler", "/opt/zig/zig"])
                .args(["--cases", "1", "--size", "3", "--out"])
                .arg(work.path().join(format!("without-matrix-{lane}")))
                .output()
                .expect("The run starts");
            assert_eq!(
                output.status.code(),
                Some(2),
                "A {lane} lane without the matrix rejects the override"
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("--zig-compiler needs a Zig lane or a C/C++ compiler matrix"),
                "The error names the need: {stderr}"
            );
        }
        for (index, args) in [
            vec!["--lane", "java", "--javac", "javac", "--cases", "1"],
            vec!["--lane", "java", "--javac", "/absent/javac", "--cases", "1"],
            vec!["--lane", "kotlin", "--java", "java", "--cases", "1"],
            vec![
                "--lane",
                "fstar",
                "--ocaml-compiler",
                "ocamlopt",
                "--ocamlfind",
                "ocamlfind",
                "--cases",
                "1",
            ],
            vec![
                "--lane",
                "cpp",
                "--compiler-matrix",
                "--zig-compiler",
                "/opt/zig/zig",
                "--cases",
                "1",
            ],
            vec![
                "--lane",
                "c",
                "--compiler-matrix",
                "--zig-compiler",
                "/opt/zig/zig",
                "--cases",
                "1",
            ],
            vec!["--lane", "clif"],
        ]
        .into_iter()
        .enumerate()
        {
            let output = std::process::Command::new(&binary)
                .arg("run")
                .args(args)
                .args(["--size", "3", "--out"])
                .arg(work.path().join(format!("accepted-{index}")))
                .output()
                .expect("The run starts");
            assert_ne!(
                output.status.code(),
                Some(2),
                "A relevant explicit default is accepted: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    /// A Bend frontend path needs a Bend lane.
    #[test]
    fn a_bend_frontend_path_needs_a_bend_lane() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("`--bend-compiler` needs a Bend lane, and any other lane rejects it as an invalid argument."),
            "The guide names the lane rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "clif", "--bend-compiler", "/absent/bend"])
            .args(["--cases", "1", "--size", "3", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(2), "The option is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("--bend-compiler needs a Bend lane"),
            "The error names the need: {stderr}"
        );
    }

    /// The Verilog lane holds its three documented backends.
    #[test]
    fn the_verilog_lane_holds_its_three_documented_backends() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains(
                "`verilog-verilator-O0` and `verilog-verilator-O3` build a native executable with `verilator --binary`, and the model optimization is separate from the C++ build."
            ),
            "The guide names the Verilator backends"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "verilog", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "300000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_ne!(
            output.status.code(),
            Some(2),
            "The lane arguments are valid"
        );
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(
            backends,
            [
                "verilog-icarus",
                "verilog-verilator-O0",
                "verilog-verilator-O3"
            ]
        );
    }

    /// The Lean lane keeps its four documented backends when tools are absent.
    #[test]
    fn the_lean_lane_keeps_its_four_documented_backends() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains(
                "The lane separates `lean-kernel`, `lean-interp`, `lean-native-O0`, and `lean-native-O2`."
            ),
            "The guide names the Lean backends"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "lean", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "300000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_ne!(
            output.status.code(),
            Some(2),
            "An absent tool is not invalid"
        );
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(
            backends,
            [
                "lean-kernel",
                "lean-interp",
                "lean-native-O0",
                "lean-native-O2"
            ]
        );
    }

    /// The Rocq lane holds its four documented backends.
    #[test]
    fn the_rocq_lane_holds_its_four_documented_backends() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains(
                "The backends are `rocq-check`, `rocq-extract-ocaml`, `rocq-native-ocaml-classic`, and `rocq-native-ocaml-O3`."
            ),
            "The guide names the Rocq backends"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let rocq_ocamlpath = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".tools/lane-tools/zarith4/lib/ocaml/4.14.3/site-lib");
        let tools = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".tools/lane-tools");
        let lane_path = format!(
            "{}:{}:{}",
            tools.join("rocq-ocamlfind/bin").display(),
            tools.join("rocq-ocaml/bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let output = std::process::Command::new(&binary)
            .env("PATH", lane_path)
            .env("OCAMLPATH", &rocq_ocamlpath)
            .args(["run", "--lane", "rocq", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "300000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The Rocq lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(
            backends,
            [
                "rocq-check",
                "rocq-extract-ocaml",
                "rocq-native-ocaml-classic",
                "rocq-native-ocaml-O3"
            ]
        );
    }

    /// The F* lane holds its four documented backends.
    #[test]
    fn the_fstar_lane_holds_its_four_documented_backends() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains(
                "The backends are `fstar-check`, `fstar-extract-ocaml`, `fstar-native-ocaml-classic`, and `fstar-native-ocaml-O3`."
            ),
            "The guide names the F* backends"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let lane_tools = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".tools/lane-tools");
        let ocaml_bin = lane_tools.join("ocaml/bin");
        let findlib_bin = lane_tools.join("ocamlfind/bin");
        let mut ocamlpath: Vec<String> = std::fs::read_dir(&lane_tools)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.path().join("lib/ocaml/5.4.1/site-lib"))
                    .filter(|path| path.is_dir())
                    .map(|path| path.display().to_string())
                    .collect()
            })
            .unwrap_or_default();
        ocamlpath.sort();
        ocamlpath.push(
            lane_tools
                .join("fstar/lib/ocaml/5.4.1/site-lib")
                .display()
                .to_string(),
        );
        let path = format!(
            "{}:{}:{}:{}",
            ocaml_bin.display(),
            findlib_bin.display(),
            lane_tools.join("fstar/bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let output = std::process::Command::new(&binary)
            .env("PATH", path)
            .env("OCAMLPATH", ocamlpath.join(":"))
            .args(["run", "--lane", "fstar", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "300000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The F* lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(
            backends,
            [
                "fstar-check",
                "fstar-extract-ocaml",
                "fstar-native-ocaml-classic",
                "fstar-native-ocaml-O3"
            ]
        );
    }

    /// The JavaScript lane runs without native compilation.
    #[test]
    fn the_javascript_lane_runs_without_native_compilation() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains(
                "| JavaScript | Node.js BigInt runtime execution, without a native compilation phase. Its compilation interval is zero. |"
            ),
            "The guide keeps the JavaScript row"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "javascript", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "120000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The JavaScript lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let observation = &report["results"][0]["observations"][0];
        assert_eq!(observation["backend"], "javascript-node");
        assert_eq!(observation["phase"], "execute");
        assert!(observation["compile_process"].is_null());
    }

    /// The Haskell lane holds its two documented modes.
    #[test]
    fn the_haskell_lane_holds_its_two_documented_modes() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("| Haskell | GHC O0 and O2 |"),
            "The guide keeps the Haskell row"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "haskell", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "120000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The Haskell lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(backends, ["haskell-O0", "haskell-O2"]);
    }

    /// The Kotlin lane holds its two documented modes.
    #[test]
    fn the_kotlin_lane_holds_its_two_documented_modes() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("| Kotlin | JVM compilation with and without `-Xno-optimize`, then interpreter-only execution |"),
            "The guide keeps the Kotlin row"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "kotlin", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "120000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The Kotlin lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(backends, ["kotlin-no-optimize", "kotlin-default"]);
    }

    /// The Swift lane holds its two documented modes.
    #[test]
    fn the_swift_lane_holds_its_two_documented_modes() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("| Swift | Native compilation and execution at `-Onone` and `-O` |"),
            "The guide keeps the Swift row"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "swift", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "120000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The Swift lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(backends, ["swift-Onone", "swift-O"]);
    }

    /// The OCaml lane holds its two documented rules.
    #[test]
    fn the_ocaml_lane_holds_its_two_documented_rules() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("| OCaml | Native classic rules and `-O3` |"),
            "The guide keeps the OCaml row"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "ocaml", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "120000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The OCaml lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(backends, ["ocaml-classic", "ocaml-O3"]);
    }

    /// The Java lane holds its two documented executions.
    #[test]
    fn the_java_lane_holds_its_two_documented_executions() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("| Java | Identical javac bytecode under interpreter-only and default JVM execution |"),
            "The guide keeps the Java row"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "java", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "120000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The Java lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(backends, ["java-interpreted", "java-default"]);
    }

    /// The Go lane holds its two documented builds.
    #[test]
    fn the_go_lane_holds_its_two_documented_builds() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("| Go | Disabled optimization and default native compilation |"),
            "The guide keeps the Go row"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "go", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "120000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The Go lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(backends, ["go-debug", "go-release"]);
    }

    /// The native lane selects the four documented languages.
    #[test]
    fn the_native_lane_selects_the_four_documented_languages() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md"),
        )
        .expect("The README reads");
        assert!(
            text.contains("This command selects Rust, C, C++, and Zig."),
            "The readme names the native lanes"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "native", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "120000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The native lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .filter_map(|observation| observation["backend"].as_str())
            .collect();
        assert_eq!(
            backends,
            [
                "c-o0",
                "c-o2",
                "cpp-o0",
                "cpp-o2",
                "zig-Debug",
                "zig-ReleaseSafe",
                "rustc-O0",
                "rustc-O2"
            ]
        );
    }

    /// The C lane keeps the documented compiler default.
    #[test]
    fn the_c_lane_keeps_the_documented_compiler_default() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md"),
        )
        .expect("The README reads");
        assert!(
            text.contains(
                "The C lane uses `cc` unless you select another compiler with `--c-compiler`."
            ),
            "The readme names the C default"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "c", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "120000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The C lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["config"]["c_compiler"], "cc");
    }

    /// Each source trial uses a six-digit directory.
    #[test]
    fn each_source_trial_uses_a_six_digit_directory() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("A campaign writes each trial under `trials/<six-digit index>`."),
            "The guide names the trial directory"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--out"])
            .arg(work.path().join("out"))
            .args([
                "--min-free-mib",
                "64",
                "campaign",
                "--trials",
                "1",
                "--seed",
                "1",
            ])
            .output()
            .expect("The campaign starts");
        assert_eq!(output.status.code(), Some(0), "The trial compiles");
        let trials = work.path().join("out/trials");
        let names: Vec<String> = std::fs::read_dir(&trials)
            .expect("The trials exist")
            .map(|entry| {
                entry
                    .expect("The entry reads")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert!(!names.is_empty(), "The campaign keeps a trial");
        for name in names {
            assert_eq!(name.len(), 6, "The name has six digits: {name}");
            assert!(
                name.chars().all(|character| character.is_ascii_digit()),
                "The name is numeric: {name}"
            );
        }
        assert!(
            text.contains("A passing trial holds no selected failure."),
            "The guide names the passing trial"
        );
        let raw = std::fs::read(trials.join("000000/trial.json")).expect("The trial reads");
        let trial: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert!(trial["failure"].is_null(), "A passing trial has no failure");
    }

    /// The source mutation defaults match the guide.
    #[test]
    fn the_source_mutation_defaults_match_the_guide() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--out"])
            .arg("/definitely/absent")
            .args(["campaign", "--help"])
            .output()
            .expect("The help starts");
        let help = String::from_utf8_lossy(&output.stdout);
        assert!(
            help.contains("[default: 262144]"),
            "The bytes default holds"
        );
        assert!(help.contains("[default: 100]"), "The trial default holds");
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("`--max-source-bytes` defaults to 262,144 and accepts `1` or more."),
            "The guide names the bytes default"
        );
        assert!(
            text.contains("`--trials` defaults to 100 and `--seed` defaults to 1."),
            "The guide names the trial defaults"
        );
    }

    /// A manifest link names the link and the remedy.
    #[test]
    fn a_manifest_link_names_the_remedy() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let manifest = work.path().join("manifest.json");
        std::os::unix::fs::symlink("/definitely/absent.json", &manifest).expect("The link writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--out"])
            .arg(work.path().join("out"))
            .args(["--min-free-mib", "64", "campaign", "--manifest"])
            .arg(&manifest)
            .args(["--trials", "1", "--seed", "1"])
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Replace the link at ") && stderr.contains("with the file"),
            "The error names the link and the remedy: {stderr}"
        );
    }

    /// A malformed corpus manifest names its file.
    #[test]
    fn a_malformed_corpus_manifest_names_its_file() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let manifest = work.path().join("manifest.json");
        std::fs::write(&manifest, b"bad").expect("The manifest writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--out"])
            .arg(work.path().join("out"))
            .args(["--min-free-mib", "64", "campaign", "--manifest"])
            .arg(&manifest)
            .args(["--trials", "1", "--seed", "1"])
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The source corpus manifest does not decode at ")
                && stderr.contains("manifest.json: "),
            "The error names the file: {stderr}"
        );
    }

    /// A source trial link names the link and the remedy.
    #[test]
    fn a_source_trial_link_names_the_remedy() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let bundle = work.path().join("bundle");
        std::fs::create_dir(&bundle).expect("The bundle opens");
        std::os::unix::fs::symlink("/definitely/absent.json", bundle.join("trial.json"))
            .expect("The link writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--min-free-mib", "0", "--out"])
            .arg(work.path().join("out"))
            .args(["replay", "--bundle"])
            .arg(&bundle)
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Replace the link at ")
                && stderr.contains("trial.json with the saved file"),
            "The error names the link and the remedy: {stderr}"
        );
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("Replay rejects symbolic links and names the link and its remedy."),
            "The guide names the link rule"
        );
    }

    /// A malformed source trial names its file.
    #[test]
    fn a_malformed_source_trial_names_its_file() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let bundle = work.path().join("bundle");
        std::fs::create_dir(&bundle).expect("The bundle opens");
        std::fs::write(bundle.join("trial.json"), b"bad").expect("The trial writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--min-free-mib", "0", "--out"])
            .arg(work.path().join("out"))
            .args(["replay", "--bundle"])
            .arg(&bundle)
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Decode the source trial at ") && stderr.contains("trial.json: "),
            "The error names the file: {stderr}"
        );
    }

    /// An output inside the input bundle is rejected.
    #[test]
    fn an_output_inside_the_input_bundle_is_rejected() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let run = std::process::Command::new(&binary)
            .args(["run", "--lane", "clif", "--cases", "1", "--size", "256"])
            .args(["--timeout-ms", "1", "--out"])
            .arg(work.path().join("run"))
            .output()
            .expect("The run starts");
        assert!(run.status.code().is_some_and(|code| code != 0), "It fails");
        let bundle = work.path().join("run/failures/case-000000-seed-1");
        let output = std::process::Command::new(&binary)
            .args(["validate", "regression", "--bundle"])
            .arg(&bundle)
            .arg("--out")
            .arg(bundle.join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The output must not reside inside the input bundle"),
            "The error names the rule: {stderr}"
        );
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/results.md"),
        )
        .expect("The results guide reads");
        assert!(
            text.contains("The output must not reside inside the input bundle."),
            "The guide names the rule"
        );
    }

    /// A malformed translation case names its file.
    #[test]
    fn a_malformed_translation_case_names_its_file() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let case = work.path().join("case.json");
        std::fs::write(&case, b"bad").expect("The case writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "llvm-translation", "--case"])
            .arg(&case)
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Decode the translation case ") && stderr.contains("case.json: "),
            "The error names the file: {stderr}"
        );
    }

    /// The validation table names every subcommand.
    #[test]
    fn the_validation_table_names_every_subcommand() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let output = std::process::Command::new(&binary)
            .args(["validate", "--help"])
            .output()
            .expect("The help starts");
        let help = String::from_utf8_lossy(&output.stdout);
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        let start = help.find("Commands:").expect("The help lists commands");
        for line in help[start..].lines().skip(1) {
            let name = match line.split_whitespace().next() {
                Some(name) if !line.starts_with(' ') => name,
                _ => continue,
            };
            if name == "help" || name.ends_with(':') {
                continue;
            }
            let token = format!("`{name}`");
            assert!(text.contains(&token), "The table names {name}");
        }
    }

    /// A directory proof case is not a file.
    #[test]
    fn a_directory_proof_case_is_not_a_file() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let directory = work.path().join("case");
        std::fs::create_dir(&directory).expect("The directory opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "assembly-proof", "--case"])
            .arg(&directory)
            .args(["--proofs-root", "/definitely/absent"])
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The case JSON is not a file at"),
            "The error names the file rule: {stderr}"
        );
    }

    /// An absent MIR source is an invalid argument that names the path.
    #[test]
    fn an_absent_mir_source_is_an_invalid_argument() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let absent = work.path().join("absent.rs");
        let output = std::process::Command::new(&binary)
            .args(["validate", "mir", "--source"])
            .arg(&absent)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The MIR check runs");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&absent.display().to_string()),
            "The message names the path: {stderr}"
        );
        assert!(
            stderr.contains("is not a file at"),
            "The message names the file rule: {stderr}"
        );
        let directory = work.path().join("source");
        std::fs::create_dir(&directory).expect("The directory opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "mir", "--source"])
            .arg(&directory)
            .arg("--out")
            .arg(work.path().join("other"))
            .output()
            .expect("The MIR check runs");
        assert_eq!(output.status.code(), Some(2), "A directory is invalid");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("is not a file at"),
            "A directory does not pass for a file: {stderr}"
        );
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("A directory is not a file."),
            "The guide names the file rule"
        );
    }

    /// A missing PATH tool names the remedy.
    #[test]
    fn a_missing_path_tool_names_the_remedy() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "tools", "--out"])
            .arg(work.path().join("out"))
            .env("PATH", "/usr/bin:/bin")
            .output()
            .expect("The probe runs");
        assert_ne!(output.status.code(), Some(2), "The arguments are valid");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let charon = report["tools"]
            .as_array()
            .expect("The tools list exists")
            .iter()
            .find(|tool| tool["name"] == "charon")
            .expect("The Charon entry exists");
        assert_eq!(charon["requested"], "PATH:charon", "The search names PATH");
        if charon["available"] == true {
            return;
        }
        let error = charon["error"].as_str().expect("The entry keeps an error");
        assert!(
            error.contains("is not on PATH and needs an explicit path"),
            "The error names the remedy: {error}"
        );
    }

    /// A directory names a tool path that is not a regular file.
    #[test]
    fn a_directory_is_not_a_regular_tool_file() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let directory = work.path().join("dir");
        std::fs::create_dir(&directory).expect("The directory exists");
        let output = std::process::Command::new(&binary)
            .args(["validate", "tools", "--lean"])
            .arg(&directory)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The probe runs");
        assert_eq!(output.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let entry = report["tools"]
            .as_array()
            .expect("The tools list exists")
            .iter()
            .find(|tool| tool["name"] == "lean")
            .expect("The Lean entry exists");
        let error = entry["error"].as_str().expect("The entry keeps an error");
        let expected = format!(
            "The lean binary is not a regular file at {}",
            directory.display()
        );
        assert_eq!(error, expected, "The error names the real cause");
    }

    /// A malformed proof record names its file.
    #[test]
    fn a_malformed_proof_record_names_its_file() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let root = work.path().join("root");
        std::fs::create_dir(&root).expect("The root exists");
        let setup = root.join("setup.json");
        std::fs::write(&setup, b"bad").expect("The record writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "assembly-proof", "--proofs-root"])
            .arg(&root)
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check runs");
        assert_eq!(output.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["outcome"], "harness_error");
        let detail = report["detail"].as_str().expect("The detail exists");
        assert!(
            detail.contains(&setup.display().to_string()),
            "The detail names the file: {detail}"
        );
    }

    /// An oversized baseline names its file.
    #[test]
    fn an_oversized_baseline_names_its_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("`--baseline` needs a `report.json` file, not its directory."),
            "The guide names the baseline rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let baseline = work.path().join("baseline");
        let status = std::process::Command::new(&binary)
            .args(["benchmark", "--lane", "c", "--group", "components"])
            .args([
                "--sizes",
                "3",
                "--seeds",
                "1",
                "--warmup",
                "1",
                "--samples",
                "2",
            ])
            .args(["--min-free-mib", "64", "--out"])
            .arg(&baseline)
            .status()
            .expect("The benchmark runs");
        assert!(status.success(), "The baseline benchmark passes");
        let file = work.path().join("oversized.json");
        // A sparse file holds the bound check without writing 129 MiB.
        let sparse = std::fs::File::create(&file).expect("The baseline creates");
        sparse
            .set_len(129 * 1024 * 1024)
            .expect("The length applies");
        let out = work.path().join("candidate");
        let status = std::process::Command::new(&binary)
            .args(["benchmark", "--lane", "c", "--group", "components"])
            .args([
                "--sizes",
                "3",
                "--seeds",
                "1",
                "--warmup",
                "1",
                "--samples",
                "2",
            ])
            .args(["--min-free-mib", "64", "--baseline"])
            .arg(&file)
            .arg("--out")
            .arg(&out)
            .status()
            .expect("The benchmark runs");
        assert_eq!(
            status.code(),
            Some(1),
            "An oversized baseline stops the command"
        );
        let raw = std::fs::read(out.join("report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let detail = report["detail"].as_str().expect("The detail exists");
        let expected = format!("The baseline at {} exceeds 128 MiB", file.display());
        assert!(
            detail.contains(&expected),
            "The detail names the file: {detail}"
        );
    }

    /// An unsupported baseline schema names its file.
    #[test]
    fn an_unsupported_baseline_schema_names_its_file() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let baseline = work.path().join("baseline");
        let status = std::process::Command::new(&binary)
            .args(["benchmark", "--lane", "c", "--group", "components"])
            .args([
                "--sizes",
                "3",
                "--seeds",
                "1",
                "--warmup",
                "1",
                "--samples",
                "2",
            ])
            .args(["--min-free-mib", "64", "--out"])
            .arg(&baseline)
            .status()
            .expect("The benchmark runs");
        assert!(status.success(), "The baseline benchmark passes");
        let file = baseline.join("report.json");
        let raw = std::fs::read(&file).expect("The report reads");
        let mut report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        report["schema"] = serde_json::json!(99);
        std::fs::write(&file, serde_json::to_vec(&report).expect("It encodes"))
            .expect("The baseline writes");
        let out = work.path().join("candidate");
        let status = std::process::Command::new(&binary)
            .args(["benchmark", "--lane", "c", "--group", "components"])
            .args([
                "--sizes",
                "3",
                "--seeds",
                "1",
                "--warmup",
                "1",
                "--samples",
                "2",
            ])
            .args(["--min-free-mib", "64", "--baseline"])
            .arg(&file)
            .arg("--out")
            .arg(&out)
            .status()
            .expect("The benchmark runs");
        assert_eq!(status.code(), Some(1), "A bad schema stops the command");
        let raw = std::fs::read(out.join("report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["outcome"], "harness_error");
        let detail = report["detail"].as_str().expect("The detail exists");
        assert!(
            detail.contains(&file.display().to_string()),
            "The detail names the file: {detail}"
        );
    }

    /// An incompatible baseline names the differing setting.
    #[test]
    fn an_incompatible_baseline_names_the_setting() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let baseline = work.path().join("baseline");
        let status = std::process::Command::new(&binary)
            .args(["benchmark", "--lane", "c", "--group", "components"])
            .args([
                "--sizes",
                "3",
                "--seeds",
                "1",
                "--warmup",
                "1",
                "--samples",
                "2",
            ])
            .args(["--min-free-mib", "64", "--out"])
            .arg(&baseline)
            .status()
            .expect("The benchmark runs");
        assert!(status.success(), "The baseline benchmark passes");
        let raw = std::fs::read(baseline.join("report.json")).expect("The report reads");
        let mut report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        report["configuration"]["iterations"] = serde_json::json!(7);
        let changed = work.path().join("changed.json");
        std::fs::write(&changed, serde_json::to_vec(&report).expect("It encodes"))
            .expect("The baseline writes");
        let out = work.path().join("candidate");
        let status = std::process::Command::new(&binary)
            .args(["benchmark", "--lane", "c", "--group", "components"])
            .args([
                "--sizes",
                "3",
                "--seeds",
                "1",
                "--warmup",
                "1",
                "--samples",
                "2",
            ])
            .args(["--min-free-mib", "64", "--baseline"])
            .arg(&changed)
            .arg("--out")
            .arg(&out)
            .status()
            .expect("The benchmark runs");
        assert_eq!(status.code(), Some(1), "A mismatch stops the command");
        let raw = std::fs::read(out.join("report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["outcome"], "unverified");
        let detail = report["detail"].as_str().expect("The detail exists");
        assert!(
            detail.contains("iterations setting is") && detail.contains(", not "),
            "The detail names both settings: {detail}"
        );
    }

    /// A binary that cannot start reads as absent.
    #[test]
    fn a_binary_that_cannot_start_reads_as_absent() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "tools", "--z3", "/etc/hosts"])
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The probe runs");
        assert_eq!(output.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let z3 = report["tools"]
            .as_array()
            .expect("The tools list exists")
            .iter()
            .find(|tool| tool["name"] == "z3")
            .expect("The z3 entry exists");
        assert_eq!(z3["available"], false, "The binary cannot start");
        let detail = report["detail"].as_str().expect("The detail exists");
        assert!(detail.contains("z3"), "The detail names z3: {detail}");
    }

    /// A failed version probe keeps the binary available.
    #[test]
    fn a_failed_version_probe_keeps_the_binary_available() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "tools", "--charon", "/usr/bin/true"])
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The probe runs");
        assert_eq!(output.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let charon = report["tools"]
            .as_array()
            .expect("The tools list exists")
            .iter()
            .find(|tool| tool["name"] == "charon")
            .expect("The Charon entry exists");
        assert_eq!(charon["available"], true, "The binary exists");
        assert_eq!(charon["resolved"], "/usr/bin/true");
        let error = charon["error"]
            .as_str()
            .expect("The version failure is recorded");
        assert!(
            error.contains("Version probe failed"),
            "The error names the probe: {error}"
        );
    }

    /// A bad checkout names its path.
    #[test]
    fn a_bad_checkout_names_its_path() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let absent = work.path().join("absent");
        let output = std::process::Command::new(&binary)
            .args(["validate", "tools", "--vermilion"])
            .arg(&absent)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The probe runs");
        assert_eq!(output.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let entry = report["tools"]
            .as_array()
            .expect("The tools list exists")
            .iter()
            .find(|tool| tool["name"] == "vermilion")
            .expect("The Vermilion entry exists");
        let error = entry["error"].as_str().expect("The entry keeps an error");
        assert!(
            error.contains(&absent.display().to_string()),
            "The error names the path: {error}"
        );
    }

    /// An existing output directory names itself and the remedy.
    #[test]
    fn an_existing_output_directory_names_the_remedy() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let out = work.path().join("out");
        std::fs::create_dir(&out).expect("The output exists");
        let output = std::process::Command::new(&binary)
            .args(["run", "--cases", "1", "--out"])
            .arg(&out)
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        let expected = format!(
            "The output path already exists at {}, so the command needs another path",
            out.display()
        );
        assert!(
            stderr.contains(&expected),
            "The error names the remedy: {stderr}"
        );
    }

    /// An absent Verus root reports unavailable and names the path.
    #[test]
    fn an_absent_verus_root_names_its_path() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/formal-verification.md"),
        )
        .expect("The formal verification guide reads");
        assert!(
            text.contains("An absent `verus-artifact --verus-root` reports `unavailable`"),
            "The guide keeps the Verus root rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "verus-artifact", "--proofs-root"])
            .arg(work.path().join("proofs"))
            .args(["--verus-root", "/definitely/absent"])
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check runs");
        assert_eq!(output.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["outcome"], "unavailable");
        let detail = report["detail"].as_str().expect("The detail exists");
        assert!(
            detail.contains("/definitely/absent"),
            "The detail names the path: {detail}"
        );
    }

    /// A missing tool reports unavailable and keeps its exact error.
    #[test]
    fn a_missing_tool_keeps_its_exact_error() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("Missing tools produce `unavailable` and exit 1."),
            "The guide keeps the missing tool rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let absent = work.path().join("absent");
        let output = std::process::Command::new(&binary)
            .args(["validate", "tools", "--min-free-mib", "0", "--charon"])
            .arg(&absent)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The probe runs");
        assert_eq!(output.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["outcome"], "unavailable");
        let tools = report["tools"].as_array().expect("The tools list exists");
        let names: Vec<&str> = tools
            .iter()
            .map(|tool| tool["name"].as_str().expect("A tool names itself"))
            .collect();
        assert_eq!(
            names,
            [
                "charon",
                "eurydice",
                "aeneas",
                "scylla",
                "verus",
                "vermilion",
                "lean",
                "lake",
                "z3"
            ],
            "The probe keeps the documented tool set"
        );
        let charon = tools
            .iter()
            .find(|tool| tool["name"] == "charon")
            .expect("The Charon entry exists");
        assert_eq!(charon["available"], false);
        assert_eq!(
            charon["requested"],
            absent.display().to_string(),
            "The entry keeps the explicit path"
        );
        let error = charon["error"].as_str().expect("The entry keeps an error");
        assert!(
            error.contains(&absent.display().to_string()),
            "The error names the path: {error}"
        );
    }

    /// An absent corpus manifest is an invalid argument that names the path.
    #[test]
    fn an_absent_corpus_manifest_is_an_invalid_argument() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("An absent, unreadable, or malformed manifest is an invalid input, and the error names its path."),
            "The guide keeps the manifest rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let absent = work.path().join("absent.json");
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--min-free-mib", "0", "--out"])
            .arg(work.path().join("out"))
            .args(["campaign", "--manifest"])
            .arg(&absent)
            .output()
            .expect("The campaign starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&absent.display().to_string()),
            "The error names the path: {stderr}"
        );
    }

    /// An absent Vermilion root reports unavailable and names the script.
    #[test]
    fn an_absent_vermilion_root_names_the_script() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/proof-workflows.md"),
        )
        .expect("The proof workflow guide reads");
        assert!(
            text.contains("An absent `--vermilion-root` reports `unavailable`"),
            "The guide keeps the Vermilion rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "ecosystem", "--min-free-mib", "0", "--out"])
            .arg(work.path().join("out"))
            .args(["verdicts", "--vermilion-root", "/definitely/absent"])
            .output()
            .expect("The ecosystem check runs");
        assert_eq!(output.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["outcome"], "unavailable");
        let detail = report["detail"].as_str().expect("The detail exists");
        assert!(
            detail.contains("/scripts/run_differential.py"),
            "The detail names the script: {detail}"
        );
    }

    /// An absent debug record reports unavailable and names its path.
    #[test]
    fn an_absent_debug_record_names_its_path() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        // A path without symbolic link components, so absence decides the outcome.
        let absent = std::path::Path::new("/definitely/absent.json");
        let output = std::process::Command::new(&binary)
            .args(["validate", "mir", "--debug-toolchain", "1.99.0"])
            .args(["--debug-provenance"])
            .arg(absent)
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The MIR check runs");
        assert_eq!(output.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let debug = report["configurations"]
            .as_array()
            .expect("The configurations exist")
            .iter()
            .find(|configuration| configuration["role"] == "debug")
            .expect("The debug configuration exists");
        assert_eq!(debug["resolution"]["outcome"], "unavailable");
        let detail = debug["resolution"]["detail"]
            .as_str()
            .expect("The resolution names a detail");
        assert!(
            detail.contains(&absent.display().to_string()),
            "The detail names the path: {detail}"
        );
    }

    /// An absent candidate input is an invalid argument that names the path.
    #[test]
    fn an_absent_candidate_input_is_an_invalid_argument() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains(
                "An absent `native-candidate` input is an invalid argument that names its path."
            ),
            "The guide keeps the absent input rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let absent = work.path().join("absent.s");
        let output = std::process::Command::new(&binary)
            .args(["native-candidate", "--case"])
            .arg(work.path().join("absent.json"))
            .args(["--assembly"])
            .arg(&absent)
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The candidate starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&absent.display().to_string())
                || stderr.contains(&work.path().join("absent.json").display().to_string()),
            "The message names an input path: {stderr}"
        );
    }

    /// A timed-out cache-protocol report names the stopped case.
    #[test]
    fn a_timed_out_cache_protocol_report_names_the_case() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("A stopped case writes its name into `detail`"),
            "The guide keeps the stopped case rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "cache-protocol", "--timeout-ms", "1"])
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check runs");
        assert_eq!(output.status.code(), Some(1), "A timeout is not a pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["outcome"], "timeout", "The outcome is a timeout");
        let detail = report["detail"].as_str().expect("The detail exists");
        assert!(
            detail.starts_with("Case ") && detail.ends_with(" ended with timeout."),
            "The detail names the case and its outcome: {detail}"
        );
    }

    /// A malformed case record names its path.
    #[test]
    fn a_malformed_regression_case_names_its_path() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let bundle = work.path().join("case-bundle");
        std::fs::create_dir(&bundle).expect("The bundle directory forms");
        std::fs::write(bundle.join("case.json"), b"x").expect("The record writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "regression", "--bundle"])
            .arg(&bundle)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Decode the case program at") && stderr.contains("case.json"),
            "The refusal names the record: {stderr}"
        );
    }

    /// A bundle record that does not decode reports a harness error.
    #[test]
    fn a_bundle_record_that_does_not_decode_reports_a_harness_error() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let bundle = work.path().join("thin");
        std::fs::create_dir(&bundle).expect("The bundle directory forms");
        std::fs::write(
            bundle.join("failure.json"),
            br#"{"eligibility":"pass","reference_outcome":"pass"}"#,
        )
        .expect("The record writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "regression", "--bundle"])
            .arg(&bundle)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(1), "The check reports a failure");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["outcome"], "harness_error", "No compiler ran");
        let detail = report["detail"].as_str().expect("The detail exists");
        assert!(
            detail.contains("Decode the failure record at") && detail.contains("failure.json"),
            "The detail names the record: {detail}"
        );
    }

    /// A bundle with no recognized record names itself.
    #[test]
    fn a_bundle_without_a_record_names_its_path() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let bundle = work.path().join("empty-bundle");
        std::fs::create_dir(&bundle).expect("The bundle directory forms");
        let output = std::process::Command::new(&binary)
            .args(["validate", "regression", "--bundle"])
            .arg(&bundle)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("holds no failure.json, trial.json, or case.json")
                && stderr.contains("empty-bundle"),
            "The refusal names the bundle: {stderr}"
        );
    }

    /// An absent replay bundle is an invalid argument that names case.json.
    #[test]
    fn an_absent_replay_bundle_is_an_invalid_argument() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let absent = work.path().join("absent");
        let output = std::process::Command::new(&binary)
            .args(["replay"])
            .arg(&absent)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The replay starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        let expected = absent.join("case.json").display().to_string();
        assert!(
            stderr.contains(&expected),
            "The message names {expected}: {stderr}"
        );
    }

    /// The bundle table names every generated file.
    #[test]
    fn the_bundle_table_names_every_generated_file() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/results.md"),
        )
        .expect("The results guide reads");
        let table = text
            .split("## Replay bundles")
            .nth(1)
            .expect("The bundle table exists");
        let table = table
            .split("<!-- ste-enable")
            .next()
            .expect("The table ends");
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let out = work.path().join("bundle");
        let output = std::process::Command::new(&binary)
            .args(["generate", "--seed", "42", "--size", "24", "--out"])
            .arg(&out)
            .output()
            .expect("The generation runs");
        assert!(output.status.success(), "The bundle writes");
        for entry in std::fs::read_dir(&out).expect("The bundle lists") {
            let name = entry
                .expect("The entry reads")
                .file_name()
                .to_string_lossy()
                .into_owned();
            assert!(
                table.contains(&format!("`{name}`")),
                "The bundle table names {name}"
            );
        }
    }

    /// A malformed reduction report names its file.
    #[test]
    fn a_malformed_reduction_report_names_its_file() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let run = std::process::Command::new(&binary)
            .args(["run", "--lane", "clif", "--cases", "1", "--size", "256"])
            .args(["--timeout-ms", "1", "--out"])
            .arg(work.path().join("run"))
            .output()
            .expect("The run starts");
        assert!(run.status.code().is_some_and(|code| code != 0), "It fails");
        let bundle = work.path().join("run/failures/case-000000-seed-1");
        std::fs::write(bundle.join("report.json"), b"bad").expect("The report writes");
        let output = std::process::Command::new(&binary)
            .arg("reduce")
            .arg(&bundle)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The reduction starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The report schema does not decode at ")
                && stderr.contains("report.json: "),
            "The error names the file: {stderr}"
        );
    }

    /// A malformed replay case names its file.
    #[test]
    fn a_malformed_replay_case_names_its_file() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let bundle = work.path().join("bundle");
        let generated = std::process::Command::new(&binary)
            .args(["generate", "--seed", "1", "--size", "3", "--out"])
            .arg(&bundle)
            .output()
            .expect("The generation runs");
        assert_eq!(generated.status.code(), Some(0), "The bundle writes");
        std::fs::write(bundle.join("case.json"), b"bad").expect("The case writes");
        let output = std::process::Command::new(&binary)
            .args(["replay"])
            .arg(&bundle)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The replay starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The case schema does not decode at ")
                && stderr.contains("case.json: "),
            "The error names the file: {stderr}"
        );
    }

    /// A malformed failure record names its file.
    #[test]
    fn a_malformed_failure_record_names_its_file() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let bundle = work.path().join("bundle");
        std::fs::create_dir(&bundle).expect("The bundle opens");
        let record = bundle.join("failure.json");
        std::fs::write(&record, b"not json").expect("The record writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "regression", "--min-free-mib", "0", "--bundle"])
            .arg(&bundle)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Decode ") && stderr.contains("failure.json: "),
            "The error names the file: {stderr}"
        );
    }

    /// A guided storage stop names its numbers.
    #[test]
    fn a_guided_storage_stop_names_its_numbers() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains(
                "A storage stop reports the used bytes, the maximum, and the free space."
            ),
            "The guide keeps the stop fields"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["guided", "--cases", "1", "--size", "3"])
            .args(["--min-free-mib", "64", "--max-storage-mib", "1", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The guided check starts");
        assert_eq!(output.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/guided.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["storage_limited"], true);
        let reason = report["stop_reason"]
            .as_str()
            .expect("The stop names a reason");
        for part in ["used ", "maximum ", "free ", "minimum free "] {
            assert!(reason.contains(part), "The reason names {part}: {reason}");
        }
        assert!(
            reason.contains("The storage budget stopped the command"),
            "The reason: {reason}"
        );
        assert!(report["storage_usage"]["used_bytes"].is_number());
        assert_eq!(report["storage_limits"]["max_bytes"], 1024 * 1024);
    }

    /// A failed Clif worker names its status.
    #[test]
    fn a_failed_clif_worker_names_its_status() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/results.md"),
        )
        .expect("The results guide reads");
        assert!(
            text.contains(
                "A failed Clif or Wasm worker names its last output line or its status in the note."
            ),
            "The guide keeps the note rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "clif", "--cases", "1", "--size", "256"])
            .args(["--timeout-ms", "1", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert!(
            output.status.code().is_some_and(|code| code != 0),
            "It fails"
        );
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let observation = &report["results"][0]["observations"][0];
        assert_eq!(observation["outcome"], "timeout");
        let note = observation["note"].as_str().expect("The note exists");
        assert!(
            note.contains("status Timeout"),
            "The note names the status: {note}"
        );
    }

    /// An unsupported reduction names its cause.
    #[test]
    fn an_unsupported_reduction_names_its_cause() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("An unsupported failure prints `The original report has no supported compiler defect.` and exits `1`."),
            "The guide keeps the unsupported rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let run = std::process::Command::new(&binary)
            .args(["run", "--lane", "clif", "--cases", "1", "--size", "256"])
            .args(["--timeout-ms", "1", "--out"])
            .arg(work.path().join("run"))
            .output()
            .expect("The run starts");
        assert!(run.status.code().is_some_and(|code| code != 0), "It fails");
        let reduce = std::process::Command::new(&binary)
            .arg("reduce")
            .arg(work.path().join("run/failures/case-000000-seed-1"))
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The reduction starts");
        assert_eq!(reduce.status.code(), Some(1), "The reduction stops");
        let stdout = String::from_utf8_lossy(&reduce.stdout);
        assert!(
            stdout.contains("The original report has no supported compiler defect."),
            "The output names the cause: {stdout}"
        );
        let raw = std::fs::read(work.path().join("out/reduction.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        for field in [
            "evaluations",
            "accepted_reductions",
            "attempts",
            "final_evaluation",
        ] {
            assert!(report.get(field).is_some(), "The report keeps {field}");
        }
    }

    /// A generated bundle keeps the CLIF lane and a finite timeout.
    #[test]
    fn a_generated_bundle_keeps_the_clif_lane_and_timeout() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let out = work.path().join("bundle");
        let output = std::process::Command::new(&binary)
            .args(["generate", "--seed", "42", "--size", "24", "--out"])
            .arg(&out)
            .output()
            .expect("The generation runs");
        assert!(
            output.status.success(),
            "The bundle writes: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let raw = std::fs::read(out.join("config.json")).expect("The configuration reads");
        let config: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(config["lane"].as_str(), Some("clif"), "The lane is CLIF");
        assert_eq!(
            config["timeout_ms"].as_u64(),
            Some(10_000),
            "The timeout is finite"
        );
    }

    /// The troubleshooting row names the make remedy.
    #[test]
    fn the_troubleshooting_row_names_the_make_remedy() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/getting-started.md"),
        )
        .expect("The getting started guide reads");
        assert!(
            text.contains("Verilator reports `tool 'make' not found`"),
            "The guide names the make symptom"
        );
        assert!(
            text.contains("Add GNU Make to `PATH`."),
            "The guide names the make remedy"
        );
    }

    /// The troubleshooting row names the chicken lane failure.
    #[test]
    fn the_troubleshooting_row_names_the_chicken_lane() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/getting-started.md"),
        )
        .expect("The getting started guide reads");
        assert!(
            text.contains(
                "the `chicken` lane and its native C candidates report `compiler_failure`"
            ),
            "The guide names the lane failure"
        );
    }

    /// A failure bundle keeps the driver sources.
    #[test]
    fn a_failure_bundle_keeps_the_driver_sources() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/results.md"),
        )
        .expect("The results guide reads");
        assert!(
            text.contains("| `DriverRocq.ml` | Rocq OCaml driver source |"),
            "The guide names the driver without a lane condition"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "clif", "--cases", "1", "--size", "256"])
            .args(["--timeout-ms", "1", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert!(
            output.status.code().is_some_and(|code| code != 0),
            "It fails"
        );
        let bundle = work.path().join("out/failures/case-000000-seed-1");
        for name in ["DriverRocq.ml", "DriverFstar.ml", "Extract.v"] {
            assert!(bundle.join(name).is_file(), "The bundle holds {name}");
        }
        assert!(!bundle.join("case.bend.c").exists(), "No Bend frontend ran");
    }

    /// A failure group key is a 16-character digest.
    #[test]
    fn a_failure_group_key_is_a_sixteen_character_digest() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/results.md"),
        )
        .expect("The results guide reads");
        assert!(
            text.contains("a 16-character digest of backend, outcome, phase, and exit codes"),
            "The guide keeps the digest rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "clif", "--cases", "1", "--size", "256"])
            .args(["--timeout-ms", "1", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert!(
            output.status.code().is_some_and(|code| code != 0),
            "It fails"
        );
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let groups = report["failure_groups"]
            .as_object()
            .expect("The groups exist");
        assert!(!groups.is_empty(), "A failure groups something");
        for (key, value) in groups {
            assert_eq!(key.len(), 16, "The key is 16 characters: {key}");
            assert!(
                key.chars().all(|character| character.is_ascii_hexdigit()),
                "The key is hexadecimal: {key}"
            );
            assert!(
                !value.as_array().expect("The names exist").is_empty(),
                "The group names a case"
            );
        }
    }

    /// A cg-gcc selection without its paths is an argument error.
    #[test]
    fn a_cg_gcc_selection_needs_its_paths() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("cg-gcc needs `--gcc-backend`, `--gcc-sysroot`, and `--gcc-library`."),
            "The guide names the three paths"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "matrix", "--backend", "cg-gcc", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The matrix check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(
                "The cg-gcc backend needs --gcc-backend, --gcc-sysroot, and --gcc-library"
            ),
            "The error names the three paths: {stderr}"
        );
    }

    /// The development table names documentation links.
    #[test]
    fn the_development_table_names_documentation_links() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/development.md"),
        )
        .expect("The development guide reads");
        assert!(
            text.contains("Rust tests, the Python suite, and documentation links"),
            "The table names every step"
        );
    }

    /// The benchmark guide limits its lane count.
    #[test]
    fn the_benchmark_guide_limits_its_lane_count() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("The table above lists the thirteen measured lanes."),
            "The guide scopes the thirteen lanes"
        );
        assert!(
            !text.contains("`--lane all` selects all thirteen lanes"),
            "The guide does not bound the all lane at thirteen"
        );
    }

    /// A benchmark row keeps five interval distributions.
    #[test]
    fn a_benchmark_row_keeps_five_interval_distributions() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains("cache state, and five interval distributions"),
            "The guide counts five distributions"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["benchmark", "--lane", "c", "--group", "components"])
            .args(["--sizes", "3", "--seeds", "1", "--warmup", "1"])
            .args(["--samples", "2", "--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The benchmark starts");
        assert_eq!(output.status.code(), Some(0), "The benchmark passes");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let row = &report["rows"][0];
        let distributions = row["distributions"]
            .as_object()
            .expect("The distributions exist");
        assert_eq!(
            distributions.len(),
            5,
            "The row keeps five distributions: {distributions:?}"
        );
    }

    /// An absent proof closure names its path.
    #[test]
    fn an_absent_wasm_closure_names_its_path() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "wasm-proof", "--proofs-root"])
            .arg("/definitely/absent")
            .args(["--generation", "switch", "--seed", "21"])
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(1), "The check does not pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let detail = report["detail"]
            .as_str()
            .expect("The detail names the cause");
        assert!(
            detail.contains("The WasmCert closure is absent at /definitely/absent"),
            "The detail names the path: {detail}"
        );
    }

    /// An absent cache trace is an invalid argument.
    #[test]
    fn an_absent_cache_trace_is_an_invalid_argument() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "cache-protocol", "--trace"])
            .arg("/definitely/absent.json")
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The cache trace is absent at /definitely/absent.json"),
            "The error names the path: {stderr}"
        );
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains(
                "An absent `--trace` file is an invalid argument, and the error names its path."
            ),
            "The guide names the trace rule"
        );
    }

    /// The source-fuzz family owns its storage options.
    #[test]
    fn the_source_fuzz_family_owns_its_storage_options() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md"),
        )
        .expect("The command reference reads");
        assert!(
            text.contains("`--max-storage-mib`, and `--min-free-mib` belong to the family"),
            "The guide names the storage options"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let output = std::process::Command::new(&binary)
            .args(["validate", "source-fuzz", "--help"])
            .output()
            .expect("The help starts");
        let help = String::from_utf8_lossy(&output.stdout);
        for option in ["--max-storage-mib", "--min-free-mib"] {
            assert!(help.contains(option), "The family exposes {option}");
        }
    }

    /// Repeated Wasm calls name both needs.
    #[test]
    fn repeated_wasm_calls_name_both_needs() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["benchmark", "--lane", "wasm", "--group", "components"])
            .args(["--wasm-invocations", "3", "--sizes", "3", "--seeds", "1"])
            .args(["--warmup", "1", "--samples", "2", "--min-free-mib", "64"])
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The benchmark starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Repeated Wasm calls need --lane wasm and --group compilers"),
            "The error names both needs: {stderr}"
        );
    }

    /// The concurrent bounds keep the documented ranges.
    #[test]
    fn the_concurrent_bounds_keep_the_documented_ranges() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("`--actors` and `--keys` accept two or three and default to two."),
            "The guide keeps the actor range"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "cache-protocol", "--actors", "3", "--keys", "2"])
            .args(["--timeout-ms", "120000", "--min-free-mib", "128", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The model starts");
        assert_eq!(output.status.code(), Some(0), "The model passes");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let bounds = &report["concurrent_bounds"];
        assert_eq!(bounds["actor_range_inclusive"], serde_json::json!([2, 3]));
        assert_eq!(bounds["key_range_inclusive"], serde_json::json!([2, 3]));
        assert_eq!(bounds["default_actors"], 2);
        assert_eq!(bounds["default_keys"], 2);
        assert_eq!(bounds["selected"]["actors"], 3);
    }

    /// A comparison row keeps the documented latency fields.
    #[test]
    fn a_comparison_row_keeps_the_documented_fields() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmark guide reads");
        assert!(
            text.contains(
                "Each comparison row under `comparison.rows` keeps `key`, `baseline_p50_ns`, `current_p50_ns`, `percent_change`, and `outcome`."
            ),
            "The guide keeps the row fields"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let args = [
            "benchmark",
            "--lane",
            "c",
            "--group",
            "components",
            "--sizes",
            "3",
            "--seeds",
            "1",
            "--warmup",
            "1",
            "--samples",
            "2",
            "--min-free-mib",
            "64",
        ];
        let first = std::process::Command::new(&binary)
            .args(args)
            .arg("--out")
            .arg(work.path().join("baseline"))
            .output()
            .expect("The baseline starts");
        assert_eq!(first.status.code(), Some(0), "The baseline passes");
        let second = std::process::Command::new(&binary)
            .args(args)
            .arg("--baseline")
            .arg(work.path().join("baseline/report.json"))
            .arg("--out")
            .arg(work.path().join("current"))
            .output()
            .expect("The comparison starts");
        assert_eq!(second.status.code(), Some(0), "The comparison passes");
        let raw = std::fs::read(work.path().join("current/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let rows = report["comparison"]["rows"]
            .as_array()
            .expect("The rows exist");
        assert!(!rows.is_empty(), "The comparison keeps a row");
        let row = &rows[0];
        for field in [
            "key",
            "baseline_p50_ns",
            "current_p50_ns",
            "percent_change",
            "outcome",
        ] {
            assert!(row.get(field).is_some(), "The row keeps {field}");
        }
        assert_eq!(row["outcome"], "compared");
        assert!(
            row["percent_change"].is_number(),
            "The row keeps a numeric change"
        );
        let top = report["rows"].as_array().expect("The workload rows exist");
        assert!(!top.is_empty(), "The report keeps a workload row");
        assert!(
            top[0].get("baseline_p50_ns").is_none(),
            "A top-level row carries no percentage change"
        );
        assert_eq!(top[0]["outcome"], "pass");
    }

    /// The revisions report keeps its cache evidence.
    #[test]
    fn the_revisions_report_keeps_its_cache_evidence() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("Reports retain cache state, executable hashes, readiness, and cache protocol traces."),
            "The guide keeps the revisions evidence rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "revisions", "--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(0), "The revisions pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert!(
            report["cache_reuse"].is_string(),
            "The report keeps cache state"
        );
        assert!(
            report["compiler_execution"].is_string(),
            "The report keeps readiness"
        );
        assert!(
            report["cache_protocol"].is_array(),
            "The report keeps protocol traces"
        );
        let observation = &report["observations"][0];
        assert!(
            observation["compiler_blake3"].is_string(),
            "The observation keeps the compiler hash"
        );
    }

    /// The cache trace keeps the documented bounds.
    #[test]
    fn the_cache_trace_keeps_the_documented_bounds() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("Inputs allow 4 MiB, 4,096 events, and 255 requests."),
            "The guide keeps the trace bounds"
        );
        let source = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/validation/cache_protocol/trace.rs"),
        )
        .expect("The trace source reads");
        assert!(
            source.contains("MAX_TRACE_BYTES: u64 = 4 * 1024 * 1024"),
            "The trace keeps 4 MiB"
        );
        assert!(
            source.contains("MAX_EVENTS: usize = 4096"),
            "The trace keeps 4,096 events"
        );
        assert!(
            source.contains("MAX_REQUESTS: u16 = 255"),
            "The trace keeps 255 requests"
        );
    }

    /// The cache protocol report keeps its four fields.
    #[test]
    fn the_cache_protocol_report_keeps_its_four_fields() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("The cache protocol report holds `cases`, `checker`, `assumptions`, and `concurrent_bounds`."),
            "The guide names the fields beside the cache protocol"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "cache-protocol", "--timeout-ms", "120000"])
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(0), "The model passes");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        for field in ["cases", "checker", "assumptions", "concurrent_bounds"] {
            assert!(report.get(field).is_some(), "The report holds {field}");
        }
    }

    /// The validation guide names the daemon tool directory default.
    #[test]
    fn the_validation_guide_names_the_daemon_tools_default() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains(
                "`--daemon-tools` selects the daemon tool directory, with `.tools/bin` by default."
            ),
            "The guide names the default"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let output = std::process::Command::new(&binary)
            .args(["validate", "revisions", "--help"])
            .output()
            .expect("The help starts");
        let help = String::from_utf8_lossy(&output.stdout);
        assert!(
            help.contains("--daemon-tools") && help.contains("[default: .tools/bin]"),
            "The help states the default: {help}"
        );
    }

    /// A bundle without a failure keeps an unverified record.
    #[test]
    fn a_bundle_without_a_failure_keeps_an_unverified_record() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains(
                "A bundle without a supported failure keeps `unverified` in its `original` record."
            ),
            "The guide names the unverified record"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let run = std::process::Command::new(&binary)
            .args(["run", "--lane", "clif", "--cases", "1", "--size", "256"])
            .args(["--timeout-ms", "1", "--out"])
            .arg(work.path().join("run"))
            .output()
            .expect("The run starts");
        assert!(run.status.code().is_some_and(|code| code != 0), "It fails");
        let regression = std::process::Command::new(&binary)
            .args(["validate", "regression", "--min-free-mib", "0", "--bundle"])
            .arg(work.path().join("run/failures/case-000000-seed-1"))
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The regression starts");
        assert_eq!(regression.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["original"]["outcome"], "unverified");
        assert_eq!(report["classification"], "no_reproduced_failure");
    }

    /// The release guide names every check step.
    #[test]
    fn the_release_guide_names_every_check_step() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/releasing.md"),
        )
        .expect("The release guide reads");
        assert!(
            text.contains(
                "Rust and Nix format, Clippy, Rust tests, Python tests, and documentation links"
            ),
            "The guide names every step"
        );
        let task = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("devenv.nix"),
        )
        .expect("The task file reads");
        for step in [
            "cargo fmt --all -- --check",
            "nixfmt --check",
            "cargo clippy --locked --all-targets -- -D warnings",
            "cargo test --locked",
            "python3 -m unittest discover",
            "python3 nix/check-docs.py",
        ] {
            assert!(task.contains(step), "The task runs {step}");
        }
    }

    /// The coverage report keeps the export shape.
    #[test]
    fn the_coverage_report_keeps_the_export_shape() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/coverage.md"),
        )
        .expect("The coverage guide reads");
        assert!(
            text.contains("That export keeps `data`, `type`, and `version` at its top level."),
            "The guide keeps the export shape"
        );
    }

    /// A Rust observation keeps its build record.
    #[test]
    fn a_rust_observation_keeps_its_build_record() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/results.md"),
        )
        .expect("The results guide reads");
        assert!(
            text.contains("A Rust observation reports phase `execute` and keeps its build record under `rust_run`."),
            "The guide keeps the Rust record rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "rust", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "120000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The Rust lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let observation = &report["results"][0]["observations"][0];
        assert_eq!(observation["phase"], "execute");
        assert!(
            observation["rust_run"].is_object(),
            "The observation keeps rust_run"
        );
    }

    /// The datalog lane names its Souffle backends.
    #[test]
    fn the_datalog_lane_names_its_backends() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("`datalog-souffle-interpreter` evaluates with `souffle -D`."),
            "The guide keeps the interpreter rule"
        );
        assert!(
            text.contains("`datalog-souffle-compiled` builds a native executable"),
            "The guide keeps the compiled rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "datalog", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "900000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The datalog lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .map(|observation| {
                observation["backend"]
                    .as_str()
                    .expect("A backend names itself")
            })
            .collect();
        assert_eq!(
            backends,
            ["datalog-souffle-interpreter", "datalog-souffle-compiled"]
        );
    }

    /// The guided report keeps its top-level stop fields.
    #[test]
    fn the_guided_report_keeps_the_stop_fields() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains(
                "`guided.json` records limits, usage, `storage_limited`, and `stop_reason`."
            ),
            "The guide keeps the stop fields"
        );
        assert!(
            text.contains("Its results record trial removal state."),
            "The guide keeps the removal fields"
        );
    }

    /// A failed cache setup names the cache path.
    #[test]
    fn a_failed_cache_setup_names_the_path() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let file = work.path().join("not-a-directory");
        std::fs::write(&file, b"x").expect("The file writes");
        let cache = file.join("cache");
        let output = std::process::Command::new(&binary)
            .args(["guided", "--cases", "1", "--size", "3"])
            .args(["--min-free-mib", "64", "--build-cache"])
            .arg(&cache)
            .arg("--out")
            .arg(work.path().join("out"))
            .output()
            .expect("The guided check starts");
        assert_eq!(output.status.code(), Some(1), "It is not a pass");
        let raw = std::fs::read(work.path().join("out/guided.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let reason = report["stop_reason"]
            .as_str()
            .expect("The stop names a reason");
        assert!(
            reason.contains(&cache.display().to_string()),
            "The reason names the path: {reason}"
        );
    }

    /// The guided command owns the cache options.
    #[test]
    fn the_guided_command_owns_the_cache_options() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/coverage.md"),
        )
        .expect("The coverage guide reads");
        assert!(
            text.contains(
                "The `guided` command owns both options, and `coverage` does not accept them."
            ),
            "The guide keeps the option split"
        );
        let mut command = crate::Cli::command();
        for (name, expected) in [("guided", true), ("coverage", false)] {
            let sub = command
                .find_subcommand_mut(name)
                .unwrap_or_else(|| panic!("The {name} subcommand exists"));
            let has = sub
                .get_arguments()
                .any(|argument| argument.get_long() == Some("build-cache"));
            assert_eq!(has, expected, "The {name} command owns the flag or not");
        }
        let guided = command
            .find_subcommand("guided")
            .expect("The guided subcommand exists");
        let cache = guided
            .get_arguments()
            .find(|argument| argument.get_long() == Some("max-cache-mib"))
            .expect("The cache bound exists");
        assert_eq!(
            cache.get_default_values(),
            [std::ffi::OsStr::new("512")],
            "The guide keeps 512 MiB"
        );
        assert!(text.contains("| `--max-cache-mib N` | 512 MiB |"));
    }

    /// The checker table keeps the real case counts.
    #[test]
    fn the_checker_table_keeps_the_case_counts() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("`validate repair-protocol`, 36 cases"),
            "The guide keeps the repair count"
        );
        assert!(
            text.contains("`validate cache-protocol`, 10 cases"),
            "The guide keeps the cache count"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        for (check, expected) in [("repair-protocol", 36), ("cache-protocol", 10)] {
            let out = work.path().join(check);
            let status = std::process::Command::new(&binary)
                .args(["validate", check, "--min-free-mib", "64", "--out"])
                .arg(&out)
                .status()
                .expect("The check runs");
            assert!(status.success(), "The {check} check passes");
            let raw = std::fs::read(out.join("report.json")).expect("The report reads");
            let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
            let cases = report["cases"].as_array().expect("The cases exist").len();
            assert_eq!(cases, expected, "The {check} holds {expected} cases");
        }
    }

    /// The both lane selects Rust and CLIF candidates.
    #[test]
    fn the_both_lane_selects_rust_and_clif() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("The `both` lane selects Rust and CLIF."),
            "The guide keeps the both lane rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "both", "--cases", "1", "--size", "3"])
            .args(["--timeout-ms", "120000", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The run starts");
        assert_eq!(output.status.code(), Some(0), "The both lane passes");
        let raw = std::fs::read(work.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let backends: Vec<&str> = report["results"][0]["observations"]
            .as_array()
            .expect("The observations exist")
            .iter()
            .map(|observation| {
                observation["backend"]
                    .as_str()
                    .expect("A backend names itself")
            })
            .collect();
        assert!(backends.iter().any(|name| name.starts_with("rustc-")));
        assert!(backends.iter().any(|name| name.starts_with("clif-")));
        assert!(
            backends
                .iter()
                .all(|name| name.starts_with("rustc-") || name.starts_with("clif-"))
        );
    }

    /// The benchmark guide names the help defaults.
    #[test]
    fn the_benchmark_guide_names_the_help_defaults() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmarking guide reads");
        assert!(
            text.contains("two warm-up samples, and ten measured samples"),
            "The guide names the counts"
        );
        assert!(
            text.contains("It defaults to `100`."),
            "The guide names the iteration count"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let output = std::process::Command::new(&binary)
            .args(["benchmark", "--help"])
            .output()
            .expect("The help starts");
        let help = String::from_utf8_lossy(&output.stdout);
        assert!(
            text.contains("sizes `3,24,96`, seeds `1,17`"),
            "The guide names the starting set"
        );
        for (option, default) in [
            ("--sizes <SIZES>", "[default: 3,24,96]"),
            ("--seeds <SEEDS>", "[default: 1,17]"),
            ("--warmup <WARMUP>", "[default: 2]"),
            ("--samples <SAMPLES>", "[default: 10]"),
            ("--iterations <ITERATIONS>", "[default: 100]"),
        ] {
            let start = help
                .find(option)
                .unwrap_or_else(|| panic!("{option} exists"));
            let window = &help[start..(start + 140).min(help.len())];
            assert!(
                window.contains(default),
                "{option} keeps {default}: {window}"
            );
        }
    }

    /// The comparison names the documented workload statuses.
    #[test]
    fn the_comparison_names_the_documented_statuses() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/benchmarking.md"),
        )
        .expect("The benchmarking guide reads");
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let baseline = work.path().join("baseline");
        let output = std::process::Command::new(&binary)
            .args([
                "benchmark",
                "--lane",
                "c",
                "--group",
                "components",
                "--sizes",
                "3",
            ])
            .args(["--seeds", "1", "--warmup", "1", "--samples", "2"])
            .args(["--min-free-mib", "64", "--out"])
            .arg(&baseline)
            .output()
            .expect("The benchmark runs");
        assert!(
            output.status.success(),
            "The baseline benchmark passes: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let raw = std::fs::read(baseline.join("report.json")).expect("The report reads");
        let mut report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        report["rows"] = serde_json::json!([]);
        let empty = work.path().join("empty.json");
        std::fs::write(&empty, serde_json::to_vec(&report).expect("It encodes"))
            .expect("The baseline writes");
        let out = work.path().join("candidate");
        let status = std::process::Command::new(&binary)
            .args([
                "benchmark",
                "--lane",
                "c",
                "--group",
                "components",
                "--sizes",
                "3",
            ])
            .args([
                "--seeds",
                "1",
                "--warmup",
                "1",
                "--samples",
                "2",
                "--min-free-mib",
                "64",
                "--baseline",
            ])
            .arg(&empty)
            .arg("--out")
            .arg(&out)
            .status()
            .expect("The benchmark runs");
        assert!(status.success(), "New workloads still pass");
        let raw = std::fs::read(out.join("report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        let change = &report["comparison"]["rows"][0]["outcome"];
        assert_eq!(
            change.as_str(),
            Some("new_workload"),
            "An empty baseline keeps the documented status"
        );
        assert!(text.contains("`new_workload`"), "The guide names it");
    }

    /// A failed MIR report names the absent flag probe.
    #[test]
    fn a_failed_mir_report_names_the_flag_probe() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let out = work.path().join("out");
        let output = std::process::Command::new(&binary)
            .args(["validate", "mir", "--min-free-mib", "64", "--out"])
            .arg(&out)
            .output()
            .expect("The MIR check runs");
        if output.status.success() {
            return;
        }
        let raw = std::fs::read(out.join("report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("The report decodes");
        let detail = report["detail"]
            .as_str()
            .expect("The report names a detail");
        assert!(
            detail.contains("flag probe") || detail.contains("-Z"),
            "The detail names the flag probe: {detail}"
        );
    }

    /// The workflow guide names the generated input count of both scalar profiles.
    #[test]
    fn the_default_case_holds_the_documented_input_pairs() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("Generated cases use 128 input pairs."),
            "The guide keeps the input count"
        );
        assert!(
            text.contains("`--generation scalar` cases use 116 input pairs."),
            "The guide keeps the schema 1 input count"
        );
        let case = compiler_lab::case::generate_observed(1, 24);
        assert_eq!(case.inputs.len(), 128, "The default case holds 128 pairs");
        let case = compiler_lab::case::generate(1, 24);
        assert_eq!(case.inputs.len(), 116, "A scalar-v1 case holds 116 pairs");
    }

    /// The workflow lane table names only accepted lane values.
    #[test]
    fn the_lane_table_names_only_accepted_lanes() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let output = std::process::Command::new(&binary)
            .args(["run", "--lane", "bogus", "--out"])
            .arg(std::env::temp_dir().join("unused-lane"))
            .output()
            .expect("The run starts");
        let stderr = String::from_utf8_lossy(&output.stderr);
        let start = stderr.find("[possible values: ").expect("The values exist");
        let end = stderr[start..].find(']').expect("The list ends") + start;
        let accepted: Vec<&str> = stderr[start + 18..end].split(", ").collect();
        for lane in &accepted {
            assert!(
                text.contains(&format!("| `{lane}` |")),
                "The lane table names {lane}: {text:?}"
            );
        }
        let table = text
            .split("| Lane | Reference | Candidates |")
            .nth(1)
            .expect("The lane table exists");
        let table = table.split("\n\n").next().expect("The table ends");
        for line in table.lines().filter(|line| line.starts_with("| `")) {
            let name = line
                .trim_start_matches("| `")
                .split('`')
                .next()
                .expect("The row names a lane");
            assert!(
                accepted.contains(&name),
                "The lane table row {name} is accepted"
            );
        }
    }

    /// The campaign table matches the run help defaults.
    #[test]
    fn the_campaign_table_matches_the_run_help_defaults() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let output = std::process::Command::new(&binary)
            .args(["run", "--help"])
            .output()
            .expect("The help starts");
        let help = String::from_utf8_lossy(&output.stdout);
        for (option, default) in [
            ("--cases <CASES>", "[default: 32]"),
            ("--seed <SEED>", "[default: 1]"),
            ("--size <SIZE>", "[default: 24]"),
            ("--toolchain <TOOLCHAIN>", "[default: 1.99.0]"),
        ] {
            let start = help
                .find(option)
                .unwrap_or_else(|| panic!("{option} exists"));
            let window = &help[start..(start + 200).min(help.len())];
            assert!(
                window.contains(default),
                "{option} keeps {default}: {window}"
            );
        }
    }

    /// The storage table matches the help defaults.
    #[test]
    fn the_storage_table_matches_the_help_defaults() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        for command in ["guided", "self-test", "benchmark", "dataset"] {
            let output = std::process::Command::new(&binary)
                .args([command, "--help"])
                .output()
                .expect("The help starts");
            let help = String::from_utf8_lossy(&output.stdout);
            for default in ["[default: 2048]", "[default: 1024]"] {
                assert!(
                    help.contains(default),
                    "{command} keeps the documented storage {default}: {help}"
                );
            }
        }
    }

    /// The timeout table matches the help defaults.
    #[test]
    fn the_timeout_table_matches_the_help_defaults() {
        for (command, expected) in [
            ("run", "10000"),
            ("guided", "10000"),
            ("self-test", "300000"),
            ("benchmark", "30000"),
        ] {
            let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
                .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
            let output = std::process::Command::new(&binary)
                .args([command, "--help"])
                .output()
                .expect("The help starts");
            let help = String::from_utf8_lossy(&output.stdout);
            let default = format!("[default: {expected}]");
            assert!(
                help.contains(&default),
                "{command} keeps the documented timeout {default}: {help}"
            );
        }
    }

    /// The validation guide and the matrix help agree on the fixture default.
    #[test]
    fn the_matrix_default_names_three_fixtures() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("The default selects `aggregates`, `enums`, and `generics`."),
            "The guide keeps the fixture default"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let output = std::process::Command::new(&binary)
            .args(["validate", "matrix", "--help"])
            .output()
            .expect("The help starts");
        let help = String::from_utf8_lossy(&output.stdout);
        assert!(
            help.contains("The default selects aggregates, enums, and generics"),
            "The help states the default: {help}"
        );
    }

    /// A build-system adapter outside the documented set is an argument error.
    #[test]
    fn a_build_system_rejects_an_unknown_adapter() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let output = std::process::Command::new(&binary)
            .args(["validate", "build-system", "--adapter", "bogus", "--out"])
            .arg(root.path().join("out"))
            .output()
            .expect("The validation starts");
        assert_eq!(
            output.status.code(),
            Some(2),
            "An unknown adapter is an argument error"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        for adapter in [
            "mantle",
            "crane",
            "crate2nix",
            "naersk",
            "nixpkgs",
            "buck2",
            "bazel",
        ] {
            assert!(
                stderr.contains(adapter),
                "The error names {adapter}: {stderr}"
            );
        }
    }

    /// The results guide names the generated bundle files.
    #[test]
    fn a_generated_bundle_holds_the_documented_files() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/results.md"),
        )
        .expect("The results guide reads");
        assert!(
            text.contains("A generated bundle has no `tools.json` or `report.json`"),
            "The guide keeps the generated bundle rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let bundle = root.path().join("original");
        let output = std::process::Command::new(&binary)
            .args(["generate", "--seed", "1", "--size", "3", "--out"])
            .arg(&bundle)
            .output()
            .expect("The generate command starts");
        assert_eq!(
            output.status.code(),
            Some(0),
            "Generate needs a fresh directory"
        );
        for name in ["case.json", "config.json", "case.rs", "case.wasm"] {
            assert!(bundle.join(name).is_file(), "The bundle needs {name}");
        }
        for name in ["report.json", "tools.json"] {
            assert!(!bundle.join(name).exists(), "The bundle has no {name}");
        }
    }

    /// The campaign guide names every report field.
    #[test]
    fn a_campaign_report_holds_every_documented_field() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/results.md"),
        )
        .expect("The results guide reads");
        let documented = [
            "schema",
            "lab_version",
            "cranelift_version",
            "wasmtime_version",
            "host_os",
            "host_arch",
            "config",
            "tools",
            "seed",
            "size",
            "requested_cases",
            "completed_cases",
            "passed_cases",
            "failed_cases",
            "failure_groups",
            "results",
        ];
        for field in documented {
            assert!(
                text.contains(&format!("`{field}`")),
                "The guide names the {field} field"
            );
        }
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let status = std::process::Command::new(&binary)
            .args([
                "run", "--lane", "clif", "--cases", "1", "--size", "3", "--out",
            ])
            .arg(root.path().join("out"))
            .status()
            .expect("The campaign runs");
        assert_eq!(status.code(), Some(0), "The Clif campaign passes");
        let raw = std::fs::read(root.path().join("out/campaign.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("The report decodes");
        for field in documented {
            assert!(report.get(field).is_some(), "The report holds {field}");
        }
        assert_eq!(report["requested_cases"], 1);
        assert_eq!(report["completed_cases"], 1);
        assert_eq!(report["passed_cases"], 1);
        assert_eq!(report["failed_cases"], 0);
    }

    /// A missing pipeline binary reports unavailable.
    #[test]
    fn a_missing_pipeline_binary_reports_unavailable() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/proof-workflows.md"),
        )
        .expect("The proof guide reads");
        assert!(
            text.contains(
                "Missing binaries produce `unavailable` with exit 1, without substitute tools."
            ),
            "The guide keeps the missing-binary rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "pipeline", "--charon"])
            .arg("/definitely/absent")
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(1), "The check does not pass");
        let raw = std::fs::read(work.path().join("out/report.json")).expect("The report reads");
        let report: serde_json::Value = serde_json::from_slice(&raw).expect("It decodes");
        assert_eq!(report["outcome"], "unavailable");
        assert!(
            text.contains("The report keeps each missing binary in `errors`."),
            "The guide names the error list"
        );
        let errors = report["errors"].as_array().expect("The errors exist");
        assert!(
            errors.iter().any(|error| error.as_str().is_some_and(
                |text| text.contains("The charon binary is absent at /definitely/absent")
            )),
            "The error names the path"
        );
    }

    /// An absent repair trace is an invalid argument.
    #[test]
    fn an_absent_repair_trace_is_an_invalid_argument() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "repair-protocol", "--trace"])
            .arg("/definitely/absent.json")
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The repair trace is absent at /definitely/absent.json"),
            "The error names the path: {stderr}"
        );
    }

    /// An absent lifecycle trace is an invalid argument.
    #[test]
    fn an_absent_lifecycle_trace_is_an_invalid_argument() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .args(["validate", "lifecycle", "--trace"])
            .arg("/definitely/absent.json")
            .args(["--min-free-mib", "64", "--out"])
            .arg(work.path().join("out"))
            .output()
            .expect("The check starts");
        assert_eq!(output.status.code(), Some(2), "It is an invalid argument");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("The lifecycle trace is absent at /definitely/absent.json"),
            "The error names the path: {stderr}"
        );
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("The same rule holds for the lifecycle and repair trace imports."),
            "The guide names the rule"
        );
    }

    /// Each RTL lane names every stage that it can report.
    #[test]
    fn the_rtl_stage_lists_name_every_stage() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        for phrase in [
            "Each candidate closure passes four stages.",
            "The identity stage refuses a candidate closure whose digests match the reference closure.",
            "The interface stage reads every port declaration",
            "The first behavioural stage compares 64 boundary input pairs",
            "Each candidate closure passes five stages.",
            "The interface stage reads every port declaration and needs one 64-bit `x`",
            "the mapped netlist equivalent",
        ] {
            assert!(text.contains(phrase), "The guide names the stage: {phrase}");
        }
    }

    /// The lifecycle guide bounds an imported trace at 64 KiB.
    #[test]
    fn an_oversized_trace_is_rejected() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("at most 64 KiB and 128 events"),
            "The guide keeps the trace bounds"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        let trace = root.path().join("trace.json");
        let mut bytes = String::from("{\"events\":[]}");
        bytes.push_str(&" ".repeat(70 * 1024));
        std::fs::write(&trace, bytes).expect("The oversized trace writes");
        let output = std::process::Command::new(&binary)
            .args(["validate", "lifecycle", "--trace"])
            .arg(&trace)
            .args(["--min-free-mib", "0", "--out"])
            .arg(root.path().join("out"))
            .output()
            .expect("The check runs");
        assert_eq!(
            output.status.code(),
            Some(1),
            "An oversized trace is not a pass: stderr {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report =
            std::fs::read_to_string(root.path().join("out/report.json")).expect("The report reads");
        assert!(
            report.contains("The trace input exceeds 64 KiB"),
            "The report names the size bound: {report}"
        );
    }

    /// The storage guide splits the command set in two.
    #[test]
    fn the_storage_option_split_matches_the_guide() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("Ordinary `run`, `generate`, `replay`, and `reduce` commands do not expose these options."),
            "The guide keeps the storage split"
        );
        let mut command = crate::Cli::command();
        let guarded: [&str; 6] = [
            "guided",
            "coverage",
            "self-test",
            "benchmark",
            "dataset",
            "native-candidate",
        ];
        let ordinary: [&str; 4] = ["run", "generate", "replay", "reduce"];
        for (names, expected) in [(guarded.as_slice(), true), (ordinary.as_slice(), false)] {
            for name in names {
                let sub = command
                    .find_subcommand_mut(name)
                    .unwrap_or_else(|| panic!("The {name} subcommand exists"));
                let has = sub
                    .get_arguments()
                    .any(|argument| argument.get_long() == Some("max-storage-mib"));
                assert_eq!(has, expected, "{name} storage option presence");
            }
        }
    }

    /// The guides promise 128 input pairs in an ordinary generated case.
    #[test]
    fn an_ordinary_case_holds_the_documented_input_count() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("Generated cases use 128 input pairs."),
            "The guide keeps the documented count"
        );
        for seed in [1, 4] {
            let case = compiler_lab::case::generate_observed(seed, 24);
            assert_eq!(case.inputs.len(), 128, "The generated case count");
        }
        let switch = compiler_lab::case::generate(4, 24);
        assert!(
            switch.inputs.len() <= 128 && switch.inputs.len() > 116,
            "Switch boundaries stay within the documented 128 pairs"
        );
    }

    /// Compiletest-only options need the compiletest mode.
    #[test]
    fn compiletest_options_need_the_compiletest_mode() {
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let root = tempfile::tempdir().expect("A temporary directory");
        for option in ["--python", "--llvm-config", "--llvm-filecheck"] {
            let status = std::process::Command::new(&binary)
                .args([
                    "validate",
                    "conformance",
                    option,
                    "/definitely/absent",
                    "--out",
                ])
                .arg(root.path().join("out"))
                .status()
                .expect("The check runs");
            assert_eq!(
                status.code(),
                Some(2),
                "{option} must be an invalid argument"
            );
        }
    }

    /// A tactic supplement cannot stand alone, and it must name a real file.
    #[test]
    fn the_tactic_supplement_needs_a_proofs_root() {
        let mut command = crate::Cli::command();
        let error = command
            .try_get_matches_from_mut([
                "compiler-lab",
                "native-candidate",
                "--case",
                "case.json",
                "--assembly",
                "candidate.s",
                "--isolation",
                "darwin",
                "--out",
                "out",
                "--supplement",
                "supplement.json",
            ])
            .expect_err("A supplement without a proof root is rejected");
        let message = error.to_string();
        assert!(
            message.contains("--proofs-root"),
            "The rejection names --proofs-root: {message}"
        );
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/workflows.md"),
        )
        .expect("The workflow guide reads");
        assert!(
            text.contains("`--supplement` needs `--proofs-root` and an existing file."),
            "The guide states the supplement rule"
        );
    }

    /// The formal guide says an absent proof closure reports `unavailable`.
    #[test]
    fn an_absent_proof_closure_reports_unavailable() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/formal-verification.md"),
        )
        .expect("The formal guide reads");
        assert!(
            text.contains("An absent proof closure reports `unavailable`"),
            "The guide must keep the absent-closure rule"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        assert!(
            std::path::Path::new(&binary).exists(),
            "The CLI binary exists at {binary}"
        );
        for check in ["wasm-proof", "assembly-proof"] {
            let root = tempfile::tempdir().expect("A temporary directory");
            let out = root.path().join("out");
            let mut command = std::process::Command::new(&binary);
            command.args([
                "validate",
                check,
                "--proofs-root",
                "/definitely/absent-proof-root",
                "--min-free-mib",
                "64",
            ]);
            if check == "wasm-proof" {
                command.args(["--generation", "switch", "--seed", "21"]);
            }
            let status = command
                .arg("--out")
                .arg(&out)
                .status()
                .expect("The check runs");
            assert_eq!(
                status.code(),
                Some(1),
                "{check} must fail, not reject arguments"
            );
            let report = std::fs::read_to_string(out.join("report.json"))
                .unwrap_or_else(|_| panic!("{check} keeps its report"));
            assert!(
                report.contains("\"unavailable\""),
                "{check} reports unavailable"
            );
        }
    }

    /// The CI coverage table must name every workflow file.
    #[test]
    fn the_ci_table_lists_every_workflow() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/development.md"),
        )
        .expect("The development guide reads");
        let workflows = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/workflows");
        let mut missing = Vec::new();
        for entry in std::fs::read_dir(&workflows).expect("The workflow directory reads") {
            let path = entry.expect("A directory entry").path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !name.ends_with(".yml") {
                continue;
            }
            if !text.contains(name) {
                missing.push(name.to_owned());
            }
        }
        missing.sort();
        assert!(
            missing.is_empty(),
            "The CI table omits workflows: {missing:?}"
        );
        assert!(
            text.contains("protocols.yml") && text.contains("docs.yml"),
            "The table must name the protocol and documentation workflows"
        );
    }

    /// The relibc guide promises that its case, size, and seed defaults match `run`.
    #[test]
    fn relibc_shares_the_run_defaults() {
        let text = validation();
        assert!(
            text.contains("Case count, size, and seed defaults and bounds match `run`."),
            "The relibc section must keep the shared-defaults sentence"
        );
        let command = crate::Cli::command();
        let run = command
            .get_subcommands()
            .find(|sub| sub.get_name() == "run")
            .expect("The run subcommand exists");
        let relibc = command
            .get_subcommands()
            .find(|sub| sub.get_name() == "validate")
            .and_then(|sub| sub.get_subcommands().find(|sub| sub.get_name() == "relibc"))
            .expect("The relibc check exists");
        for long in ["cases", "size", "seed"] {
            let default = |sub: &clap::Command| {
                sub.get_arguments()
                    .find(|argument| argument.get_long() == Some(long))
                    .and_then(|argument| argument.get_default_values().first().cloned())
                    .map(|value| value.to_string_lossy().into_owned())
            };
            let expected = default(run);
            assert!(expected.is_some(), "run exposes --{long}");
            assert_eq!(
                default(relibc),
                expected,
                "relibc must share the run --{long} default"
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

    /// The snapshot guide names the stable refusal outcome, and the CLI matches it.
    #[test]
    fn a_stable_snapshot_refusal_is_unsupported() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/validation.md"),
        )
        .expect("The validation guide reads");
        assert!(
            text.contains("The stable default cannot pass `-Z` flags, and the command then reports `unsupported`."),
            "The guide names the stable refusal outcome"
        );
        let binary = std::env::var("CARGO_BIN_EXE_compiler-lab")
            .unwrap_or_else(|_| "target/debug/compiler-lab".to_owned());
        let work = tempfile::tempdir().expect("The work area opens");
        let output = std::process::Command::new(&binary)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["validate", "snapshots", "--out"])
            .arg(work.path().join("out"))
            .args(["capture", "--source", "src/integer.rs"])
            .output()
            .expect("The capture starts");
        assert_eq!(output.status.code(), Some(1), "The stable capture refuses");
        let report: serde_json::Value = serde_json::from_slice(
            &std::fs::read(work.path().join("out/report.json")).expect("The report reads"),
        )
        .expect("It decodes");
        assert_eq!(report["outcome"], "unsupported");
        let detail = report["detail"].as_str().expect("The detail reads");
        assert!(detail.ends_with('.'), "{detail}");
    }
}
