use super::*;

fn output(status: ProcessStatus, code: Option<i32>, stdout: &str, stderr: &str) -> ProcessOutput {
    ProcessOutput {
        peak_group_rss_bytes: None,
        termination: crate::process::ProcessTermination::unknown(
            crate::process::UnknownTermination::Unavailable,
        ),
        status,
        exit_code: code,
        stdout_utf8: Some(true),
        stderr_utf8: Some(true),
        stdout_raw: None,
        stderr_raw: None,
        stdout: stdout.into(),
        stderr: stderr.into(),
        elapsed_ms: 1,
    }
}

#[test]
fn zero_exit_without_positive_checker_record_is_not_acceptance() {
    let result = output(ProcessStatus::Success, Some(0), "", "");
    assert_eq!(
        checker_verdict(Checker::Producer("Control"), &result),
        "error"
    );
    assert_eq!(checker_verdict(Checker::Nanoda, &result), "error");
}

#[test]
fn producer_replay_needs_the_requested_module_on_one_line() {
    for (status, code, stderr, expected) in [
        (ProcessStatus::Success, 0, "", "accepted"),
        (
            ProcessStatus::Failure,
            1,
            "(kernel) declaration type mismatch",
            "rejected",
        ),
    ] {
        let verdict = |stdout: &str| {
            checker_verdict(
                Checker::Producer("Audit.Claim"),
                &output(status.clone(), Some(code), stdout, stderr),
            )
        };
        assert_eq!(verdict("replaying Audit.Claim with --fresh\n"), expected);
        for stdout in [
            "",
            "replaying Audit.Other with --fresh\n",
            "replaying Audit.ClaimExtra with --fresh\n",
            "replaying Audit.Claim\n with --fresh\n",
            "note: replaying Audit.Claim with --fresh\n",
            "replaying Audit.Claim with --fresh=false\n",
        ] {
            assert_eq!(verdict(stdout), "error", "{stdout:?}");
        }
    }
    for (status, expected) in [
        (ProcessStatus::Timeout, "timeout"),
        (ProcessStatus::StorageLimit, "storage-limit"),
    ] {
        assert_eq!(
            checker_verdict(
                Checker::Producer("Audit.Claim"),
                &output(status, None, "", "")
            ),
            expected
        );
    }
}

#[test]
fn checker_reports_need_nonempty_checked_declarations() {
    for (checker, prefix, suffix) in [
        (Checker::Nanoda, "Checked ", " declarations with no errors"),
        (
            Checker::OfficialExport,
            "COMPILER_LAB_KERNEL_ACCEPTED: ",
            " declarations",
        ),
    ] {
        let verdict = |count: &str| {
            let line = format!("{prefix}{count}{suffix}\n");
            checker_verdict(checker, &output(ProcessStatus::Success, Some(0), &line, ""))
        };
        for count in ["1", "005", "17", "18446744073709551615"] {
            assert_eq!(verdict(count), "accepted", "{checker:?}: {count:?}");
        }
        for count in [
            "0",
            "00",
            "",
            "unknown",
            "+1",
            "-1",
            "1.5",
            " 1",
            "1 2",
            "18446744073709551616",
        ] {
            assert_eq!(verdict(count), "error", "{checker:?}: {count:?}");
        }
    }
}

#[test]
fn infrastructure_failure_is_not_invalid_proof_rejection() {
    let result = output(
        ProcessStatus::Failure,
        Some(1),
        "",
        "object file does not exist",
    );
    assert_eq!(
        checker_verdict(Checker::Producer("Control"), &result),
        "error"
    );
    assert_eq!(checker_verdict(Checker::Nanoda, &result), "error");
}

