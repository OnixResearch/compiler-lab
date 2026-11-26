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
    let work = std::env::temp_dir().join(format!("compiler-lab-wasm2c-{}", std::process::id()));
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
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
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

#[cfg(unix)]
#[test]
fn a_deliberately_wrong_c_route_is_rejected() {
    use compiler_lab::case::generate;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::current_dir().unwrap();
    let wabt = root.join(".tools/wabt");
    if !wabt.join("wasm2c/wasm-rt-impl.c").is_file() {
        eprintln!("The pinned WABT runtime is absent");
        return;
    }
    let case = generate(1, 8);
    let expected = case.expected();
    let arms = case
        .inputs
        .iter()
        .zip(&expected)
        .enumerate()
        .map(|(index, ([x, y], value))| {
            let value = if index == 0 { value ^ 1 } else { *value };
            format!("  if (x == {x}u && y == {y}u) return {value}u;\n")
        })
        .collect::<String>();
    let work =
        std::env::temp_dir().join(format!("compiler-lab-wasm2c-wrong-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let fake = work.join("fake-wasm2c");
    let header = "#ifndef MODULE_H_GENERATED_\n#define MODULE_H_GENERATED_\n#include \"wasm-rt.h\"\n#include <stdint.h>\n#ifndef WASM_RT_CORE_TYPES_DEFINED\n#define WASM_RT_CORE_TYPES_DEFINED\ntypedef uint8_t u8;\ntypedef uint16_t u16;\ntypedef uint32_t u32;\ntypedef uint64_t u64;\ntypedef int8_t s8;\ntypedef int16_t s16;\ntypedef int32_t s32;\ntypedef int64_t s64;\ntypedef float f32;\ntypedef double f64;\n#endif\ntypedef struct w2c_module { char dummy_member; } w2c_module;\nvoid wasm2c_module_instantiate(w2c_module*);\nvoid wasm2c_module_free(w2c_module*);\nu64 w2c_module_generated(w2c_module*, u64, u64);\n#endif\n";
    let module = format!(
        "#include \"module.h\"\nvoid wasm2c_module_instantiate(w2c_module* instance) {{ (void)instance; }}\nvoid wasm2c_module_free(w2c_module* instance) {{ (void)instance; }}\nu64 w2c_module_generated(w2c_module* instance, u64 x, u64 y) {{\n  (void)instance;\n{arms}  return 0;\n}}\n"
    );
    fs::write(
        &fake,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 0.1.0; exit 0; fi\nout=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\ncat > module.h <<'H'\n{header}H\ncat > \"$out\" <<'C'\n{module}C\nexit 0\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let case_path = work.join("case.json");
    fs::write(&case_path, serde_json::to_vec(&case).unwrap()).unwrap();
    let out = work.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "wasm2c", "--out"])
        .arg(&out)
        .arg("--case")
        .arg(&case_path)
        .arg("--wasm2c")
        .arg(&fake)
        .arg("--wabt-root")
        .arg(&wabt)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("wasm2c.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "fail");
    let observations = report["observations"].as_array().unwrap();
    for observation in observations {
        if observation["route"].as_str().unwrap().starts_with("wasm2c") {
            assert_eq!(observation["matched"], false);
            let values: Vec<u64> = serde_json::from_value(observation["values"].clone()).unwrap();
            assert_ne!(values[0], expected[0]);
        } else {
            assert_eq!(observation["matched"], true);
        }
    }
    let _ = fs::remove_dir_all(&work);
}

#[cfg(unix)]
#[test]
fn a_retained_replay_rebuilds_the_exact_translation() {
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
    let work =
        std::env::temp_dir().join(format!("compiler-lab-wasm2c-replay-{}", std::process::id()));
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
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let original: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("wasm2c.json")).unwrap()).unwrap();
    let replay_out = work.join("replay");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "wasm2c", "--out"])
        .arg(&replay_out)
        .arg("--recheck")
        .arg(&out)
        .arg("--wasm2c")
        .arg(&wasm2c)
        .arg("--wabt-root")
        .arg(&wabt)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let replay: serde_json::Value =
        serde_json::from_slice(&fs::read(replay_out.join("replay.json")).unwrap()).unwrap();
    assert_eq!(replay["outcome"], "pass");
    assert_eq!(replay["original_module_sha256"], original["module_sha256"]);
    assert_eq!(replay["module_sha256"], original["module_sha256"]);
    assert_eq!(replay["case"], "case/case.json");
    let observations = replay["observations"].as_array().unwrap();
    assert_eq!(observations.len(), 4);
    for observation in observations {
        assert_eq!(observation["matched"], true, "{observation}");
    }
    let _ = fs::remove_dir_all(&work);
}

