use super::*;
use compiler_lab::{
    case::Case,
    source_backend::{c_compilers, parse_values},
};

fn recorded_words(report: &Value, backend: &str, outcome: &str, case: &Case) -> Result<Vec<u64>> {
    ensure!(
        report["schema"] == 1
            && report["seed"] == case.seed
            && words(&report["expected"])? == case.expected(),
        "Retained report differs from the case model"
    );
    let mut observations = report["observations"]
        .as_array()
        .context("Missing observations")?
        .iter()
        .filter(|item| item["backend"] == backend);
    let observation = observations
        .next()
        .context("Missing selected observation")?;
    ensure!(
        observations.next().is_none()
            && observation["phase"] == "execute"
            && observation["outcome"] == outcome,
        "Retained C-family observation is not eligible"
    );
    let build = process(&observation["compile_process"])?;
    let run = process(&observation["process"])?;
    let values = words(&observation["values"])?;
    ensure!(
        process_passed(&build)
            && process_passed(&run)
            && run.stdout_utf8 != Some(false)
            && parse_values(&run.stdout, case.output_word_count())? == values,
        "Retained C-family process does not identify the selected result"
    );
    Ok(values)
}

fn model(case: &Case, cpp: bool) -> String {
    if cpp { case.to_cpp() } else { case.to_c() }
}

