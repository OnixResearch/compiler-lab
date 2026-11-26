#[cfg(unix)]
#[test]
fn one_module_matches_the_wasm_and_wasm2c_routes() {
    use compiler_lab::case::generate;
    use std::fs;
    use std::process::Command;

    let root = std::env::current_dir().unwrap();
    let wasm2c = root.join(".tools/wabt/build/wasm2c");
    let wabt = root.join(".tools/wabt");
    if !wasm2c.is_file() || !wabt.join("wasm2c/wasm-rt-impl.c").is_file() {
        eprintln!("The pinned wasm2c build is absent");
        return;
    }
    let case = generate(1, 8);
    let expected = case.expected();
    let work = std::env::temp_dir().join(format!(
        "compiler-lab-wasm2c-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let case_path = work.join("case.json");
    fs::write(&case_path, serde_json::to_vec(&case).unwrap()).unwrap();
    let out = work.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "wasm2c", "--out"])
        .arg(&out)
        .arg("--case")
        .arg(&case_path)
        .arg("--wasm2c")
        .arg(&wasm2c)
        .arg("--wabt-root")
        .arg(&wabt)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("wasm2c.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "pass");
    assert_eq!(report["expected"], serde_json::json!(expected));
    let observations = report["observations"].as_array().unwrap();
    assert_eq!(observations.len(), 4);
    for observation in observations {
        assert_eq!(observation["matched"], true, "{observation}");
        assert_eq!(observation["values"], serde_json::json!(expected));
    }
    assert_eq!(report["module_sha256"].as_str().unwrap().len(), 64);
    let _ = fs::remove_dir_all(&work);
}
