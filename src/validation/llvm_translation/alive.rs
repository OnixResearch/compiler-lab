use super::Verdict;
use crate::process::{OUTPUT_LIMIT, ProcessOutput, ProcessStatus};
use std::collections::BTreeMap;

pub(crate) fn llvm_major(version: &str) -> Option<u32> {
    for marker in ["LLVM version: ", "LLVM version ", "clang version "] {
        if let Some((_, tail)) = version.split_once(marker)
            && let Some(major) = tail.split('.').next().and_then(|v| v.trim().parse().ok())
        {
            return Some(major);
        }
    }
    None
}

pub(crate) fn classify(output: &ProcessOutput, has_loop: bool) -> Verdict {
    match output.status {
        ProcessStatus::Timeout => return Verdict::Timeout,
        ProcessStatus::StorageLimit => return Verdict::StorageLimit,
        _ => {}
    }
    if output.exit_code.is_none()
        || output.stdout_utf8 != Some(true)
        || output.stderr_utf8 != Some(true)
        || output.stdout.len() > OUTPUT_LIMIT
        || output.stderr.len() > OUTPUT_LIMIT
    {
        return Verdict::Unproved;
    }
    let text = format!("{}\n{}", output.stdout, output.stderr);
    let lower = text.to_ascii_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") {
        return Verdict::Timeout;
    }
    if lower.contains("unsupported")
        || lower.contains("not supported")
        || lower.contains("could not read bitcode")
        || lower.contains("file is broken")
        || lower.contains("unknown argument")
        || lower.contains("unknown command line")
    {
        return Verdict::Unsupported;
    }
    let summary = summary_counts(&text);
    if text.contains("Transformation doesn't verify!")
        && text.contains("Example:")
        && summary.is_some_and(|counts| counts[1] == 1 && counts[2] == 0 && counts[3] == 0)
    {
        return Verdict::CounterexampleUnreproduced;
    }
    if output.status != ProcessStatus::Success || text.contains("ERROR:") {
        return Verdict::Unproved;
    }
    if text.contains("Transformation seems to be correct!") && summary == Some([1, 0, 0, 0]) {
        if has_loop || lower.contains("bounded") || lower.contains("unroll") {
            Verdict::BoundedOnly
        } else {
            Verdict::Correct
        }
    } else {
        Verdict::Unproved
    }
}

fn summary_counts(text: &str) -> Option<[u64; 4]> {
    let (_, summary) = text.rsplit_once("Summary:")?;
    let mut counts = [None; 4];
    for line in summary.lines() {
        let line = line.trim();
        for (index, suffix) in [
            " correct transformations",
            " incorrect transformations",
            " failed-to-prove transformations",
            " Alive2 errors",
        ]
        .iter()
        .enumerate()
        {
            if let Some(number) = line.strip_suffix(suffix) {
                if counts[index].is_some() {
                    return None;
                }
                counts[index] = Some(number.parse().ok()?);
            }
        }
    }
    Some([counts[0]?, counts[1]?, counts[2]?, counts[3]?])
}

fn probe<'a>(ir: &'a str, entry: &str) -> Option<(&'a str, Vec<&'a str>)> {
    let mut inside = false;
    let mut header = None;
    let mut body = Vec::new();
    let marker = format!("@{entry}(");
    for line in ir.lines() {
        if line.starts_with("define ") && line.contains(&marker) {
            if header.is_some() {
                return None;
            }
            header = Some(line);
            inside = true;
        } else if inside && line.trim() == "}" {
            inside = false;
        } else if inside {
            body.push(line);
        }
    }
    Some((header?, body))
}

pub(super) fn concrete_abi(ir: &str, entry: &str) -> Option<(String, String, String)> {
    let (header, _) = probe(ir, entry)?;
    let (prefix, tail) = header.split_once(&format!("@{entry}("))?;
    let (arguments, suffix) = tail.split_once(')')?;
    let arguments: Vec<_> = arguments.split(',').map(str::trim).collect();
    if arguments.len() != 2
        || !arguments.iter().all(|argument| {
            let mut words = argument.split_whitespace();
            words.next() == Some("i64")
                && words.next().is_some_and(|word| word.starts_with('%'))
                && words.next().is_none()
        })
    {
        return None;
    }
    let args = arguments
        .iter()
        .map(|argument| argument.replacen("i64 ", "i64 noundef ", 1))
        .collect::<Vec<_>>()
        .join(", ");
    let changed = format!("{prefix}@{entry}({args}){suffix}");
    Some((ir.replacen(header, &changed, 1), header.to_owned(), changed))
}