struct PairCheck<'a> {
    dir: &'a Path,
    label: &'a str,
    source: (&'a str, &'a [u8]),
    tool: &'a Tool,
    args: [&'a [String]; 2],
    vectors: [&'a [u64]; 2],
    timeout: Duration,
}

fn check_pair(evidence: &mut Evidence, check: &PairCheck<'_>) -> Result<()> {
    for (kind, index) in [("reference", 0), ("candidate", 1)] {
        let label = format!("{} {kind}", check.label);
        let build_options = BuildOptions {
            args: check.args[index],
            timeout: check.timeout,
            execute: true,
        };
        let (build, run) = build_run(
            evidence,
            &label,
            &check.dir.join(&label),
            check.source,
            check.tool,
            build_options,
        )?;
        ensure!(
            process_passed(&build),
            "{label}: fresh build did not succeed: {}",
            build.status.label()
        );
        let run =
            run.with_context(|| format!("{label}: fresh build produced no native executable"))?;
        ensure!(
            process_passed(&run) && run.stdout_utf8 != Some(false),
            "{label}: execution did not return complete output"
        );
        let values = parse_values(&run.stdout, check.vectors[index].len())?;
        ensure!(
            values == check.vectors[index],
            "{label}: expected retained vector {:?}, got {values:?}",
            check.vectors[index]
        );
    }
    Ok(())
}

pub(super) fn verify(request: &Verify, dir: &Path, evidence: &mut Evidence) -> Result<Draft> {
    let root = &request.evidence;
    let reduction = evidence.json(root, "reduction.json")?;
    let failure = &reduction["failure"];
    let backend = text(&failure["backend"])?;
    let (cpp, name, backend_prefix) = if backend.starts_with("cpp-") {
        (true, "case.cpp", "cpp")
    } else if backend.starts_with("c-") {
        (false, "case.c", "c")
    } else {
        return Err(unsupported(
            "The reduction does not select a C or C++ runtime mismatch",
        ));
    };
    let rest = &backend[backend_prefix.len() + 1..];
    let driver = if rest == "o2" {
        "selected"
    } else {
        rest.strip_suffix("-o2")
            .ok_or_else(|| unsupported("Only the recorded O2 comparison is supported"))?
    };
    let reference_backend = format!("{}0", &backend[..backend.len() - 1]);
    ensure!(
        reduction["schema"] == 1
            && reduction["success"] == true
            && reduction["outcome"] == "pass"
            && failure["phase"] == "execute"
            && failure["outcome"] == "mismatch"
            && failure["exit_code"] == 0
            && failure["diagnostic"].is_null(),
        "Reduction does not verify the selected runtime mismatch"
    );
    ensure!(
        failure["references"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item == &reference_backend)),
        "Reduction does not identify its O0 reference"
    );

    let export = evidence.json(root, "export/reproduction.json")?;
    let source = evidence.input(root, &format!("export/{name}"))?;
    let summary = &reduction["reproduction"];
    ensure!(
        export["schema"] == 1
            && export["verified"] == true
            && export["status"] == "verified"
            && export["source"] == name
            && export["backend"] == backend
            && export["phase"] == "execute"
            && export["outcome"] == "mismatch"
            && export["run"] == "./program",
        "C-family export is unverified or does not match the reduction"
    );
    // Despite its field name, the reducer records BLAKE3 here.
    ensure!(
        summary["source_sha256"] == digest(&source)
            && summary["verified"] == true
            && summary["source"] == name,
        "Export source bytes differ from the retained identity"
    );
    let config = evidence.json(root, "config.json")?;
    let original_config = evidence.json(root, "original/config.json")?;
    ensure!(
        config == original_config && config["schema"] == 1,
        "Original configuration differs from the reduction"
    );
    let (key, default) = if cpp {
        ("cpp_compiler", "c++")
    } else {
        ("c_compiler", "cc")
    };
    let program = config[key].as_str().unwrap_or(default);
    let matrix = config["compiler_matrix"].as_bool().unwrap_or(false);
    let zig = config["zig_compiler"].as_str().unwrap_or("zig");
    let compiler = c_compilers(program, cpp, matrix, zig)
        .into_iter()
        .find(|item| item.name == driver)
        .context("Unknown C-family driver")?;
    let argv = |optimization| {
        let command =
            compiler.compile_command(cpp, optimization, Path::new(name), Path::new("program"));
        command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    let reference = argv(0);
    let candidate = argv(2);
    let expected_argv: Vec<_> = std::iter::once(&compiler.program)
        .chain(&candidate)
        .collect();
    ensure!(
        export["program"] == compiler.program && export["argv"] == json!(expected_argv),
        "Export arguments differ from the supported ordered compiler command"
    );
    let original_case: Case = serde_json::from_value(evidence.json(root, "original/case.json")?)?;
    let final_case: Case = serde_json::from_value(evidence.json(root, "case.json")?)?;
    original_case.validate()?;
    final_case.validate()?;
    let original = evidence.input(root, &format!("original/{name}"))?;
    ensure!(
        original == model(&original_case, cpp).as_bytes()
            && source == model(&final_case, cpp).as_bytes(),
        "Retained source does not match the validated case bytes"
    );
    let original_report = evidence.json(root, "original/report.json")?;
    let final_report = evidence.json(root, "report.json")?;
    let original_expected = original_case.expected();
    let expected = final_case.expected();
    let original_observed = recorded_words(&original_report, backend, "mismatch", &original_case)?;
    let observed = recorded_words(&final_report, backend, "mismatch", &final_case)?;
    ensure!(
        original_expected != original_observed
            && expected != observed
            && expected == words(&export["expected"])?
            && observed == words(&export["observed"])?,
        "Export vectors differ from the model or retained mismatch"
    );
    ensure!(
        recorded_words(&original_report, &reference_backend, "pass", &original_case)?
            == original_expected
            && recorded_words(&final_report, &reference_backend, "pass", &final_case)? == expected,
        "Retained O0 reference differs from the model"
    );
    let tool =
        Tool::open(request.candidate_tool.as_deref(), "C-family compiler").map_err(unavailable)?;
    ensure!(
        export["compiler"]["blake3"] == tool.hash
            && export["compiler"]["requested"] == compiler.program,
        "Compiler differs from the retained identity"
    );
    let timeout = Duration::from_millis(request.timeout_ms);
    let version = tool.probe(&["--version"], dir, timeout, "compiler", evidence)?;
    let retained_version = process(&export["compiler"]["version"])?;
    ensure!(
        process_passed(&retained_version) && version == retained_version.stdout,
        "Compiler version differs from the retained identity"
    );
    let mut target_args: Vec<&str> = compiler.arguments.iter().map(String::as_str).collect();
    target_args.push("-dumpmachine");
    let target = tool.probe(&target_args, dir, timeout, "target", evidence)?;
    let original_check = check_pair(
        evidence,
        &PairCheck {
            dir,
            label: "original",
            source: (name, &original),
            tool: &tool,
            args: [&reference, &candidate],
            vectors: [&original_expected, &original_observed],
            timeout,
        },
    );
    let standalone_check = check_pair(
        evidence,
        &PairCheck {
            dir,
            label: "standalone",
            source: (name, &source),
            tool: &tool,
            args: [&reference, &candidate],
            vectors: [&expected, &observed],
            timeout,
        },
    );
    original_check?;
    standalone_check?;
    let draft = format!(
        "C-family optimized result differs from the reference\n\nFrom a clean directory, place {name} in the directory and set CC to the tested compiler.\n\nReference:\n{}\n./program\n\nCandidate (remove program before the build):\n{}\n./program\n\nExpected lines (unsigned decimal words): {expected:?}\nObserved lines: {observed:?}\nBoth builds and executions exit 0.\nTarget: {}\n\nCompiler version:\n{}\nCompiler BLAKE3: {}\n\nThe original and standalone comparisons reproduced. The reference uses O0 and agrees with the independent case model. This result applies only to these inputs and flags. It does not establish compiler fault.\n",
        command_line("CC", &reference),
        command_line("CC", &candidate),
        target.trim(),
        version.trim(),
        tool.hash
    );
    Ok(Draft {
        source: name,
        bytes: source,
        text: draft,
        control: request.control
            || tool.script
            || reduction["control"] == true
            || export["control"] == true,
    })
}