#[test]
fn invalid_control_needs_the_expected_kernel_error() {
    let official = output(
        ProcessStatus::Failure,
        Some(1),
        "replaying ArenaInvalid with --fresh",
        "(kernel) declaration type mismatch",
    );
    assert_eq!(
        checker_verdict(Checker::Producer("ArenaInvalid"), &official),
        "rejected"
    );
    let independent = output(
        ProcessStatus::Failure,
        Some(101),
        "",
        "assertion failed: self.def_eq(u, v)",
    );
    assert_eq!(checker_verdict(Checker::Nanoda, &independent), "rejected");
    for message in [
        "Error: export file declares unpermitted axiom \"sorryAx\"",
        "assertion failed: self.which_valid_ind_app(st, ctor_type_cursor).is_some()",
    ] {
        let independent = output(ProcessStatus::Failure, Some(1), "", message);
        assert_eq!(
            checker_verdict(Checker::Nanoda, &independent),
            "rejected",
            "{message}"
        );
    }
}

#[test]
fn timeout_does_not_become_a_rejection() {
    let result = output(
        ProcessStatus::Timeout,
        Some(1),
        "",
        "assertion failed: self.def_eq(u, v)",
    );
    assert_eq!(checker_verdict(Checker::Nanoda, &result), "timeout");
}

