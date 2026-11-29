#![cfg(unix)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn contract() -> PathBuf {
    root().join("src/validation/optimization_pilot/noble-i64.json")
}

fn bundle() -> PathBuf {
    root().join("tests/fixtures/optimization-pilot/noble/bundle.json")
}

/// Run the pilot with one tool directory. The child PATH holds only that directory.
fn pilot(tools: &Path, arguments: &[&std::ffi::OsStr], out: &Path) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_compiler-lab"));
    command
        .args(["validate", "optimization-pilot"])
        .args(arguments)
        .arg("--alive-tv")
        .arg(tools.join("alive-tv"))
        .arg("--opt")
        .arg(tools.join("opt"))
        .arg("--llc")
        .arg(tools.join("llc"))
        .arg("--clang")
        .arg(tools.join("clang"))
        .args(["--min-free-mib", "64", "--timeout-ms", "120000", "--out"])
        .arg(out)
        .env("PATH", tools);
    command.output().expect("The pilot command starts")
}

fn report(out: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(out.join("report.json")).expect("The report exists"))
        .expect("The report parses")
}

fn candidate<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["name"] == name)
        .unwrap_or_else(|| panic!("The report has no candidate {name}"))
}

fn edge<'a>(candidate: &'a Value, name: &str) -> &'a Value {
    candidate["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|edge| edge["edge"] == name)
        .unwrap_or_else(|| panic!("The candidate has no {name} edge"))
}

#[test]
fn a_missing_checker_refuses_eligibility_while_graph_checks_still_run() {
    let directory = tempfile::tempdir().unwrap();
    let tools = directory.path().join("no-tools");
    std::fs::create_dir(&tools).unwrap();
    let out = directory.path().join("run");
    let output = pilot(
        &tools,
        &[
            "--contract".as_ref(),
            contract().as_os_str(),
            "--bundle".as_ref(),
            bundle().as_os_str(),
        ],
        &out,
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = report(&out);
    assert_eq!(report["outcome"], "unavailable", "{}", report["detail"]);
    assert_eq!(report["admission"], serde_json::json!([]));
    assert_eq!(
        std::fs::read(out.join("retained/bundle/bundle.json")).unwrap(),
        std::fs::read(bundle()).unwrap()
    );
    assert!(out.join("retained/manifest.json").is_file());

    let producer = candidate(&report, "foldable-producer");
    assert_eq!(producer["eligible"], false);
    assert_eq!(
        edge(producer, "graph-rewrite")["status"],
        "semantic-validation"
    );
    assert_eq!(producer["certificate_replay"]["accepted"], true);
    let pair = edge(producer, "llvm-pair");
    assert_eq!(pair["semantic"]["status"], "unknown");
    assert!(
        pair["semantic"]["detail"]
            .as_str()
            .unwrap()
            .contains("checker is unavailable"),
        "{pair}"
    );
    assert_eq!(pair["concrete"]["status"], "unknown");
    assert_eq!(producer["lane"]["outcome"], "unavailable");
    assert_eq!(edge(producer, "native-artifact")["status"], "not-run");
    assert!(
        producer["eligibility"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason
                .as_str()
                .unwrap()
                .contains("pair llvm-pair edge is unknown")),
        "{}",
        producer["eligibility"]
    );

    for (name, status) in [
        ("control-malformed-certificate", "unknown"),
        ("control-substituted-certificate-claim", "unknown"),
        ("control-substituted-certificate-endpoint", "unknown"),
        ("control-stale-certificate-revision", "unsupported"),
    ] {
        let rewrite = edge(candidate(&report, name), "graph-rewrite");
        assert_eq!(rewrite["semantic"]["status"], status, "{name}: {rewrite}");
        assert_eq!(
            rewrite["concrete"]["status"], "concrete-agreement",
            "{name}"
        );
    }
    for name in [
        "control-changed-graph-arithmetic",
        "control-changed-graph-output",
    ] {
        assert_eq!(
            edge(candidate(&report, name), "graph-rewrite")["status"],
            "refuted",
            "{name}"
        );
    }
    let controls = report["admission_controls"].as_array().unwrap();
    assert_eq!(controls.len(), 3);
    assert!(
        controls.iter().all(|control| control["met"] == true),
        "{controls:?}"
    );
    assert_eq!(report["decision"]["recommendation"], "stop");
    assert_eq!(report["costs_ms"]["proposal_ms"], Value::Null);

    let retained = out.join("retained/bundle/pair/certificate.json");
    let mut bytes = std::fs::read(&retained).unwrap();
    bytes.push(b' ');
    std::fs::write(&retained, bytes).unwrap();
    let replay = pilot(
        &tools,
        &["--replay".as_ref(), out.as_os_str()],
        &directory.path().join("replay"),
    );
    assert_eq!(replay.status.code(), Some(2), "{replay:?}");
    assert!(
        String::from_utf8_lossy(&replay.stderr).contains("differs from its manifest digest"),
        "{replay:?}"
    );
}

#[test]
fn the_contract_and_bundle_arguments_are_exclusive_with_replay() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "optimization-pilot", "--contract"])
        .arg(contract())
        .arg("--replay")
        .arg(directory.path())
        .arg("--out")
        .arg(directory.path().join("run"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("Name either --replay"));
}