#[cfg(unix)]
#[test]
fn a_wasm2c_translation_failure_is_reported() {
    use compiler_lab::case::generate;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let root = std::env::current_dir().unwrap();
    let wabt = root.join(".tools/wabt");
    if !wabt.join("wasm2c/wasm-rt-impl.c").is_file() {
        eprintln!("The pinned WABT runtime is absent");
        return;
    }
    let work =
        std::env::temp_dir().join(format!("compiler-lab-wasm2c-fail-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let fake = work.join("fail-wasm2c");
    fs::write(
        &fake,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 0.1.0; exit 0; fi\necho 'synthetic translation failure' >&2\nexit 1\n",
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let case = generate(1, 8);
    let case_path = work.join("case.json");
    fs::write(&case_path, serde_json::to_vec(&case).unwrap()).unwrap();
    let out = work.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "wasm2c", "--out"])
        .arg(&out)
        .arg("--case")
        .arg(&case_path)
        .arg("--wasm2c")
        .arg(&fake)
        .arg("--wabt-root")
        .arg(&wabt)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "fail");
    assert!(
        report["detail"]
            .as_str()
            .unwrap()
            .contains("synthetic translation failure")
    );
    let _ = fs::remove_dir_all(&work);
}

#[cfg(unix)]
#[test]
fn an_unavailable_wasm2c_is_reported() {
    use compiler_lab::case::generate;
    use std::fs;
    use std::process::Command;

    let root = std::env::current_dir().unwrap();
    let wabt = root.join(".tools/wabt");
    let work = std::env::temp_dir().join(format!(
        "compiler-lab-wasm2c-missing-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let case = generate(1, 8);
    let case_path = work.join("case.json");
    fs::write(&case_path, serde_json::to_vec(&case).unwrap()).unwrap();
    let out = work.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "wasm2c", "--out"])
        .arg(&out)
        .arg("--case")
        .arg(&case_path)
        .arg("--wasm2c")
        .arg(work.join("missing-wasm2c"))
        .arg("--wabt-root")
        .arg(&wabt)
        .arg("--min-free-mib")
        .arg("0")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "unavailable");
    assert!(report["detail"].as_str().unwrap().contains("wasm2c"));
    let _ = fs::remove_dir_all(&work);
}