#[test]
fn complete_capture_bound_preserves_only_full_checker_results() {
    for (implementation, positive, negative) in [
        (
            Checker::Nanoda,
            "Checked 17 declarations with no errors\n",
            "assertion failed: self.def_eq(u, v)",
        ),
        (
            Checker::OfficialExport,
            "COMPILER_LAB_KERNEL_ACCEPTED: 17 declarations\n",
            "COMPILER_LAB_KERNEL_REJECTED: type mismatch",
        ),
        (
            Checker::Producer("Control"),
            "replaying Control with --fresh\n",
            "(kernel) declaration type mismatch",
        ),
    ] {
        let failed_stdout = if matches!(implementation, Checker::Producer(_)) {
            positive
        } else {
            ""
        };
        for (status, code, stdout, stderr, expected) in [
            (ProcessStatus::Success, 0, positive, "", "accepted"),
            (
                ProcessStatus::Failure,
                1,
                failed_stdout,
                negative,
                "rejected",
            ),
        ] {
            for stderr_pipe in [false, true] {
                let mut result = output(status.clone(), Some(code), stdout, stderr);
                let pipe = if stderr_pipe {
                    &mut result.stderr
                } else {
                    &mut result.stdout
                };
                pipe.extend(std::iter::repeat_n(
                    'x',
                    crate::process::OUTPUT_LIMIT - pipe.len(),
                ));
                assert_eq!(checker_verdict(implementation, &result), expected);
                if stderr_pipe {
                    result.stderr.push('x');
                } else {
                    result.stdout.push('x');
                }
                assert_eq!(checker_verdict(implementation, &result), "error");
                for (status, expected) in [
                    (ProcessStatus::Timeout, "timeout"),
                    (ProcessStatus::StorageLimit, "storage-limit"),
                ] {
                    result.status = status;
                    assert_eq!(checker_verdict(implementation, &result), expected);
                }
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn native_checker_results_need_utf8_evidence() -> Result<()> {
    let shell = crate::validation::find_tool("sh").context("Find the control shell")?;
    for (implementation, positive, negative) in [
        (
            Checker::Nanoda,
            "Checked 17 declarations with no errors\n",
            "assertion failed: self.def_eq(u, v)\n",
        ),
        (
            Checker::OfficialExport,
            "COMPILER_LAB_KERNEL_ACCEPTED: 17 declarations\n",
            "COMPILER_LAB_KERNEL_REJECTED: type mismatch\n",
        ),
        (
            Checker::Producer("Control"),
            "replaying Control with --fresh\n",
            "(kernel) declaration type mismatch\n",
        ),
    ] {
        for control in [false, true] {
            for stderr_pipe in [false, true] {
                for valid in [true, false] {
                    let prefix = if valid {
                        "\\357\\277\\275\\n"
                    } else {
                        "\\377\\n"
                    };
                    let redirect = if stderr_pipe { " >&2" } else { "" };
                    let mut command = Command::new(&shell);
                    command
                        .arg("-c")
                        .arg(format!(
                            "printf '{prefix}'{redirect}\nprintf '%s' \"$1\"\nprintf '%s' \"$2\" >&2\nexit \"$3\""
                        ))
                        .arg("encoding-control")
                        .arg(positive)
                        .arg(if control { negative } else { "" })
                        .arg(if control { "1" } else { "0" });
                    let observed = crate::process::run_command(
                        &mut command,
                        std::time::Duration::from_secs(5),
                    )?;
                    let decoded = serde_json::from_value(serde_json::to_value(&observed)?)?;
                    let expected = if !valid {
                        "error"
                    } else if control {
                        "rejected"
                    } else {
                        "accepted"
                    };
                    assert_eq!(
                        checker_verdict(implementation, &decoded),
                        expected,
                        "{implementation:?} control={control} stderr={stderr_pipe} valid={valid}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn unknown_checker_encoding_cannot_qualify_a_result() {
    for stderr_pipe in [false, true] {
        let mut result = output(
            ProcessStatus::Success,
            Some(0),
            "Checked 17 declarations with no errors\n",
            "",
        );
        if stderr_pipe {
            result.stderr_utf8 = None;
        } else {
            result.stdout_utf8 = None;
        }
        assert_eq!(checker_verdict(Checker::Nanoda, &result), "error");
        for (status, expected) in [
            (ProcessStatus::Timeout, "timeout"),
            (ProcessStatus::StorageLimit, "storage-limit"),
        ] {
            result.status = status;
            assert_eq!(checker_verdict(Checker::Nanoda, &result), expected);
        }
    }
}

#[test]
fn export_identity_needs_the_requested_theorem() {
    let work = tempfile::tempdir().unwrap();
    let path = work.path().join("export.ndjson");
    fs::write(
        &path,
        concat!(
            "{\"meta\":{\"format\":{\"version\":\"3.1.0\"}}}\n",
            "{\"str\":{\"pre\":0,\"str\":\"actual\"},\"in\":1}\n",
            "{\"thm\":{\"name\":1}}\n",
        ),
    )
    .unwrap();
    assert!(inspect_export(&path, &["actual".into()], "3.1.0", true).is_ok());
    assert!(inspect_export(&path, &["other".into()], "3.1.0", true).is_err());
    assert!(inspect_export(&path, &["actual".into()], "4.0.0", true).is_err());
}

#[test]
fn sorry_and_native_compiler_axioms_block_the_export() {
    for axiom in ["sorryAx", "Lean.trustCompiler", "Lean.ofReduceBool"] {
        let work = tempfile::tempdir().unwrap();
        let path = work.path().join("export.ndjson");
        fs::write(&path, format!(
            "{{\"meta\":{{\"format\":{{\"version\":\"3.1.0\"}}}}}}\n{{\"str\":{{\"pre\":0,\"str\":\"{axiom}\"}},\"in\":1}}\n{{\"axiom\":{{\"name\":1}}}}\n{{\"str\":{{\"pre\":0,\"str\":\"claim\"}},\"in\":2}}\n{{\"thm\":{{\"name\":2}}}}\n"
        )).unwrap();
        assert!(inspect_export(&path, &["claim".into()], "3.1.0", true).is_err());
    }
}

#[test]
fn checker_disagreement_blocks_acceptance() {
    let complete = vec![["rejected", "rejected"]; CONTROL_COUNT];
    for pair in [["accepted", "rejected"], ["rejected", "accepted"]] {
        assert_eq!(
            recheck_outcome(pair, "accepted", &complete),
            ("checker-disagreement", true)
        );
        let mut controls = complete.clone();
        controls[CONTROL_COUNT - 1] = pair;
        assert_eq!(
            recheck_outcome(["accepted", "accepted"], "accepted", &controls),
            ("checker-disagreement", true)
        );
    }
    assert_eq!(
        recheck_outcome(["accepted", "accepted"], "accepted", &complete),
        ("accepted", false)
    );
    assert_eq!(
        recheck_outcome(["rejected", "rejected"], "rejected", &complete),
        ("proof-failure", false)
    );
    assert_eq!(
        recheck_outcome(["accepted", "error"], "accepted", &complete),
        ("unavailable", false)
    );
}

#[test]
fn every_control_needs_both_kernel_rejections() {
    let complete = vec![["rejected", "rejected"]; CONTROL_COUNT];
    for control in 0..CONTROL_COUNT {
        for checker in 0..2 {
            for failure in ["accepted", "error", "timeout", "storage-limit"] {
                let mut controls = complete.clone();
                controls[control][checker] = failure;
                assert_ne!(
                    recheck_outcome(["accepted", "accepted"], "accepted", &controls).0,
                    "accepted"
                );
            }
        }
    }
    for count in 0..CONTROL_COUNT {
        assert_eq!(
            recheck_outcome(["accepted", "accepted"], "accepted", &complete[..count]),
            ("invalid-control-failure", false)
        );
    }
}

#[test]
fn a_correct_declaration_still_needs_both_kernels() {
    let controls = vec![["rejected", "rejected"]; CONTROL_COUNT];
    for missing in ["error", "timeout", "storage-limit", "rejected"] {
        assert_ne!(
            recheck_outcome(["accepted", missing], "accepted", &controls).0,
            "accepted"
        );
        assert_ne!(
            recheck_outcome([missing, "accepted"], "accepted", &controls).0,
            "accepted"
        );
    }
}

#[test]
fn producer_replay_limits_are_not_proof_rejections() {
    let controls = [["rejected", "rejected"]; CONTROL_COUNT];
    for (producer, expected) in [
        ("timeout", "timeout"),
        ("storage-limit", "storage-limit"),
        ("error", "producer-replay-failure"),
        ("rejected", "checker-disagreement"),
    ] {
        assert_eq!(
            recheck_outcome(["accepted", "accepted"], producer, &controls),
            (expected, expected == "checker-disagreement")
        );
    }
}

#[test]
fn published_controls_include_both_pr14807_exploits() {
    let lock: Value = serde_json::from_str(LOCK).unwrap();
    let controls = lock["controls"].as_array().unwrap();
    assert_eq!(controls.len(), CONTROL_COUNT);
    for id in [
        "lean-pr14576",
        "lean-pr14613",
        "lean-pr14616-const",
        "lean-pr14616-proj",
        "lean-pr14806-rec",
        "lean-pr14806-proj",
        "lean-pr14807-proj",
        "lean-pr14807-rec",
    ] {
        let control = controls.iter().find(|control| control["id"] == id).unwrap();
        assert_eq!(control["source_sha256"].as_str().unwrap().len(), 64);
        assert_eq!(control["export_sha256"].as_str().unwrap().len(), 64);
    }
    assert_eq!(
        controls
            .iter()
            .find(|control| control["id"] == "lean-pr14807-proj")
            .unwrap()["export_sha256"],
        "1c9d8a266c198b7d4a1cfbe3fffd2de2d2b75e603fb3cedfa5d5309f7b295b9d"
    );
}

#[test]
fn official_export_parse_errors_are_not_kernel_rejections() {
    let parse_error = output(ProcessStatus::Failure, Some(1), "", "Expr.const invalid");
    assert_eq!(
        checker_verdict(Checker::OfficialExport, &parse_error),
        "error"
    );
    let rejected = output(
        ProcessStatus::Failure,
        Some(1),
        "",
        "COMPILER_LAB_KERNEL_REJECTED: (kernel) type expected",
    );
    assert_eq!(
        checker_verdict(Checker::OfficialExport, &rejected),
        "rejected"
    );
    let accepted = output(
        ProcessStatus::Success,
        Some(0),
        "COMPILER_LAB_KERNEL_ACCEPTED: 17 declarations",
        "",
    );
    assert_eq!(
        checker_verdict(Checker::OfficialExport, &accepted),
        "accepted"
    );
}

#[test]
fn old_producer_constraints_do_not_claim_fixed_producer_kernels() {
    for toolchain in [
        "leanprover/lean4:v4.29.0",
        "leanprover/lean4:v4.30.0-rc1",
        "leanprover/lean4:v4.33.0",
    ] {
        let evidence = producer_soundness(toolchain);
        assert!(
            evidence["missing_fixes"]
                .as_array()
                .unwrap()
                .contains(&json!(14807))
        );
        assert_eq!(evidence["replay_toolchain"], "leanprover/lean4:v4.33.1");
        assert_eq!(evidence["replay_missing_fixes"], json!([]));
    }
}

#[test]
#[ignore = "Needs provisioned producer profiles and the fixed official replay toolchain"]
fn real_profile_export_compatibility() {
    let manifest = PathBuf::from(std::env::var_os("COMPILER_LAB_LEAN_RECHECK").unwrap());
    let profiles: Profiles = serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
    assert_eq!(profiles.schema, 2);
    let toolchain = std::env::var("COMPILER_LAB_LEAN_RECHECK_SMOKE_PROFILE").unwrap();
    let profile = profiles.profiles.get(&toolchain).unwrap();
    authenticate_profile(profile, &toolchain).unwrap();
    let work = PathBuf::from(std::env::var_os("COMPILER_LAB_LEAN_RECHECK_SMOKE_OUT").unwrap());
    fs::create_dir(&work).unwrap();
    let work = work.canonicalize().unwrap();
    let project = work.join("project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("lean-toolchain"), format!("{toolchain}\n")).unwrap();
    fs::write(
        project.join("KernelSmoke.lean"),
        "theorem kernelSmoke : True := True.intro\n",
    )
    .unwrap();
    let paths = project.to_str().unwrap();
    let mut session = CommonOptions {
        out: work.join("compile"),
        toolchain: "lean".into(),
        timeout_ms: 600_000,
        max_storage_mib: 8192,
        min_free_mib: 0,
        check_lifecycle: false,
    }
    .session()
    .unwrap();
    let mut compile = pinned_command(profile, &profile.lean.path, &project, paths).unwrap();
    compile.args(["-o", "KernelSmoke.olean", "KernelSmoke.lean"]);
    assert!(process_passed(
        &session.run("profile-smoke-compile", &mut compile).unwrap()
    ));
    let evidence = check_standalone(
        &project,
        paths,
        "KernelSmoke",
        &["kernelSmoke".into()],
        &work.join("replay"),
        600_000,
    )
    .unwrap();
    println!("{}", serde_json::to_string_pretty(&evidence).unwrap());
    assert_eq!(
        evidence["controls"].as_array().unwrap().len(),
        CONTROL_COUNT * 2
    );
    assert_eq!(evidence["controls_passed"], true);
    assert_eq!(evidence["accepted"], true);
    assert_eq!(evidence["checkers"].as_array().unwrap().len(), 2);
}

#[test]
#[ignore = "Needs provisioned producer profiles and the fixed official replay toolchain"]
fn native_evaluation_axioms_are_refused() {
    let manifest = PathBuf::from(std::env::var_os("COMPILER_LAB_LEAN_RECHECK").unwrap());
    let profiles: Profiles = serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
    let toolchain = std::env::var("COMPILER_LAB_LEAN_RECHECK_SMOKE_PROFILE").unwrap();
    let profile = profiles.profiles.get(&toolchain).unwrap();
    authenticate_profile(profile, &toolchain).unwrap();
    let work = PathBuf::from(std::env::var_os("COMPILER_LAB_LEAN_RECHECK_SMOKE_OUT").unwrap());
    fs::create_dir(&work).unwrap();
    let work = work.canonicalize().unwrap();
    let project = work.join("project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("lean-toolchain"), format!("{toolchain}\n")).unwrap();
    fs::write(
        project.join("NativeSmoke.lean"),
        "theorem ordinarySmoke : (2 + 2 : Nat) = 4 := rfl\n\
         theorem nativeSmoke : (2 + 2 : Nat) = 4 := by native_decide\n\
         def helper : (2 + 2 : Nat) = 4 := nativeSmoke\n\
         theorem transitiveSmoke : (2 + 2 : Nat) = 4 := helper\n",
    )
    .unwrap();
    let paths = project.to_str().unwrap();
    let mut session = CommonOptions {
        out: work.join("compile"),
        toolchain: "lean".into(),
        timeout_ms: 600_000,
        max_storage_mib: 8192,
        min_free_mib: 0,
        check_lifecycle: false,
    }
    .session()
    .unwrap();
    let mut compile = pinned_command(profile, &profile.lean.path, &project, paths).unwrap();
    compile.args(["-o", "NativeSmoke.olean", "NativeSmoke.lean"]);
    assert!(process_passed(
        &session.run("native-smoke-compile", &mut compile).unwrap()
    ));
    let ordinary = check_standalone(
        &project,
        paths,
        "NativeSmoke",
        &["ordinarySmoke".into()],
        &work.join("ordinary"),
        600_000,
    )
    .unwrap();
    assert_eq!(ordinary["accepted"], true);
    for (declaration, directory) in [("nativeSmoke", "native"), ("transitiveSmoke", "transitive")] {
        let evidence = check_standalone(
            &project,
            paths,
            "NativeSmoke",
            &[declaration.into()],
            &work.join(directory),
            600_000,
        )
        .unwrap();
        assert_eq!(evidence["accepted"], false, "{declaration}");
        let detail = evidence["detail"].as_str().unwrap_or_default();
        assert!(
            detail.contains("unapproved axiom"),
            "{declaration}: {detail}"
        );
    }
}

#[cfg(unix)]
#[test]
fn changed_nanoda_configuration_cannot_qualify_a_checker_result() {
    use std::os::unix::fs::PermissionsExt;

    let work = tempfile::tempdir().unwrap();
    let executable = work.path().join("checker");
    fs::write(
        &executable,
        "#!/bin/sh\nif test -f \"$1.change\"; then printf '{}\\n' > \"$1\"; fi\nprintf 'Checked 17 declarations with no errors\\n'\n",
    )
    .unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let tool = json!({
        "path":executable,"sha256":sha256(&executable).unwrap(),
        "source_revision":"controlled-fixture"
    });
    let profile: Profile = serde_json::from_value(json!({
        "lean":tool,"leanchecker":tool,"exporter":tool,"nanoda":tool,
        "official_export":tool,"replay_lean":tool,"replay_toolchain":"controlled-fixture",
        "replay_distribution":null,"producer_runtime":[],"replay_runtime":[],
        "official_adapter_sha256":"unqualified-control",
        "official_exporter_revision":"controlled-fixture",
        "controls_directory":work.path(),"format":"controlled-fixture"
    }))
    .unwrap();
    for changed in [false, true] {
        let directory = work
            .path()
            .join(if changed { "changed" } else { "original" });
        fs::create_dir(&directory).unwrap();
        if changed {
            fs::write(directory.join("nanoda-fixture.json.change"), b"change").unwrap();
        }
        let mut session = CommonOptions {
            out: directory.join("session"),
            toolchain: crate::PINNED_RUST.to_owned(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let record = nanoda(
            &mut session,
            &profile,
            &directory,
            "",
            &directory.join("subject.ndjson"),
            "fixture",
            false,
        )
        .unwrap();
        assert_eq!(
            record["verdict"],
            if changed { "error" } else { "accepted" }
        );
        assert_eq!(record["process"]["status"], "success");
        if changed {
            assert_eq!(record["observed_verdict"], "accepted");
            assert_eq!(record["axiom_audit"]["mode"], "unverified");
        }
    }
}

#[test]
fn configuration_binding_checks_bytes_not_only_length() {
    let work = tempfile::tempdir().unwrap();
    let path = work.path().join("configuration.json");
    let original = b"{\"num_threads\":1}";
    fs::write(&path, original).unwrap();
    assert!(verify_nanoda_configuration(&path, original).is_ok());
    fs::write(&path, b"{\"num_threads\":2}").unwrap();
    assert!(verify_nanoda_configuration(&path, original).is_err());
}

#[test]
fn lean_conformance_manifest_is_complete() {
    let manifest: Value = serde_json::from_str(include_str!("corpus.json")).unwrap();
    assert_eq!(manifest["schema"], 1);
    let cases = manifest["cases"].as_array().unwrap();
    let mut ids = BTreeSet::new();
    for case in cases {
        for key in [
            "id",
            "category",
            "kind",
            "source",
            "declarations",
            "expected",
            "rationale",
        ] {
            assert!(case.get(key).is_some(), "{key}");
        }
        assert!(ids.insert(case["id"].as_str().unwrap().to_owned()));
        assert!(["positive", "negative"].contains(&case["kind"].as_str().unwrap()));
        for verdict in case["expected"].as_object().unwrap().values() {
            assert!(["accepted", "rejected"].contains(&verdict.as_str().unwrap()));
        }
        let source = PathBuf::from("src/validation/lean_recheck/corpus")
            .join(case["source"].as_str().unwrap());
        assert!(source.is_file(), "{}", source.display());
    }
    for category in [
        "function-eta",
        "structure-eta",
        "application-saturating-counter",
        "application-slice-range",
        "application-packed-fields",
        "application-signed-scale",
        "application-mix64",
    ] {
        assert!(cases.iter().any(|case| case["category"] == category));
    }
}

#[test]
#[ignore = "Needs provisioned producer profiles and the fixed official replay toolchain"]
fn real_profile_semantic_corpus() {
    let manifest: Value = serde_json::from_str(include_str!("corpus.json")).unwrap();
    let toolchain = manifest["profile"].as_str().unwrap();
    let profiles: Profiles =
        serde_json::from_slice(&fs::read(".tools/lean-recheck/profiles.json").unwrap()).unwrap();
    let profile = profiles.profiles.get(toolchain).unwrap();
    authenticate_profile(profile, toolchain).unwrap();
    let work = std::env::temp_dir().join("lean-corpus");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();
    for case in manifest["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let positive = case["kind"] == "positive";
        let project = work.join(id);
        fs::create_dir(&project).unwrap();
        fs::write(project.join("lean-toolchain"), format!("{toolchain}\n")).unwrap();
        let source = fs::read_to_string(
            PathBuf::from("src/validation/lean_recheck/corpus")
                .join(case["source"].as_str().unwrap()),
        )
        .unwrap();
        let module = case["declarations"][0].as_str().unwrap().to_owned();
        let module_name = if positive {
            module.clone()
        } else {
            "EtaBase".into()
        };
        fs::write(project.join(format!("{module_name}.lean")), &source).unwrap();
        let paths = project.to_str().unwrap();
        let mut session = CommonOptions {
            out: work.join(format!("{id}-compile")),
            toolchain: "lean".into(),
            timeout_ms: 600_000,
            max_storage_mib: 8192,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let mut compile = pinned_command(profile, &profile.lean.path, &project, paths).unwrap();
        compile.args([
            "-o",
            &format!("{module_name}.olean"),
            &format!("{module_name}.lean"),
        ]);
        assert!(process_passed(
            &session.run(&format!("{id}-compile"), &mut compile).unwrap()
        ));
        let check_work = work.join(format!("{id}-check"));
        if positive {
            let evidence = check_standalone(
                &project,
                paths,
                &module_name,
                std::slice::from_ref(&module),
                &check_work,
                600_000,
            )
            .unwrap();
            assert_eq!(evidence["accepted"], true, "{id}: {evidence}");
        } else {
            let category = case["category"].as_str().unwrap();
            let positive = manifest["cases"]
                .as_array()
                .unwrap()
                .iter()
                .find(|candidate| {
                    candidate["category"] == category && candidate["kind"] == "positive"
                })
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned();
            let accepted = work.join(format!("{positive}-check/kernel-recheck/accepted.ndjson"));
            let source = fs::read_to_string(&accepted).unwrap();
            let mut mutated = String::new();
            for line in source.lines() {
                if line.starts_with("{\"thm\"") {
                    let mut item: Value = serde_json::from_str(line).unwrap();
                    let value = item["thm"]["value"].clone();
                    item["thm"]["type"] = value;
                    mutated.push_str(&serde_json::to_string(&item).unwrap());
                } else {
                    mutated.push_str(line);
                }
                mutated.push('\n');
            }
            let artifact = work.join(format!("{id}.ndjson"));
            fs::write(&artifact, mutated).unwrap();
            let mut session = CommonOptions {
                out: work.join(format!("{id}-mutation")),
                toolchain: "lean".into(),
                timeout_ms: 600_000,
                max_storage_mib: 8192,
                min_free_mib: 0,
                check_lifecycle: false,
            }
            .session()
            .unwrap();
            let official = official_export(
                &mut session,
                profile,
                &work.join(format!("{id}-mutation")),
                paths,
                &artifact,
                id,
                true,
            )
            .unwrap();
            assert_eq!(official["verdict"], "rejected", "{id}: {official}");
            let independent = nanoda(
                &mut session,
                profile,
                &work.join(format!("{id}-mutation")),
                paths,
                &artifact,
                id,
                true,
            )
            .unwrap();
            assert_eq!(independent["verdict"], "rejected", "{id}: {independent}");
        }
    }
}

#[test]
fn the_lean_session_receipt_matches_its_sources() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/lean_session");
    let receipt: serde_json::Value = serde_json::from_slice(&fs::read(root.join("receipt.json"))?)?;
    assert_eq!(receipt["outcome"], "pass");
    assert_eq!(
        receipt["challenge"]["sha256"],
        sha256(&root.join("challenge.lean"))?
    );
    assert_eq!(
        receipt["proposal"]["sha256"],
        sha256(&root.join("proposal.json"))?
    );
    assert_eq!(
        receipt["accepted"]["candidate"]["sha256"],
        sha256(&root.join("accepted.lean"))?
    );
    Ok(())
}

#[test]
fn the_lean_repl_receipt_matches_its_sources() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/lean_repl");
    let receipt: serde_json::Value = serde_json::from_slice(&fs::read(root.join("receipt.json"))?)?;
    assert_eq!(receipt["mode"], "repl");
    assert_eq!(receipt["outcome"], "pass");
    assert_eq!(
        receipt["challenge"]["sha256"],
        sha256(&root.join("challenge.lean"))?
    );
    assert_eq!(
        receipt["proposal"]["sha256"],
        sha256(&root.join("proposal.json"))?
    );
    assert_eq!(
        receipt["accepted"]["candidate"]["sha256"],
        sha256(&root.join("accepted.lean"))?
    );
    Ok(())
}

#[test]
fn the_semanteq_433_receipt_matches_its_patch() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/semanteq_433");
    let receipt: serde_json::Value = serde_json::from_slice(&fs::read(root.join("receipt.json"))?)?;
    assert_eq!(receipt["outcome"], "pass");
    assert_eq!(receipt["statement_audit"], "pass");
    assert_eq!(receipt["patch_sha256"], sha256(&root.join("port.patch"))?);
    assert_eq!(
        receipt["semanteq"],
        "f92767000e14d11744580946980cf874324f5d19"
    );
    assert_eq!(
        receipt["audit_driver"]["request_sha256"],
        sha256(&root.join("audit-request.json"))?
    );
    assert_eq!(
        receipt["audit_driver"]["output_sha256"],
        sha256(&root.join("audit-output.json"))?
    );
    assert_eq!(
        receipt["audit_driver"]["directions"],
        json!(["ref_to_cand:PASS", "cand_to_ref:PASS"])
    );
    assert_eq!(
        receipt["controls"]["missing_second_direction"]["request_sha256"],
        sha256(&root.join("audit-missing-direction-request.json"))?
    );
    assert_eq!(
        receipt["controls"]["missing_second_direction"]["stdout_sha256"],
        sha256(&root.join("audit-missing-direction.out"))?
    );
    assert_eq!(
        receipt["controls"]["extra_assumption"]["request_sha256"],
        sha256(&root.join("audit-extra-request.json"))?
    );
    assert_eq!(
        receipt["controls"]["extra_assumption"]["output_sha256"],
        sha256(&root.join("audit-extra-output.json"))?
    );
    for (section, request, output) in [
        (
            "repair_corpus",
            "audit-repair-request.json",
            "audit-repair-output.json",
        ),
        (
            "application",
            "audit-application-request.json",
            "audit-application-output.json",
        ),
        (
            "negative_control",
            "audit-negative-request.json",
            "audit-negative-output.json",
        ),
    ] {
        assert_eq!(
            receipt[section]["request_sha256"],
            sha256(&root.join(request))?,
            "{section}"
        );
        assert_eq!(
            receipt[section]["output_sha256"],
            sha256(&root.join(output))?,
            "{section}"
        );
    }
    Ok(())
}