/// The complete pilot needs the pinned Alive2 and LLVM 21 tools from `nix/llvm-translation.nix`.
/// Set `COMPILER_LAB_PILOT_TOOLS` to their `bin` directory.
#[test]
#[ignore = "needs the pinned Alive2 and LLVM 21 toolset"]
fn the_pinned_pilot_passes_and_a_fresh_replay_reconstructs_it() {
    let tools = PathBuf::from(
        std::env::var("COMPILER_LAB_PILOT_TOOLS")
            .expect("Set COMPILER_LAB_PILOT_TOOLS to the pinned tool directory"),
    );
    if std::env::consts::OS != "linux" || std::env::consts::ARCH != "x86_64" {
        eprintln!("Skipping the pilot: its frozen target is x86_64-unknown-linux-gnu");
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let out = directory.path().join("run");
    let output = pilot(
        &tools,
        &[
            "--contract".as_ref(),
            contract().as_os_str(),
            "--bundle".as_ref(),
            bundle().as_os_str(),
        ],
        &out,
    );
    let first = report(&out);
    assert_eq!(output.status.code(), Some(0), "{}", first["detail"]);
    assert_eq!(first["outcome"], "pass");
    assert_eq!(first["target"]["data_layout_confirmed"], true);
    assert_eq!(first["coverage"]["controls"]["met"], 20);
    assert_eq!(first["decision"]["recommendation"], "stop");
    let producer = candidate(&first, "foldable-producer");
    assert_eq!(producer["eligible"], true);
    assert_eq!(producer["comparison"]["machine_code"], "identical");
    for name in [
        "graph-rewrite",
        "graph-to-llvm-lowering",
        "llvm-pair",
        "llvm-optimisation",
    ] {
        assert_eq!(
            edge(producer, name)["status"],
            "semantic-validation",
            "{name}"
        );
    }
    assert_eq!(
        edge(producer, "native-artifact")["status"],
        "concrete-agreement"
    );
    let boundary = candidate(&first, "control-boundary-agreement");
    assert_eq!(
        edge(boundary, "llvm-pair")["concrete"]["status"],
        "concrete-agreement"
    );
    assert_eq!(edge(boundary, "llvm-pair")["semantic"]["status"], "refuted");
    let nsw = candidate(&first, "control-overflow-flag-nsw");
    assert_eq!(
        nsw["pair_checks"][0]["witness"]["outcome"],
        "not-reproduced"
    );

    let replayed = directory.path().join("replay");
    let output = pilot(&tools, &["--replay".as_ref(), out.as_os_str()], &replayed);
    let second = report(&replayed);
    assert_eq!(output.status.code(), Some(0), "{}", second["detail"]);
    assert_eq!(second["replay"]["matches"], true, "{}", second["replay"]);
    assert_eq!(second["identities"], first["identities"]);
}