#[cfg(unix)]
#[test]
fn a_bounded_buffer_case_matches_the_memory() {
    use compiler_lab::case::generate_bounded_buffers;
    use std::fs;
    use std::process::Command;

    let root = std::env::current_dir().unwrap();
    let wasm2c = root.join(".tools/wabt/build/wasm2c");
    let wabt = root.join(".tools/wabt");
    if !wasm2c.is_file() || !wabt.join("wasm2c/wasm-rt-impl.c").is_file() {
        eprintln!("The pinned wasm2c build is absent");
        return;
    }
    let case = generate_bounded_buffers(1, 8);
    let expected = case.expected();
    assert!(case.buffers.is_some());
    let work = std::env::temp_dir().join(format!(
        "compiler-lab-wasm2c-buffers-{}",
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
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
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
    let _ = fs::remove_dir_all(&work);
}

#[cfg(unix)]
#[test]
fn a_trap_module_traps_on_both_routes() {
    use std::fs;
    use std::process::Command;

    let root = std::env::current_dir().unwrap();
    let wasm2c = root.join(".tools/wabt/build/wasm2c");
    let wabt = root.join(".tools/wabt");
    let wasm_tools = root.join(".tools/wasm-fuzz/bin/wasm-tools");
    if !wasm2c.is_file() || !wabt.join("wasm2c/wasm-rt-impl.c").is_file() || !wasm_tools.is_file() {
        eprintln!("The pinned wasm2c or wasm-tools build is absent");
        return;
    }
    let work =
        std::env::temp_dir().join(format!("compiler-lab-wasm2c-trap-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let wat = work.join("trap.wat");
    fs::write(
        &wat,
        "(module\n  (func (export \"generated\") (param i64 i64) (result i64)\n    i64.const 0\n    i64.const 0\n    i64.div_u))\n",
    )
    .unwrap();
    let module = work.join("module.wasm");
    let output = Command::new(&wasm_tools)
        .args(["parse"])
        .arg(&wat)
        .arg("-o")
        .arg(&module)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut command = Command::new(&wasm2c);
    command
        .current_dir(&work)
        .arg(&module)
        .arg("-o")
        .arg("module.c");
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let host = work.join("host.c");
    fs::write(
        &host,
        "#include \"module.h\"\n#include <inttypes.h>\n#include <stdio.h>\nvoid host_trap(wasm_rt_trap_t code) { fprintf(stderr, \"wasm trap %d\\n\", (int)code); }\nint main(void) {\n    wasm_rt_init();\n    w2c_module instance;\n    wasm2c_module_instantiate(&instance);\n    printf(\"%\" PRIu64 \"\\n\", (uint64_t)w2c_module_generated(&instance, 0, 0));\n    wasm2c_module_free(&instance);\n    wasm_rt_free();\n    return 0;\n}\n",
    )
    .unwrap();
    let binary = work.join("trap");
    let output = Command::new("cc")
        .current_dir(&work)
        .args(["-std=c11", "-O0", "-DWASM_RT_TRAP_HANDLER=host_trap", "-I"])
        .arg(wabt.join("wasm2c"))
        .arg("-I")
        .arg(&work)
        .arg(work.join("module.c"))
        .arg(&host)
        .arg(wabt.join("wasm2c/wasm-rt-impl.c"))
        .arg(wabt.join("wasm2c/wasm-rt-mem-impl.c"))
        .arg("-lm")
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(&binary).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).to_lowercase();
    assert!(!output.status.success());
    assert!(
        stderr.contains("trap") || stderr.contains("divide"),
        "{}",
        stderr
    );

    let case = compiler_lab::case::generate(1, 8);
    for strategy in ["cranelift", "spacewasm"] {
        assert!(
            compiler_lab::wasm::run_encoded(&case, &fs::read(&module).unwrap(), strategy).is_err(),
            "{} did not trap",
            strategy
        );
    }
    let _ = fs::remove_dir_all(&work);
}

#[cfg(unix)]
#[test]
fn separate_instance_lifetimes_are_deterministic() {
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
    let inputs = case
        .inputs
        .iter()
        .map(|[a, b]| format!("        {{{a}u, {b}u}},\n"))
        .collect::<String>();
    let work = std::env::temp_dir().join(format!(
        "compiler-lab-wasm2c-lifetimes-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let case_path = work.join("case.json");
    fs::write(&case_path, serde_json::to_vec(&case).unwrap()).unwrap();
    let module = compiler_lab::wasm::encode(&case).unwrap();
    fs::write(work.join("module.wasm"), &module).unwrap();
    let output = Command::new(&wasm2c)
        .current_dir(&work)
        .arg("module.wasm")
        .arg("-o")
        .arg("module.c")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let host = work.join("host.c");
    fs::write(
        &host,
        format!(
            "#include \"module.h\"\n#include <inttypes.h>\n#include <stdio.h>\nint main(void) {{\n    wasm_rt_init();\n    for (int lifetime = 0; lifetime < 2; ++lifetime) {{\n        w2c_module instance;\n        wasm2c_module_instantiate(&instance);\n        const uint64_t inputs[][2] = {{\n{inputs}        }};\n        for (size_t index = 0; index < sizeof(inputs) / sizeof(inputs[0]); ++index) {{\n            printf(\"%\" PRIu64 \"\\n\", (uint64_t)w2c_module_generated(&instance, inputs[index][0], inputs[index][1]));\n        }}\n        wasm2c_module_free(&instance);\n    }}\n    wasm_rt_free();\n    return 0;\n}}\n"
        ),
    )
    .unwrap();
    let binary = work.join("lifetimes");
    let output = Command::new("cc")
        .current_dir(&work)
        .args(["-std=c11", "-O0", "-I"])
        .arg(wabt.join("wasm2c"))
        .arg("-I")
        .arg(&work)
        .arg(work.join("module.c"))
        .arg(&host)
        .arg(wabt.join("wasm2c/wasm-rt-impl.c"))
        .arg(wabt.join("wasm2c/wasm-rt-mem-impl.c"))
        .arg("-lm")
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(&binary).output().unwrap();
    assert!(output.status.success());
    let values = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .map(|value| value.parse::<u64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(values.len(), expected.len() * 2);
    assert_eq!(&values[..expected.len()], expected.as_slice());
    assert_eq!(&values[expected.len()..], expected.as_slice());
    let _ = fs::remove_dir_all(&work);
}

#[cfg(unix)]
#[test]
fn a_table_indirect_call_matches_both_routes() {
    use compiler_lab::case::generate;
    use std::fs;
    use std::process::Command;

    let root = std::env::current_dir().unwrap();
    let wasm2c = root.join(".tools/wabt/build/wasm2c");
    let wabt = root.join(".tools/wabt");
    let wasm_tools = root.join(".tools/wasm-fuzz/bin/wasm-tools");
    if !wasm2c.is_file() || !wabt.join("wasm2c/wasm-rt-impl.c").is_file() || !wasm_tools.is_file() {
        eprintln!("The pinned wasm2c or wasm-tools build is absent");
        return;
    }
    let case = generate(1, 8);
    let expected = case
        .inputs
        .iter()
        .map(|[x, y]| x.wrapping_add(*y))
        .collect::<Vec<_>>();
    let inputs = case
        .inputs
        .iter()
        .map(|[a, b]| format!("        {{{a}u, {b}u}},\n"))
        .collect::<String>();
    let work =
        std::env::temp_dir().join(format!("compiler-lab-wasm2c-table-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let wat = work.join("table.wat");
    fs::write(
        &wat,
        "(module\n  (type $t (func (param i64 i64) (result i64)))\n  (table 1 funcref)\n  (func $add (type $t) (param i64 i64) (result i64)\n    local.get 0\n    local.get 1\n    i64.add)\n  (elem (i32.const 0) $add)\n  (func (export \"generated\") (param i64 i64) (result i64)\n    local.get 0\n    local.get 1\n    i32.const 0\n    call_indirect (type $t)))\n",
    )
    .unwrap();
    let module = work.join("module.wasm");
    let output = Command::new(&wasm_tools)
        .args(["parse"])
        .arg(&wat)
        .arg("-o")
        .arg(&module)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(&wasm2c)
        .current_dir(&work)
        .arg(&module)
        .arg("-o")
        .arg("module.c")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let host = work.join("host.c");
    fs::write(
        &host,
        format!(
            "#include \"module.h\"\n#include <inttypes.h>\n#include <stdio.h>\nint main(void) {{\n    wasm_rt_init();\n    w2c_module instance;\n    wasm2c_module_instantiate(&instance);\n    const uint64_t inputs[][2] = {{\n{inputs}    }};\n    for (size_t index = 0; index < sizeof(inputs) / sizeof(inputs[0]); ++index) {{\n        printf(\"%\" PRIu64 \"\\n\", (uint64_t)w2c_module_generated(&instance, inputs[index][0], inputs[index][1]));\n    }}\n    wasm2c_module_free(&instance);\n    wasm_rt_free();\n    return 0;\n}}\n"
        ),
    )
    .unwrap();
    let binary = work.join("table");
    let output = Command::new("cc")
        .current_dir(&work)
        .args(["-std=c11", "-O0", "-I"])
        .arg(wabt.join("wasm2c"))
        .arg("-I")
        .arg(&work)
        .arg(work.join("module.c"))
        .arg(&host)
        .arg(wabt.join("wasm2c/wasm-rt-impl.c"))
        .arg(wabt.join("wasm2c/wasm-rt-mem-impl.c"))
        .arg("-lm")
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(&binary).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let values = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .map(|value| value.parse::<u64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(values, expected);
    for strategy in ["cranelift", "spacewasm"] {
        let observed =
            compiler_lab::wasm::run_encoded(&case, &fs::read(&module).unwrap(), strategy).unwrap();
        assert_eq!(observed, expected);
    }
    let _ = fs::remove_dir_all(&work);
}

#[cfg(unix)]
#[test]
fn an_imported_function_matches_both_routes() {
    use compiler_lab::case::generate;
    use std::fs;
    use std::process::Command;

    let root = std::env::current_dir().unwrap();
    let wasm2c = root.join(".tools/wabt/build/wasm2c");
    let wabt = root.join(".tools/wabt");
    let wasm_tools = root.join(".tools/wasm-fuzz/bin/wasm-tools");
    if !wasm2c.is_file() || !wabt.join("wasm2c/wasm-rt-impl.c").is_file() || !wasm_tools.is_file() {
        eprintln!("The pinned wasm2c or wasm-tools build is absent");
        return;
    }
    let case = generate(1, 8);
    let expected = case
        .inputs
        .iter()
        .map(|[x, y]| x.wrapping_sub(*y))
        .collect::<Vec<_>>();
    let inputs = case
        .inputs
        .iter()
        .map(|[a, b]| format!("        {{{a}u, {b}u}},\n"))
        .collect::<String>();
    let work =
        std::env::temp_dir().join(format!("compiler-lab-wasm2c-import-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let wat = work.join("import.wat");
    fs::write(
        &wat,
        "(module\n  (func $sub (import \"host\" \"sub\") (param i64 i64) (result i64))\n  (func (export \"generated\") (param i64 i64) (result i64)\n    local.get 0\n    local.get 1\n    call $sub))\n",
    )
    .unwrap();
    let module = work.join("module.wasm");
    let output = Command::new(&wasm_tools)
        .args(["parse"])
        .arg(&wat)
        .arg("-o")
        .arg(&module)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(&wasm2c)
        .current_dir(&work)
        .arg(&module)
        .arg("-o")
        .arg("module.c")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let host = work.join("host.c");
    fs::write(
        &host,
        format!(
            "#include \"module.h\"\n#include <inttypes.h>\n#include <stdio.h>\n\nstruct w2c_host {{\n    u64 (*sub)(struct w2c_host *, u64, u64);\n}};\n\nu64 w2c_host_sub(struct w2c_host *host, u64 x, u64 y) {{\n    (void)host;\n    return x - y;\n}}\n\nint main(void) {{\n    wasm_rt_init();\n    w2c_module instance;\n    struct w2c_host host = {{.sub = w2c_host_sub}};\n    wasm2c_module_instantiate(&instance, &host);\n    const uint64_t inputs[][2] = {{\n{inputs}    }};\n    for (size_t index = 0; index < sizeof(inputs) / sizeof(inputs[0]); ++index) {{\n        printf(\"%\" PRIu64 \"\\n\", (uint64_t)w2c_module_generated(&instance, inputs[index][0], inputs[index][1]));\n    }}\n    wasm2c_module_free(&instance);\n    wasm_rt_free();\n    return 0;\n}}\n"
        ),
    )
    .unwrap();
    let binary = work.join("import");
    let output = Command::new("cc")
        .current_dir(&work)
        .args(["-std=c11", "-O0", "-I"])
        .arg(wabt.join("wasm2c"))
        .arg("-I")
        .arg(&work)
        .arg(work.join("module.c"))
        .arg(&host)
        .arg(wabt.join("wasm2c/wasm-rt-impl.c"))
        .arg(wabt.join("wasm2c/wasm-rt-mem-impl.c"))
        .arg("-lm")
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(&binary).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let values = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .map(|value| value.parse::<u64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(values, expected);
    for strategy in ["cranelift", "spacewasm"] {
        let observed =
            compiler_lab::wasm::run_encoded(&case, &fs::read(&module).unwrap(), strategy).unwrap();
        assert_eq!(observed, expected);
    }
    let _ = fs::remove_dir_all(&work);
}
