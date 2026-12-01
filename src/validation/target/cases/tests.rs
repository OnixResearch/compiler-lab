use super::*;
use clap::Parser;
use manifest::{PROFILES, tree_hash};
use serde_json::{Value, json};

#[derive(Parser)]
struct Cli {
    #[command(flatten)]
    options: Options,
}

fn request(root: &Path, profile: Profile, mode: &str) -> Options {
    let mut args = vec![
        "target".into(), "--out".into(), root.join("evidence").into_os_string(),
        "--min-free-mib=0".into(), "--mode".into(), mode.into(), "--target".into(), profile.target.into(),
        "--case".into(), root.join("case.json").into_os_string(),
        "--target-manifest".into(), root.join("manifest.json").into_os_string(),
        "--sysroot".into(), root.join("rust").into_os_string(),
        "--linker".into(), root.join("link/bin/cc").into_os_string(),
    ];
    if mode == "emulator" {
        args.extend([
            "--runner".into(), root.join("runner/bin").join(profile.runner).into_os_string(),
            "--runner-arg=-cpu".into(), format!("--runner-arg={}", profile.cpu).into(),
            "--runner-arg=-L".into(), format!("--runner-arg={}", root.join("guest").display()).into(),
            "--runner-arg={binary}".into(),
        ]);
    }
    Cli::parse_from(args).options
}

fn declarations(root: &Path, profile: Profile, options: &Options) -> Value {
    let tree = |name| json!({"root": root.join(name), "revision": "test-1", "blake3": "0".repeat(64)});
    json!({
        "schema": 1, "target": profile.target, "toolchain": options.common.toolchain,
        "rustc_version": "rustc test revision", "rust": tree("rust"),
        "linker": {"tree": tree("link"), "executable": "bin/cc", "sysroot": "sysroot", "tool_dirs": ["bin"]},
        "guest": {"tree": tree("guest"), "libc": "lib/libc.so.6", "libgcc": "lib/libgcc_s.so.1"},
        "runner": {"tree": tree("runner"), "executable": format!("bin/{}", profile.runner), "version": format!("{} version test", profile.runner), "cpu": profile.cpu},
    })
}

#[test]
fn manifest_binds_all_three_profiles_without_qemu() {
    let dir = tempfile::tempdir().unwrap();
    for profile in PROFILES {
        let mut options = request(dir.path(), profile, "emulator");
        let declarations = declarations(dir.path(), profile, &options);
        let manifest: Manifest = serde_json::from_value(declarations.clone()).unwrap();
        manifest.check(&options, profile).unwrap();
        options.runner_arg.insert(0, "-strace".into());
        assert!(manifest.check(&options, profile).is_err());

        let options = request(dir.path(), profile, "compile-only");
        manifest.check(&options, profile).unwrap();
        for (field, invalid) in [("cpu", json!("other")), ("executable", json!("../qemu"))] {
            let mut changed = declarations.clone();
            changed["runner"][field] = invalid;
            let changed: Manifest = serde_json::from_value(changed).unwrap();
            assert!(changed.check(&options, profile).is_err());
        }
    }
}

// Write ELF identification, header, and one PT_INTERP program header.
fn elf_for(profile: Profile) -> Vec<u8> {
    let little = profile.endian == "little";
    let mut bytes = vec![0u8; 120];
    bytes[..7].copy_from_slice(&[0x7f, b'E', b'L', b'F', 2, if little { 1 } else { 2 }, 1]);
    for (offset, width, value) in [
        (16, 2, 3), (18, 2, u64::from(profile.machine)), (20, 4, 1),
        (32, 8, 64), (52, 2, 64), (54, 2, 56), (56, 2, 1),
        (64, 4, 3), (72, 8, 120), (96, 8, profile.interpreter.len() as u64 + 1),
    ] {
        let encoded = if little { value.to_le_bytes() } else { value.to_be_bytes() };
        let start = if little { 0 } else { 8 - width };
        bytes[offset..offset + width].copy_from_slice(&encoded[start..start + width]);
    }
    bytes.extend_from_slice(profile.interpreter.as_bytes());
    bytes.push(0);
    bytes
}

