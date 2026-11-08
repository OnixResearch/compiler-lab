//! Compare the documented option defaults with the parsed command.

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use std::collections::BTreeMap;

    /// Each documented default must match the default that the run command parses.
    #[test]
    fn documented_defaults_match_the_run_command() {
        // Read at run time. An `include_str!` here would enter the build-input copy set.
        let reference =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md");
        let text = std::fs::read_to_string(reference).expect("The CLI reference reads");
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
        let reference =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-reference.md");
        let text = std::fs::read_to_string(reference).expect("The CLI reference reads");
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
