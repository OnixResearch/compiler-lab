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
        assert!(
            documented.len() > 20,
            "The reference table lists the options"
        );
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