#[test]
fn elf_rejects_the_wrong_machine_endian_and_interpreter() {
    for profile in PROFILES {
        assert!(profile.verify_elf(&elf_for(profile)).is_ok());
        let mut changed = profile;
        changed.machine = 62;
        assert!(profile.verify_elf(&elf_for(changed)).is_err());
        changed = profile;
        changed.endian = if profile.endian == "little" { "big" } else { "little" };
        assert!(profile.verify_elf(&elf_for(changed)).is_err());
        changed = profile;
        changed.interpreter = "/lib/wrong.so.1";
        assert!(profile.verify_elf(&elf_for(changed)).is_err());
    }
}

#[test]
fn compile_only_credits_both_builds_not_execution() {
    let dir = tempfile::tempdir().unwrap();
    let profile = PROFILES[0];
    let options = request(dir.path(), profile, "compile-only");
    let mut receipt = Receipt::new(&options);
    for (role, optimization) in [("reference", 0), ("candidate", 2)] {
        let elf = elf_for(profile);
        receipt.artifacts.push(Artifact {
            role, optimization, binary: FileIdentity {path: format!("{role}.bin").into(), blake3: blake3::hash(&elf).to_hex().to_string()},
            elf: Some(profile.verify_elf(&elf).unwrap()), build_archive: format!("commands/build-{role}").into(), execution_archive: None, observed: None,
        });
    }
    assert!(!can_execute(&mut receipt, Mode::CompileOnly));
    assert!(receipt.compilation_proved);
    assert!(!receipt.execution_proved);
    assert_eq!(receipt.outcome, Outcome::Unverified);
    assert_eq!(receipt.observations[0].stage, "execution");
}

#[test]
fn loader_absence_is_unavailable_and_replacement_changes_the_tree_pin() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let profile = PROFILES[1];
    let options = request(&root, profile, "emulator");
    let pins = declarations(&root, profile, &options);
    let manifest: Manifest = serde_json::from_value(pins.clone()).unwrap();
    let mut session = options.common.session().unwrap();
    let mut receipt = Receipt::new(&options);
    run_guests(&options, &mut session, &mut receipt, &manifest, profile).unwrap();
    assert_eq!(receipt.outcome, Outcome::Unavailable);
    assert_eq!(receipt.observations[0].stage, "guest-loader");
    assert!(session.archive("runner-version").is_none());

    let guest = root.join("guest");
    let loader = guest.join(profile.loader());
    fs::create_dir_all(loader.parent().unwrap()).unwrap();
    fs::write(&loader, b"first loader").unwrap();
    let libc = guest.join("lib/libc.so.6");
    let libgcc = guest.join("lib/libgcc_s.so.1");
    fs::write(libc, b"libc").unwrap();
    fs::write(libgcc, b"libgcc").unwrap();
    let mut pinned = pins;
    pinned["guest"]["tree"]["blake3"] = json!(tree_hash(&guest).unwrap());
    let pinned: Manifest = serde_json::from_value(pinned).unwrap();
    pinned.guest.tree.verify().unwrap();
    let mut receipt = Receipt::new(&options);
    run_guests(&options, &mut session, &mut receipt, &pinned, profile).unwrap();
    assert_eq!(receipt.outcome, Outcome::Unavailable);
    assert_eq!(receipt.observations.last().unwrap().stage, "runner-closure");
    assert!(session.archive("runner-version").is_none());

    let runner = options.runner.as_ref().unwrap();
    fs::create_dir_all(runner.parent().unwrap()).unwrap();
    fs::write(runner, b"substituted runner").unwrap();
    let mut receipt = Receipt::new(&options);
    run_guests(&options, &mut session, &mut receipt, &pinned, profile).unwrap();
    assert_eq!(receipt.outcome, Outcome::Fail);
    assert_eq!(receipt.observations.last().unwrap().stage, "runner-closure");
    assert!(session.archive("runner-version").is_none());
    fs::write(loader, b"second loader").unwrap();
    let mut receipt = Receipt::new(&options);
    run_guests(&options, &mut session, &mut receipt, &pinned, profile).unwrap();
    assert_eq!(receipt.outcome, Outcome::Fail);
    assert_eq!(receipt.observations.last().unwrap().stage, "guest-closure");
    assert!(session.archive("runner-version").is_none());
}

