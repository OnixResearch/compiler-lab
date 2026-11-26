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
        .arg("3")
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
    let source_hash = blake3::hash(&fs::read(source).unwrap()).to_hex().to_string();
    assert_eq!(failures[0]["input_blake3"], source_hash);
    let _ = fs::remove_dir_all(&root);
}
