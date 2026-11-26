#[cfg(unix)]
#[test]
fn a_charon_crash_is_a_translator_stage_failure() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!(
        "compiler-lab-pipeline-stage-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    let charon = root.join("bin/charon");
    fs::write(
        &charon,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\necho 'error: simulated translator crash at src/lib.rs:1' >&2\nexit 1\n",
    )
    .unwrap();
    fs::set_permissions(&charon, fs::Permissions::from_mode(0o755)).unwrap();
    let eurydice = root.join("bin/eurydice");
    fs::write(&eurydice, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&eurydice, fs::Permissions::from_mode(0o755)).unwrap();
    let glue = root.join("eurydice_glue.h");
    fs::write(&glue, "#define E 1\n").unwrap();

    let out = root.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .arg("validate")
        .arg("pipeline")
        .arg("--out")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--eurydice")
        .arg(&eurydice)
        .arg("--glue-header")
        .arg(&glue)
        .arg("--cases")
        .arg("1")
        .arg("--size")
        .arg("8")
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("pipeline.json")).unwrap()).unwrap();
    let failures = report["failures"].as_array().unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0]["stage"], "charon");
    assert_eq!(failures[0]["category"], "translator_crash");
    assert_eq!(failures[0]["attribution"], "localized");
    assert_eq!(failures[0]["seed"], 1);
    assert_eq!(failures[0]["tool"], "0.1.304");
    assert!(
        failures[0]["diagnostic"]
            .as_str()
            .unwrap()
            .contains("simulated translator crash")
    );
    let source = out.join(failures[0]["source"].as_str().unwrap());
    assert!(source.is_file());
    let source_hash = blake3::hash(&fs::read(&source).unwrap())
        .to_hex()
        .to_string();
    assert_eq!(failures[0]["input_blake3"], source_hash);

    let recheck_out = root.join("recheck");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&recheck_out)
        .arg("--recheck")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(output.status.success());
    let recheck: serde_json::Value =
        serde_json::from_slice(&fs::read(recheck_out.join("recheck.json")).unwrap()).unwrap();
    assert_eq!(recheck["outcome"], "pass");
    assert_eq!(recheck["attribution"], "reproduced");
    assert_eq!(recheck["source_hash_matches"], true);
    assert_eq!(recheck["tool_matches"], true);
    assert_eq!(recheck["diagnostic_matches"], true);

    let reduce_out = root.join("reduced");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&reduce_out)
        .arg("--reduce")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .arg("--reduce-budget")
        .arg("8")
        .output()
        .unwrap();
    assert!(output.status.success());
    let reduction: serde_json::Value =
        serde_json::from_slice(&fs::read(reduce_out.join("reduction.json")).unwrap()).unwrap();
    assert_eq!(reduction["outcome"], "pass");
    assert_eq!(reduction["attribution"], "reproduced");
    assert_eq!(reduction["reduced_size"], 3);
    assert_eq!(reduction["final_replay_matches"], true);
    assert_eq!(reduction["original_source_matches"], true);
    assert_eq!(reduction["proposals"][0]["size"], 3);
    let reduced_source = reduce_out.join("reduced/source.rs");
    assert!(reduced_source.is_file());
    let reduced_hash = blake3::hash(&fs::read(&reduced_source).unwrap())
        .to_hex()
        .to_string();
    assert_eq!(reduction["source_blake3"], reduced_hash);

    let replay_out = root.join("recheck-reduced");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&replay_out)
        .arg("--recheck")
        .arg(&reduce_out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(output.status.success());
    let replay: serde_json::Value =
        serde_json::from_slice(&fs::read(replay_out.join("recheck.json")).unwrap()).unwrap();
    assert_eq!(replay["outcome"], "pass");
    assert_eq!(replay["attribution"], "reproduced");
    assert_eq!(replay["source_hash_matches"], true);
    assert_eq!(replay["diagnostic_matches"], true);

    fs::write(
        &charon,
        "#!/bin/sh\n# changed executable\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\necho 'error: simulated translator crash at src/lib.rs:1' >&2\nexit 1\n",
    )
    .unwrap();
    let stale_tool_out = root.join("recheck-stale-tool");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&stale_tool_out)
        .arg("--recheck")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stale_tool: serde_json::Value =
        serde_json::from_slice(&fs::read(stale_tool_out.join("recheck.json")).unwrap()).unwrap();
    assert_eq!(stale_tool["outcome"], "fail");
    assert_eq!(stale_tool["source_hash_matches"], true);
    assert_eq!(stale_tool["tool_matches"], false);
    assert_eq!(stale_tool["diagnostic_matches"], true);

    fs::write(
        &charon,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\necho 'error: different crash at src/lib.rs:2' >&2\nexit 1\n",
    )
    .unwrap();
    let changed_out = root.join("recheck-changed");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&changed_out)
        .arg("--recheck")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let changed: serde_json::Value =
        serde_json::from_slice(&fs::read(changed_out.join("recheck.json")).unwrap()).unwrap();
    assert_eq!(changed["outcome"], "fail");
    assert_eq!(changed["diagnostic_matches"], false);

    fs::write(&source, "changed source\n").unwrap();
    let stale_out = root.join("recheck-stale");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&stale_out)
        .arg("--recheck")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stale: serde_json::Value =
        serde_json::from_slice(&fs::read(stale_out.join("recheck.json")).unwrap()).unwrap();
    assert_eq!(stale["outcome"], "fail");
    assert_eq!(stale["source_hash_matches"], false);
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_wrong_c_result_is_an_execution_stage_failure() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!(
        "compiler-lab-pipeline-wrong-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    let charon = root.join("bin/charon");
    fs::write(
        &charon,
        "#!/bin/sh\ndest=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--dest-file\" ]; then dest=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\nprintf '{\"charon_version\":\"0.1.304\",\"has_errors\":false,\"functions\":[{\"span\":{\"file\":\"src/lib.rs\",\"start\":1,\"end\":2,\"source_blake3\":\"stale\"}}]}' > \"$dest\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&charon, fs::Permissions::from_mode(0o755)).unwrap();
    let eurydice = root.join("bin/eurydice");
    fs::write(
        &eurydice,
        "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--output\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nmkdir -p \"$out\"\ncat > \"$out/wrong.c\" <<'C'\n#include <stdint.h>\n#line 7 \"src/lib.rs\"\nuint64_t source_compiler_lab_probe(uint64_t x, uint64_t y) { (void)x; (void)y; return 0; }\nC\ncat > \"$out/wrong.h\" <<'H'\n#include <stdint.h>\nuint64_t source_compiler_lab_probe(uint64_t x, uint64_t y);\nH\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&eurydice, fs::Permissions::from_mode(0o755)).unwrap();
    let glue = root.join("eurydice_glue.h");
    fs::write(&glue, "\n").unwrap();

    let out = root.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--eurydice")
        .arg(&eurydice)
        .arg("--glue-header")
        .arg(&glue)
        .arg("--size")
        .arg("8")
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("pipeline.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "fail");
    let failure = report["failures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|failure| failure["category"] == "execution_disagreement")
        .unwrap();
    assert_eq!(failure["attribution"], "localized");
    assert_eq!(failure["stage"], "c-execution");
    assert!(failure["diagnostic"].as_str().unwrap().contains("expected"));
    assert!(failure["input"].is_array());
    assert!(failure["expected"].is_number());
    assert!(failure["observed"].is_number());
    let provenance = report["provenance"].as_array().unwrap().first().unwrap();
    assert_eq!(provenance["case"], 1);
    assert_eq!(provenance["mapping_status"], "stale");
    assert_eq!(provenance["span_count"], 2);
    assert_eq!(provenance["source_blake3"], failure["input_blake3"]);
    assert!(provenance["llbc_blake3"].is_string());
    assert_eq!(provenance["c"].as_array().unwrap().len(), 1);
    assert_eq!(provenance["headers"].as_array().unwrap().len(), 1);
    assert_eq!(provenance["c_libraries"].as_array().unwrap().len(), 2);
    let mappings = provenance["mappings"].as_array().unwrap();
    let llbc = mappings
        .iter()
        .find(|mapping| mapping["artifact"] == "llbc")
        .unwrap();
    assert_eq!(llbc["stale"], true);
    assert_eq!(llbc["file"], "src/lib.rs");
    let mapping = mappings
        .iter()
        .find(|mapping| mapping["artifact"] == "c")
        .unwrap();
    assert_eq!(mapping["file"], "src/lib.rs");
    assert_eq!(mapping["start"], 7);
    assert_eq!(mapping["origin"], "tool_supplied");
    assert_eq!(mapping["verified"], false);
    assert!(mapping["stale"].is_null());
    let bundle: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("cases/0000000000000001/bundle.json")).unwrap())
            .unwrap();
    assert_eq!(bundle["case"], 1);
    assert!(bundle["charon_blake3"].is_string());
    assert_eq!(
        bundle["artifacts"]["c_libraries"].as_array().unwrap().len(),
        2
    );
    assert_eq!(bundle["artifacts"]["headers"].as_array().unwrap().len(), 1);
    assert_eq!(bundle["artifacts"]["support"].as_array().unwrap().len(), 1);
    assert!(
        !bundle["artifacts"]["commands"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(bundle["seed"], 1);
    assert!(bundle["steps"].as_u64().unwrap() > 0);
    assert!(!bundle["inputs"].as_array().unwrap().is_empty());
    assert_eq!(
        bundle["inputs"].as_array().unwrap().len(),
        bundle["expected"].as_array().unwrap().len()
    );

    let replay_out = root.join("replay");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&replay_out)
        .arg("--replay-bundle")
        .arg(out.join("cases/0000000000000001/bundle.json"))
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let replay: serde_json::Value =
        serde_json::from_slice(&fs::read(replay_out.join("replay.json")).unwrap()).unwrap();
    assert_eq!(replay["outcome"], "fail");
    assert_eq!(replay["all_artifacts_match"], true);
    assert_eq!(replay["consumer_matches"], true);
    assert_eq!(replay["matched"], false);

    use std::io::Write;
    let library = out.join(
        bundle["artifacts"]["c_libraries"][0]["path"]
            .as_str()
            .unwrap(),
    );
    fs::OpenOptions::new()
        .append(true)
        .open(&library)
        .unwrap()
        .write_all(b"x")
        .unwrap();
    let tampered_out = root.join("replay-tampered");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&tampered_out)
        .arg("--replay-bundle")
        .arg(out.join("cases/0000000000000001/bundle.json"))
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let tampered: serde_json::Value =
        serde_json::from_slice(&fs::read(tampered_out.join("replay.json")).unwrap()).unwrap();
    assert_eq!(tampered["outcome"], "fail");
    assert_eq!(tampered["all_artifacts_match"], false);

    let support = out.join(bundle["artifacts"]["support"][0]["path"].as_str().unwrap());
    fs::write(&support, b"changed glue\n").unwrap();
    let support_out = root.join("replay-support");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&support_out)
        .arg("--replay-bundle")
        .arg(out.join("cases/0000000000000001/bundle.json"))
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let support_replay: serde_json::Value =
        serde_json::from_slice(&fs::read(support_out.join("replay.json")).unwrap()).unwrap();
    assert_eq!(support_replay["outcome"], "fail");
    assert_eq!(support_replay["all_artifacts_match"], false);
    let support_check = support_replay["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["label"] == "support")
        .unwrap();
    assert_eq!(support_check["matches"], false);

    let header = out.join(bundle["artifacts"]["headers"][0]["path"].as_str().unwrap());
    fs::remove_file(&header).unwrap();
    let missing_out = root.join("replay-missing");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&missing_out)
        .arg("--replay-bundle")
        .arg(out.join("cases/0000000000000001/bundle.json"))
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let missing: serde_json::Value =
        serde_json::from_slice(&fs::read(missing_out.join("replay.json")).unwrap()).unwrap();
    assert_eq!(missing["outcome"], "fail");
    assert_eq!(missing["all_artifacts_match"], false);
    let header_check = missing["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["label"] == "headers")
        .unwrap();
    assert_eq!(header_check["matches"], false);

    let command = out.join(bundle["artifacts"]["commands"][0]["path"].as_str().unwrap());
    fs::write(&command, b"changed command\n").unwrap();
    let command_out = root.join("replay-command");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&command_out)
        .arg("--replay-bundle")
        .arg(out.join("cases/0000000000000001/bundle.json"))
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let command_replay: serde_json::Value =
        serde_json::from_slice(&fs::read(command_out.join("replay.json")).unwrap()).unwrap();
    assert_eq!(command_replay["outcome"], "fail");
    assert_eq!(command_replay["all_artifacts_match"], false);
    let command_check = command_replay["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["label"] == "commands")
        .unwrap();
    assert_eq!(command_check["matches"], false);

    let reduce_out = root.join("reduced");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&reduce_out)
        .arg("--reduce")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--eurydice")
        .arg(&eurydice)
        .arg("--glue-header")
        .arg(&glue)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(output.status.success());
    let reduction: serde_json::Value =
        serde_json::from_slice(&fs::read(reduce_out.join("reduction.json")).unwrap()).unwrap();
    assert_eq!(reduction["outcome"], "pass");
    assert_eq!(reduction["attribution"], "reproduced");
    assert_eq!(reduction["final_matches"], true);
    assert_eq!(reduction["tool_matches"], true);
    assert_eq!(reduction["original_source_matches"], true);
    assert_eq!(reduction["reduced_inputs"][0], failure["input"]);
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn an_extractor_rejection_is_not_a_crash_reducer_target() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!(
        "compiler-lab-pipeline-reject-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    let charon = root.join("bin/charon");
    fs::write(
        &charon,
        "#!/bin/sh\ndest=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--dest-file\" ]; then dest=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\nprintf '{\"charon_version\":\"0.1.304\",\"has_errors\":true}' > \"$dest\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&charon, fs::Permissions::from_mode(0o755)).unwrap();
    let eurydice = root.join("bin/eurydice");
    fs::write(&eurydice, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&eurydice, fs::Permissions::from_mode(0o755)).unwrap();
    let glue = root.join("eurydice_glue.h");
    fs::write(&glue, "\n").unwrap();

    let out = root.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--eurydice")
        .arg(&eurydice)
        .arg("--glue-header")
        .arg(&glue)
        .arg("--size")
        .arg("8")
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("pipeline.json")).unwrap()).unwrap();
    let failure = report["failures"].as_array().unwrap().first().unwrap();
    assert_eq!(failure["stage"], "charon");
    assert_eq!(failure["category"], "extractor_rejection");

    let reduce_out = root.join("reduced");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&reduce_out)
        .arg("--reduce")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(combined.contains("translator crash"));
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_target_compile_failure_is_not_an_execution_disagreement() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!(
        "compiler-lab-pipeline-compile-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    let charon = root.join("bin/charon");
    fs::write(
        &charon,
        "#!/bin/sh\ndest=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--dest-file\" ]; then dest=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\nprintf '{\"charon_version\":\"0.1.304\",\"has_errors\":false}' > \"$dest\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&charon, fs::Permissions::from_mode(0o755)).unwrap();
    let eurydice = root.join("bin/eurydice");
    fs::write(
        &eurydice,
        "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--output\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nmkdir -p \"$out\"\nprintf 'this is not C\\n' > \"$out/bad.c\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&eurydice, fs::Permissions::from_mode(0o755)).unwrap();
    let glue = root.join("eurydice_glue.h");
    fs::write(&glue, "\n").unwrap();

    let out = root.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--eurydice")
        .arg(&eurydice)
        .arg("--glue-header")
        .arg(&glue)
        .arg("--size")
        .arg("8")
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("pipeline.json")).unwrap()).unwrap();
    let failure = report["failures"].as_array().unwrap().first().unwrap();
    assert_eq!(failure["stage"], "c-execution");
    assert_eq!(failure["category"], "target_compiler_failure");

    let reduce_out = root.join("reduced");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&reduce_out)
        .arg("--reduce")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(combined.contains("execution disagreement"));
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_c_compile_timeout_is_a_timeout_failure() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!(
        "compiler-lab-pipeline-timeout-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    let charon = root.join("bin/charon");
    fs::write(
        &charon,
        "#!/bin/sh\ndest=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--dest-file\" ]; then dest=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\nprintf '{\"charon_version\":\"0.1.304\",\"has_errors\":false}' > \"$dest\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&charon, fs::Permissions::from_mode(0o755)).unwrap();
    let eurydice = root.join("bin/eurydice");
    fs::write(
        &eurydice,
        "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--output\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nmkdir -p \"$out\"\ncat > \"$out/wrong.c\" <<'C'\n#include <stdint.h>\nuint64_t source_compiler_lab_probe(uint64_t x, uint64_t y) { (void)x; (void)y; return 0; }\nC\ncat > \"$out/wrong.h\" <<'H'\n#include <stdint.h>\nuint64_t source_compiler_lab_probe(uint64_t x, uint64_t y);\nH\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&eurydice, fs::Permissions::from_mode(0o755)).unwrap();
    let compiler = root.join("bin/cc-slow");
    fs::write(&compiler, "#!/bin/sh\nsleep 5\nexit 0\n").unwrap();
    fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755)).unwrap();
    let glue = root.join("eurydice_glue.h");
    fs::write(&glue, "\n").unwrap();

    let out = root.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--eurydice")
        .arg(&eurydice)
        .arg("--glue-header")
        .arg(&glue)
        .arg("--c-compiler")
        .arg(&compiler)
        .arg("--timeout-ms")
        .arg("1000")
        .arg("--size")
        .arg("8")
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("pipeline.json")).unwrap()).unwrap();
    let failure = report["failures"].as_array().unwrap().first().unwrap();
    assert_eq!(failure["stage"], "c-execution");
    assert_eq!(failure["category"], "timeout");

    let reduce_out = root.join("reduced");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&reduce_out)
        .arg("--reduce")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(combined.contains("execution disagreement"));
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_c_storage_limit_is_a_resource_failure() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!(
        "compiler-lab-pipeline-storage-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    let charon = root.join("bin/charon");
    fs::write(
        &charon,
        "#!/bin/sh\ndest=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--dest-file\" ]; then dest=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\nprintf '{\"charon_version\":\"0.1.304\",\"has_errors\":false}' > \"$dest\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&charon, fs::Permissions::from_mode(0o755)).unwrap();
    let eurydice = root.join("bin/eurydice");
    fs::write(
        &eurydice,
        "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--output\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nmkdir -p \"$out\"\ncat > \"$out/wrong.c\" <<'C'\n#include <stdint.h>\nuint64_t source_compiler_lab_probe(uint64_t x, uint64_t y) { (void)x; (void)y; return 0; }\nC\ncat > \"$out/wrong.h\" <<'H'\n#include <stdint.h>\nuint64_t source_compiler_lab_probe(uint64_t x, uint64_t y);\nH\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&eurydice, fs::Permissions::from_mode(0o755)).unwrap();
    let compiler = root.join("bin/cc-large");
    fs::write(
        &compiler,
        "#!/bin/sh\ndd if=/dev/zero of=large.bin bs=1048576 count=16 2>/dev/null\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755)).unwrap();
    let glue = root.join("eurydice_glue.h");
    fs::write(&glue, "\n").unwrap();

    let out = root.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--eurydice")
        .arg(&eurydice)
        .arg("--glue-header")
        .arg(&glue)
        .arg("--c-compiler")
        .arg(&compiler)
        .arg("--max-storage-mib")
        .arg("8")
        .arg("--size")
        .arg("8")
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("pipeline.json")).unwrap()).unwrap();
    let failure = report["failures"].as_array().unwrap().first().unwrap();
    assert_eq!(failure["stage"], "c-execution");
    assert_eq!(failure["category"], "resource_exhaustion");

    let reduce_out = root.join("reduced");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&reduce_out)
        .arg("--reduce")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(combined.contains("execution disagreement"));
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn an_unsupported_charon_input_is_not_a_crash_target() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!(
        "compiler-lab-pipeline-unsupported-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    let charon = root.join("bin/charon");
    fs::write(
        &charon,
        "#!/bin/sh\ndest=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--dest-file\" ]; then dest=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\nprintf '{\"charon_version\":\"0.1.304\",\"has_errors\":true,\"errors\":[\"unsupported feature\"]}' > \"$dest\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&charon, fs::Permissions::from_mode(0o755)).unwrap();
    let eurydice = root.join("bin/eurydice");
    fs::write(&eurydice, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&eurydice, fs::Permissions::from_mode(0o755)).unwrap();
    let glue = root.join("eurydice_glue.h");
    fs::write(&glue, "\n").unwrap();

    let out = root.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--eurydice")
        .arg(&eurydice)
        .arg("--glue-header")
        .arg(&glue)
        .arg("--size")
        .arg("8")
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("pipeline.json")).unwrap()).unwrap();
    let failure = report["failures"].as_array().unwrap().first().unwrap();
    assert_eq!(failure["stage"], "charon");
    assert_eq!(failure["category"], "unsupported_input");
    assert!(
        failure["diagnostic"]
            .as_str()
            .unwrap()
            .contains("unsupported feature")
    );

    let reduce_out = root.join("reduced");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&reduce_out)
        .arg("--reduce")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(combined.contains("translator crash"));
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_reference_disagreement_stops_before_the_c_stage() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!(
        "compiler-lab-pipeline-reference-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    let sysroot = root.join("sysroot");
    fs::create_dir_all(&sysroot).unwrap();
    let rustup = root.join("bin/rustup");
    fs::write(
        &rustup,
        format!(
            "#!/bin/sh\nif [ \"$4\" = \"rustc\" ]; then echo {}/bin/rustc; else echo {}/bin/cargo; fi\n",
            root.display(),
            root.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&rustup, fs::Permissions::from_mode(0o755)).unwrap();
    let rustc = root.join("bin/rustc");
    fs::write(
        &rustc,
        format!(
            "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nif [ \"$1\" = \"-vV\" ]; then echo 'rustc 1.99.0'; echo 'host: aarch64-apple-darwin'; exit 0; fi\nif [ \"$1\" = \"--print\" ] && [ \"$2\" = \"sysroot\" ]; then echo '{}'; exit 0; fi\nprintf '#!/bin/sh\\necho 0\\n' > \"$out\"\n/bin/chmod +x \"$out\"\nexit 0\n",
            sysroot.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&rustc, fs::Permissions::from_mode(0o755)).unwrap();
    let cargo = root.join("bin/cargo");
    fs::write(&cargo, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
    let charon = root.join("bin/charon");
    fs::write(
        &charon,
        "#!/bin/sh\ndest=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--dest-file\" ]; then dest=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\nprintf '{\"charon_version\":\"0.1.304\",\"has_errors\":false}' > \"$dest\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&charon, fs::Permissions::from_mode(0o755)).unwrap();
    let eurydice = root.join("bin/eurydice");
    fs::write(
        &eurydice,
        "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--output\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nmkdir -p \"$out\"\nprintf 'int x;\\n' > \"$out/x.c\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&eurydice, fs::Permissions::from_mode(0o755)).unwrap();
    let glue = root.join("eurydice_glue.h");
    fs::write(&glue, "\n").unwrap();

    let path = format!(
        "{}:{}",
        root.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = root.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .env("PATH", &path)
        .args(["validate", "pipeline", "--out"])
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--eurydice")
        .arg(&eurydice)
        .arg("--glue-header")
        .arg(&glue)
        .arg("--size")
        .arg("8")
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("pipeline.json")).unwrap()).unwrap();
    let failure = report["failures"].as_array().unwrap().first().unwrap();
    assert_eq!(failure["stage"], "reference");
    assert_eq!(failure["category"], "reference_disagreement");
    assert!(failure["expected"].is_number());
    assert_eq!(
        report["observations"].as_array().unwrap().len(),
        1,
        "The C stage must not run after a reference disagreement"
    );

    let reduce_out = root.join("reduced");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .env("PATH", &path)
        .args(["validate", "pipeline", "--out"])
        .arg(&reduce_out)
        .arg("--reduce")
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(combined.contains("supported stage"));
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn multiple_cases_keep_separate_provenance() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!(
        "compiler-lab-pipeline-cases-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    let charon = root.join("bin/charon");
    fs::write(
        &charon,
        "#!/bin/sh\ndest=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--dest-file\" ]; then dest=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\nprintf '{\"charon_version\":\"0.1.304\",\"has_errors\":false}' > \"$dest\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&charon, fs::Permissions::from_mode(0o755)).unwrap();
    let eurydice = root.join("bin/eurydice");
    fs::write(
        &eurydice,
        "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--output\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nmkdir -p \"$out\"\ncat > \"$out/wrong.c\" <<'C'\n#include <stdint.h>\nuint64_t source_compiler_lab_probe(uint64_t x, uint64_t y) { (void)x; (void)y; return 0; }\nC\ncat > \"$out/wrong.h\" <<'H'\n#include <stdint.h>\nuint64_t source_compiler_lab_probe(uint64_t x, uint64_t y);\nH\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&eurydice, fs::Permissions::from_mode(0o755)).unwrap();
    let glue = root.join("eurydice_glue.h");
    fs::write(&glue, "\n").unwrap();

    let out = root.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--eurydice")
        .arg(&eurydice)
        .arg("--glue-header")
        .arg(&glue)
        .arg("--cases")
        .arg("2")
        .arg("--size")
        .arg("8")
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("pipeline.json")).unwrap()).unwrap();
    let provenance = report["provenance"].as_array().unwrap();
    assert_eq!(provenance.len(), 2);
    assert_eq!(provenance[0]["case"], 1);
    assert_eq!(provenance[1]["case"], 2);
    for entry in provenance {
        assert!(entry["rust"]["sha256"].is_string());
        assert_eq!(entry["c_binaries"].as_array().unwrap().len(), 2);
        assert_eq!(entry["c_libraries"].as_array().unwrap().len(), 2);
        assert_eq!(entry["headers"].as_array().unwrap().len(), 1);
    }
    assert_ne!(
        provenance[0]["rust"]["sha256"],
        provenance[1]["rust"]["sha256"]
    );
    assert_ne!(
        provenance[0]["c_binaries"][0]["sha256"],
        provenance[1]["c_binaries"][0]["sha256"]
    );
    assert_ne!(
        provenance[0]["c_libraries"][0]["path"],
        provenance[1]["c_libraries"][0]["path"]
    );
    for seed in ["0000000000000001", "0000000000000002"] {
        let bundle: serde_json::Value = serde_json::from_slice(
            &fs::read(out.join(format!("cases/{seed}/bundle.json"))).unwrap(),
        )
        .unwrap();
        assert!(bundle["artifacts"]["rust"]["sha256"].is_string());
        assert_eq!(
            bundle["artifacts"]["c_libraries"].as_array().unwrap().len(),
            2
        );
        assert_eq!(bundle["artifacts"]["support"].as_array().unwrap().len(), 1);
        assert!(
            !bundle["artifacts"]["commands"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    let first_path = out.join("cases/0000000000000001/bundle.json");
    let second_path = out.join("cases/0000000000000002/bundle.json");
    let mut first: serde_json::Value =
        serde_json::from_slice(&fs::read(&first_path).unwrap()).unwrap();
    let second: serde_json::Value =
        serde_json::from_slice(&fs::read(&second_path).unwrap()).unwrap();
    first["artifacts"]["c_binaries"][0]["path"] =
        second["artifacts"]["c_binaries"][0]["path"].clone();
    fs::write(&first_path, serde_json::to_vec_pretty(&first).unwrap()).unwrap();
    let replay_out = root.join("replay-swapped");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&replay_out)
        .arg("--replay-bundle")
        .arg(&first_path)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let replay: serde_json::Value =
        serde_json::from_slice(&fs::read(replay_out.join("replay.json")).unwrap()).unwrap();
    assert_eq!(replay["outcome"], "fail");
    assert_eq!(replay["all_artifacts_match"], false);

    let mut second: serde_json::Value =
        serde_json::from_slice(&fs::read(&second_path).unwrap()).unwrap();
    let header = out.join(second["artifacts"]["headers"][0]["path"].as_str().unwrap());
    let header_text = fs::read_to_string(&header)
        .unwrap()
        .replace("source_compiler_lab_probe", "wrong_symbol");
    fs::write(&header, &header_text).unwrap();
    second["artifacts"]["headers"][0]["sha256"] = blake3::hash(header_text.as_bytes())
        .to_hex()
        .to_string()
        .into();
    fs::write(&second_path, serde_json::to_vec_pretty(&second).unwrap()).unwrap();
    let header_out = root.join("replay-header");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&header_out)
        .arg("--replay-bundle")
        .arg(&second_path)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let header_replay: serde_json::Value =
        serde_json::from_slice(&fs::read(header_out.join("replay.json")).unwrap()).unwrap();
    assert_eq!(header_replay["outcome"], "fail");
    assert_eq!(header_replay["all_artifacts_match"], true);
    assert_eq!(header_replay["entry_declared"], false);
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_stale_successful_report_is_rejected() {
    use compiler_lab::case::generate;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!(
        "compiler-lab-pipeline-stale-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    let case = generate(1, 8);
    let expected = case.expected();
    let arms = case
        .inputs
        .iter()
        .zip(&expected)
        .map(|([x, y], value)| format!("  if (x == {x}u && y == {y}u) return {value}u;\n"))
        .collect::<String>();
    let c = format!(
        "#include <stdint.h>\nuint64_t source_compiler_lab_probe(uint64_t x, uint64_t y) {{\n{arms}  return 0;\n}}\n"
    );
    let header =
        "#include <stdint.h>\nuint64_t source_compiler_lab_probe(uint64_t x, uint64_t y);\n";
    let charon = root.join("bin/charon");
    fs::write(
        &charon,
        "#!/bin/sh\ndest=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--dest-file\" ]; then dest=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nif [ \"$1\" = \"--version\" ]; then echo 0.1.304; exit 0; fi\nprintf '{\"charon_version\":\"0.1.304\",\"has_errors\":false}' > \"$dest\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&charon, fs::Permissions::from_mode(0o755)).unwrap();
    let eurydice = root.join("bin/eurydice");
    fs::write(
        &eurydice,
        format!(
            "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--output\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nmkdir -p \"$out\"\ncat > \"$out/ok.c\" <<'C'\n{c}C\ncat > \"$out/ok.h\" <<'H'\n{header}H\nexit 0\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&eurydice, fs::Permissions::from_mode(0o755)).unwrap();
    let glue = root.join("eurydice_glue.h");
    fs::write(&glue, "\n").unwrap();

    let out = root.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&out)
        .arg("--charon")
        .arg(&charon)
        .arg("--eurydice")
        .arg(&eurydice)
        .arg("--glue-header")
        .arg(&glue)
        .arg("--size")
        .arg("8")
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bundle_path = out.join("cases/0000000000000001/bundle.json");
    let bundle: serde_json::Value =
        serde_json::from_slice(&fs::read(&bundle_path).unwrap()).unwrap();
    let replay_out = root.join("replay");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&replay_out)
        .arg("--replay-bundle")
        .arg(&bundle_path)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(output.status.success());
    let replay: serde_json::Value =
        serde_json::from_slice(&fs::read(replay_out.join("replay.json")).unwrap()).unwrap();
    assert_eq!(replay["outcome"], "pass");
    assert_eq!(replay["matched"], true);

    use std::io::Write;
    let consumer = out.join(
        bundle["artifacts"]["c_binaries"][0]["path"]
            .as_str()
            .unwrap(),
    );
    fs::OpenOptions::new()
        .append(true)
        .open(&consumer)
        .unwrap()
        .write_all(b"x")
        .unwrap();
    let stale_out = root.join("replay-stale");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "pipeline", "--out"])
        .arg(&stale_out)
        .arg("--replay-bundle")
        .arg(&bundle_path)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stale: serde_json::Value =
        serde_json::from_slice(&fs::read(stale_out.join("replay.json")).unwrap()).unwrap();
    assert_eq!(stale["outcome"], "fail");
    assert_eq!(stale["all_artifacts_match"], false);
    let _ = fs::remove_dir_all(&root);
}