#[cfg(unix)]
#[test]
fn timeout_has_a_process_record_but_no_decoded_output() {
    let dir = tempfile::tempdir().unwrap();
    let mut options = request(dir.path(), PROFILES[0], "emulator");
    options.common.timeout_ms = 50;
    let mut session = options.common.session().unwrap();
    let mut receipt = Receipt::new(&options);
    let mut child = command(Path::new("/bin/sleep"));
    child.arg("2");
    assert!(process(&mut session, &mut receipt, "execute-reference", &mut child).is_none());
    assert_eq!(receipt.outcome, Outcome::Timeout);
    assert_eq!(receipt.observations.len(), 1);
    assert!(session.archive("execute-reference").unwrap().join("process.json").is_file());
}

#[test]
fn endian_control_changes_only_the_decoder_and_keeps_the_model_check() {
    let case = crate::case::generate(42, 5);
    assert_eq!(driver(&case, false).replace("from_ne_bytes", "from_le_bytes"), driver(&case, true));
    let rows = case.expected();
    let s390x = PROFILES[2];
    let bytes = WITNESS.as_bytes().try_into().unwrap();
    assert!(compare_endian(s390x.witness, u32::from_be_bytes(bytes)).is_ok());
    for profile in &PROFILES[..2] {
        assert!(compare_endian(profile.witness, u32::from_le_bytes(bytes)).is_ok());
    }
    let output = decode(&json!({"rows": rows, "witness": u32::from_le_bytes(bytes)}).to_string(), Some(true)).unwrap();
    assert!(compare_rows(&rows, &output.rows).is_ok());
    assert!(compare_endian(s390x.witness, output.witness).is_err());
    let mut wrong = rows.clone();
    wrong[0] ^= 1;
    for _ in ["reference", "candidate"] {
        assert!(compare_rows(&rows, &wrong).unwrap_err().to_string().contains("Row 0"));
    }
}

/// Use one schema-1 manifest per target from COMPILER_LAB_QEMU_MANIFESTS.
#[test]
#[ignore = "needs three pinned Linux guest closures"]
fn live_matrix() {
    let manifests = PathBuf::from(std::env::var_os("COMPILER_LAB_QEMU_MANIFESTS").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let case = crate::case::generate(42, 5);
    let case_path = root.join("case.json");
    fs::write(&case_path, serde_json::to_vec(&case).unwrap()).unwrap();
    for profile in PROFILES {
        let manifest_path = manifests.join(format!("{}.json", profile.target));
        let value: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        let manifest: Manifest = serde_json::from_value(value.clone()).unwrap();
        for (mode, negative) in [("compile-only", false), ("emulator", false), ("emulator", true)] {
            if negative && profile.endian != "big" { continue; }
            let mut options = request(root, profile, mode);
            options.common.out = root.join(format!("{}-{mode}-{negative}", profile.target));
            options.common.toolchain = value["toolchain"].as_str().unwrap().into();
            options.case = Some(case_path.clone());
            options.target_manifest = Some(manifest_path.clone());
            options.sysroot = Some(manifest.rust.root.clone());
            options.linker = Some(manifest.linker.tree.root.join(&manifest.linker.executable));
            if mode == "emulator" {
                options.runner = Some(manifest.runner.tree.root.join(&manifest.runner.executable));
                options.runner_arg = manifest.runner_args(profile).unwrap().map(str::to_owned).to_vec();
            }
            options.endian_negative_control = negative;
            assert_eq!(super::super::run(options.clone()).unwrap(), mode == "emulator" && !negative);
            let report: Value = serde_json::from_slice(&fs::read(options.common.out.join("report.json")).unwrap()).unwrap();
            assert_eq!(report["compilation_proved"], true, "{report}");
            assert_eq!(report["native_hardware_proof"], false);
            if negative {
                let stages = report["observations"].as_array().unwrap();
                let failures: Vec<_> = stages.iter().filter(|stage| stage["outcome"] != "pass").map(|stage| stage["stage"].as_str().unwrap()).collect();
                assert_eq!(failures, ["endian-reference", "endian-candidate"]);
            }
        }
    }
}