pub(crate) fn counterexample(ir: &str, text: &str, entry: &str) -> Option<[u64; 2]> {
    let (header, _) = probe(ir, entry)?;
    let (_, arguments) = header.split_once(&format!("@{entry}("))?;
    let (arguments, _) = arguments.split_once(')')?;
    let names: Vec<_> = arguments
        .split(',')
        .map(|argument| {
            let name = argument.split_whitespace().last()?;
            name.starts_with('%').then_some(name)
        })
        .collect::<Option<Vec<_>>>()?;
    if names.len() != 2 {
        return None;
    }
    let (_, example) = text.split_once("Example:")?;
    let example = example.split("Source:").next()?;
    let mut values = BTreeMap::new();
    for line in example.lines() {
        let line = line.trim();
        if let Some((name, value)) = line
            .strip_prefix("i64 ")
            .and_then(|s| s.split_once(" = #x"))
        {
            let name = name.split_whitespace().last()?;
            if !name.starts_with('%') {
                return None;
            }
            let end = value
                .find(|character: char| !character.is_ascii_hexdigit())
                .unwrap_or(value.len());
            let hex = &value[..end];
            if hex.is_empty() || hex.len() > 16 {
                return None;
            }
            if values
                .insert(name, u64::from_str_radix(hex, 16).ok()?)
                .is_some()
            {
                return None;
            }
        }
    }
    let lookup = |name: &str| {
        values.get(name).copied().or_else(|| {
            let number = name.strip_prefix('%')?;
            if !number.chars().all(|character| character.is_ascii_digit()) {
                return None;
            }
            values.get(format!("%#{number}").as_str()).copied()
        })
    };
    Some([lookup(names[0])?, lookup(names[1])?])
}

pub(super) fn inject_masked_shift(ir: &str, entry: &str) -> Option<(String, String, String)> {
    let (_, body) = probe(ir, entry)?;
    for line in &body {
        let Some((_, instruction)) = line
            .split_once(" = shl i64 ")
            .or_else(|| line.split_once(" = shl nuw i64 "))
        else {
            continue;
        };
        let (_, amount) = instruction.split_once(',')?;
        let amount = amount.trim();
        if !masked_amount(amount, &body, 8) {
            continue;
        }
        let new = line
            .replacen("shl nuw i64", "lshr i64", 1)
            .replacen("shl i64", "lshr i64", 1);
        if ir.matches(*line).count() != 1 {
            return None;
        }
        return Some((ir.replacen(*line, &new, 1), (*line).to_owned(), new));
    }
    None
}

fn masked_amount(value: &str, body: &[&str], depth: u8) -> bool {
    if depth == 0 {
        return false;
    }
    body.iter().any(|definition| {
        let Some((result, expression)) = definition.split_once(" = ") else {
            return false;
        };
        if result.trim() != value {
            return false;
        }
        if let Some(operands) = expression.strip_prefix("and i64 ") {
            return operands.split(',').any(|operand| operand.trim() == "63");
        }
        if let Some((left, right)) = expression
            .strip_prefix("xor i64 ")
            .and_then(|operands| operands.split_once(','))
        {
            let (left, right) = (left.trim(), right.trim());
            return (left.parse::<u64>().is_ok_and(|number| number < 64)
                && masked_amount(right, body, depth - 1))
                || (right.parse::<u64>().is_ok_and(|number| number < 64)
                    && masked_amount(left, body, depth - 1));
        }
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn output(text: &str) -> ProcessOutput {
        ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: ProcessStatus::Success,
            exit_code: Some(0),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: text.to_owned(),
            stderr: String::new(),
            elapsed_ms: 1,
        }
    }
    const CORRECT: &str = "Transformation seems to be correct!\nSummary:\n  1 correct transformations\n  0 incorrect transformations\n  0 failed-to-prove transformations\n  0 Alive2 errors\n";
    #[test]
    fn bounded_results_do_not_prove_all_inputs() {
        assert_eq!(classify(&output(CORRECT), true), Verdict::BoundedOnly);
        assert_eq!(classify(&output(CORRECT), false), Verdict::Correct);
        assert_eq!(
            classify(&output(&format!("{CORRECT}\nERROR: Timeout")), false),
            Verdict::Timeout
        );
        assert_eq!(
            classify(
                &output(&format!("{CORRECT}\nUnsupported instruction")),
                false
            ),
            Verdict::Unsupported
        );
        let mut timed = output(CORRECT);
        timed.status = ProcessStatus::Timeout;
        assert_eq!(classify(&timed, false), Verdict::Timeout);
        assert_eq!(
            classify(&output("Transformation seems to be correct!"), false),
            Verdict::Unproved
        );
        assert_eq!(
            classify(&output(&CORRECT.replace("1 correct", "0 correct")), false),
            Verdict::Unproved
        );
    }

    #[test]
    fn capture_bound_preserves_only_complete_verdicts() {
        let counterexample = "Transformation doesn't verify!\nExample:\nSummary:\n  0 correct transformations\n  1 incorrect transformations\n  0 failed-to-prove transformations\n  0 Alive2 errors\n";
        for (summary, has_loop, expected) in [
            (CORRECT, false, Verdict::Correct),
            (CORRECT, true, Verdict::BoundedOnly),
            (counterexample, false, Verdict::CounterexampleUnreproduced),
        ] {
            for stderr in [false, true] {
                let mut observation = output(summary);
                if stderr {
                    std::mem::swap(&mut observation.stdout, &mut observation.stderr);
                }
                let captured = if stderr {
                    &mut observation.stderr
                } else {
                    &mut observation.stdout
                };
                captured.extend(std::iter::repeat_n(
                    'x',
                    crate::process::OUTPUT_LIMIT - captured.len(),
                ));
                assert_eq!(classify(&observation, has_loop), expected);
                if stderr {
                    observation.stderr.push('x');
                } else {
                    observation.stdout.push('x');
                }
                assert_eq!(classify(&observation, has_loop), Verdict::Unproved);
                for (status, expected) in [
                    (ProcessStatus::Timeout, Verdict::Timeout),
                    (ProcessStatus::StorageLimit, Verdict::StorageLimit),
                ] {
                    observation.status = status;
                    assert_eq!(classify(&observation, has_loop), expected);
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn native_results_need_utf8_evidence() -> anyhow::Result<()> {
        let shell = crate::validation::find_tool("sh").expect("The control shell is absent");
        let counterexample = "Transformation doesn't verify!\nExample:\nSummary:\n  0 correct transformations\n  1 incorrect transformations\n  0 failed-to-prove transformations\n  0 Alive2 errors\n";
        for (summary, has_loop, code, expected) in [
            (CORRECT, false, "0", Verdict::Correct),
            (CORRECT, true, "0", Verdict::BoundedOnly),
            (
                counterexample,
                false,
                "1",
                Verdict::CounterexampleUnreproduced,
            ),
        ] {
            for stderr_pipe in [false, true] {
                for valid in [true, false] {
                    let prefix = if valid {
                        "\\357\\277\\275\\n"
                    } else {
                        "\\377\\n"
                    };
                    let redirect = if stderr_pipe { " >&2" } else { "" };
                    let mut command = std::process::Command::new(&shell);
                    command
                        .arg("-c")
                        .arg(format!(
                            "printf '{prefix}'{redirect}\nprintf '%s' \"$1\"\nexit \"$2\""
                        ))
                        .arg("encoding-control")
                        .arg(summary)
                        .arg(code);
                    let observed = crate::process::run_command(
                        &mut command,
                        std::time::Duration::from_secs(5),
                    )?;
                    let decoded = serde_json::from_value(serde_json::to_value(&observed)?)?;
                    assert_eq!(
                        classify(&decoded, has_loop),
                        if valid { expected } else { Verdict::Unproved },
                        "loop={has_loop} code={code} stderr={stderr_pipe} valid={valid}"
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn unknown_encoding_cannot_establish_a_verdict() {
        for stderr_pipe in [false, true] {
            let mut observation = output(CORRECT);
            if stderr_pipe {
                observation.stderr_utf8 = None;
            } else {
                observation.stdout_utf8 = None;
            }
            assert_eq!(classify(&observation, false), Verdict::Unproved);
            assert_eq!(classify(&observation, true), Verdict::Unproved);
            for (status, expected) in [
                (ProcessStatus::Timeout, Verdict::Timeout),
                (ProcessStatus::StorageLimit, Verdict::StorageLimit),
            ] {
                observation.status = status;
                assert_eq!(classify(&observation, false), expected);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn native_counterexamples_need_normal_exit() -> anyhow::Result<()> {
        let shell = crate::validation::find_tool("sh").expect("The control shell is absent");
        let summary = "Transformation doesn't verify!\nExample:\nSummary:\n  0 correct transformations\n  1 incorrect transformations\n  0 failed-to-prove transformations\n  0 Alive2 errors\n";
        for (stop, expected) in [
            ("exit 0", Verdict::CounterexampleUnreproduced),
            ("exit 1", Verdict::CounterexampleUnreproduced),
            ("kill -TERM $$", Verdict::Unproved),
            ("kill -KILL $$", Verdict::Unproved),
        ] {
            let mut command = std::process::Command::new(&shell);
            command
                .arg("-c")
                .arg(format!("printf '%s' \"$1\"\n{stop}"))
                .arg("completion-control")
                .arg(summary);
            let observed =
                crate::process::run_command(&mut command, std::time::Duration::from_secs(5))?;
            let decoded = serde_json::from_value(serde_json::to_value(&observed)?)?;
            assert_eq!(classify(&decoded, false), expected, "{stop}");
        }
        let mut incomplete = output(summary);
        incomplete.status = ProcessStatus::Failure;
        incomplete.exit_code = None;
        assert_eq!(classify(&incomplete, false), Verdict::Unproved);
        for (status, expected) in [
            (ProcessStatus::Timeout, Verdict::Timeout),
            (ProcessStatus::StorageLimit, Verdict::StorageLimit),
        ] {
            incomplete.status = status;
            assert_eq!(classify(&incomplete, false), expected);
        }
        Ok(())
    }

    #[test]
    fn concrete_inputs_use_the_source_signature() {
        let ir = "define i64 @compiler_lab_probe(i64 %x, i64 %y) {\n ret i64 %x\n}\n";
        let example = "Example:\ni64 %x = #xffffffffffffffff (18446744073709551615, -1)\ni64 %y = #x0000000000000040 (64)\nSource:\n";
        assert_eq!(
            counterexample(ir, example, "compiler_lab_probe"),
            Some([u64::MAX, 64])
        );
        assert_eq!(
            counterexample(
                ir,
                &example.replace("i64 %", "i64 noundef %"),
                "compiler_lab_probe"
            ),
            Some([u64::MAX, 64])
        );
        assert_eq!(
            counterexample(ir, "Example:\ni64 %x = poison", "compiler_lab_probe"),
            None
        );
        let unnamed = ir.replace("%x", "%0");
        assert_eq!(
            counterexample(
                &unnamed,
                &example.replace("%x", "%#0"),
                "compiler_lab_probe"
            ),
            Some([u64::MAX, 64])
        );
    }
    #[test]
    fn fault_changes_only_the_masked_probe_shift() {
        let ir = "define i64 @compiler_lab_probe(i64 %x, i64 %y) {\n %amount = and i64 %y, 63\n %value = shl i64 %x, %amount\n ret i64 %value\n}\n";
        let (fault, _, _) = inject_masked_shift(ir, "compiler_lab_probe").unwrap();
        assert!(fault.contains("lshr i64 %x, %amount"));
        assert!(fault.contains("and i64 %y, 63"));
        assert!(inject_masked_shift(&ir.replace(", 63", ", 31"), "compiler_lab_probe").is_none());
        let reordered = ir.replace(
            "%amount = and i64 %y, 63",
            "%masked = and i64 %y, 63\n %amount = xor i64 %masked, 47",
        );
        assert!(inject_masked_shift(&reordered, "compiler_lab_probe").is_some());
    }
    #[test]
    fn concrete_abi_changes_only_two_parameter_attributes() {
        let ir = "define i64 @compiler_lab_probe(i64 %0, i64 %y) {\n ret i64 %0\n}\n";
        let (concrete, before, after) = concrete_abi(ir, "compiler_lab_probe").unwrap();
        assert_eq!(before, "define i64 @compiler_lab_probe(i64 %0, i64 %y) {");
        assert_eq!(
            after,
            "define i64 @compiler_lab_probe(i64 noundef %0, i64 noundef %y) {"
        );
        assert_eq!(concrete, ir.replacen(&before, &after, 1));
        assert!(concrete_abi(&ir.replace("i64 %y", "i32 %y"), "compiler_lab_probe").is_none());
    }
    #[test]
    fn tool_versions_keep_separate_llvm_majors() {
        assert_eq!(llvm_major("rustc 1.99\nLLVM version: 23.1.1"), Some(23));
        assert_eq!(llvm_major("clang version 21.1.8"), Some(21));
        assert_eq!(llvm_major("LLVM version 21.1.8"), Some(21));
        assert_eq!(llvm_major("alive-tv v21.0"), None);
    }
}
