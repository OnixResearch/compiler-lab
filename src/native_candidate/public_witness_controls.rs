use super::*;

#[test]
fn public_witness_rejects_source_drift_before_execution() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("source.s");
    fs::write(&source, b"different source")?;
    let out = dir.path().join("out");
    let mut options = options(&out, dir.path(), &source);
    options.case = Some(dir.path().join("unused-case.json"));
    let expected = digest(b"retained source");
    assert!(!run_single_bound(options, None, Some((&expected, "unused")), None)?);
    let report: Value = load(&out.join("report.json"))?;
    assert_eq!(report["outcome"], "replay_identity_mismatch");
    assert!(report.get("execution").is_none());
    Ok(())
}

#[test]
fn public_witness_checks_observation_shape_and_abi() -> Result<()> {
    let mut case = crate::case::generate(29, 1);
    case.inputs.truncate(1);
    let expected = case.expected()[0];
    let actual = expected ^ u64::MAX;
    let address = runner::ADDRESS;
    let report = |stdout: String| json!({"outcome": "mismatch", "assembly_sha256": "source",
        "bytes_sha256": "artifact", "execution": {"stdout": stdout}, "detail": "PRIVATE_VALUE_CANARY"});
    let valid = report(format!("ADDRESS {address}\n0 {actual} 0\n"));
    assert_eq!(checked(&case, &[7], &valid, "source")?.mismatch,
        Some(Mismatch { invocation: 7, word: 0, expected, actual }));
    for invalid in [
        format!("ADDRESS {address}\n0 {actual} 1\n"),
        format!("ADDRESS {address}\n0 {actual} 0\nextra\n"),
        format!("ADDRESS {address}\n0 -1 0\n"),
        format!("ADDRESS {address}\n"),
    ] {
        assert!(checked(&case, &[7], &report(invalid), "source").is_err());
    }
    assert!(checked(&case, &[7], &valid, "changed").is_err());
    Ok(())
}

#[derive(clap::Parser)]
struct Cli {
    #[command(flatten)]
    options: Options,
}

fn options(out: &Path, comparison: &Path, assembly: &Path) -> Options {
    use clap::Parser;
    Cli::parse_from([
        "fixture", "--out", out.to_str().unwrap(), "--comparison", comparison.to_str().unwrap(),
        "--assembly", assembly.to_str().unwrap(), "--feedback", "--min-free-mib", "0",
        "--isolation", if cfg!(target_os = "linux") { "linux" } else { "darwin" },
    ]).options
}

#[test]
fn public_witness_lock_budget_private_trap_and_closure() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let case = crate::case::generate(20, 1);
    let export = Partition::create(vec![case], 2, 2)?;
    export.write(dir.path())?;
    let score = dir.path().join("evaluator/scored.json");
    let hidden = score.with_extension("hidden");
    fs::rename(&score, &hidden)?;
    fs::create_dir(&score)?;
    let source = dir.path().join("source.s");
    fs::write(&source, b"SYNTHETIC_SOURCE_MARKER")?;
    let mut options = options(&dir.path().join("out"), dir.path(), &source);
    let (first, lock) = prepare(&options)?;
    assert_eq!(first.ledger.feedback_calls, 1);
    assert!(first.scored.is_none());
    let mut final_options = options.clone();
    final_options.feedback = false;
    assert!(prepare(&final_options).err().unwrap().to_string().contains("locked"));
    drop(lock);
    let (second, lock) = prepare(&options)?;
    assert_eq!(second.ledger.feedback_calls, 2);
    assert_eq!(second.ledger.submissions.len(), 2);
    drop(lock);
    assert!(prepare(&options).err().unwrap().to_string().contains("feedback budget"));
    fs::remove_dir(&score)?;
    fs::rename(hidden, score)?;
    options.feedback = false;
    let (finalized, lock) = prepare(&options)?;
    assert!(finalized.ledger.finalized);
    assert_eq!(finalized.ledger.submissions.len(), 2);
    drop(lock);
    options.feedback = true;
    assert!(prepare(&options).err().unwrap().to_string().contains("frozen"));
    Ok(())
}

#[test]
#[ignore = "needs the local native fixture toolchain and OS isolation"]
fn public_witness_native_fixture_replays() -> Result<()> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/native_candidate/fixtures");
    for (name, candidate, output_index) in [
        ("scalar", "wrong-result", Value::Null),
        ("buffers", "buffers-wrong-output", json!(1)),
    ] {
        let dir = tempfile::tempdir()?;
        let public = read_case(&fixtures.join(format!("{name}.json")))?;
        let export = Partition::create(vec![public], 1, 1)?;
        export.write(dir.path())?;
        fs::remove_file(dir.path().join("evaluator/scored.json"))?;
        fs::create_dir(dir.path().join("evaluator/scored.json"))?;
        let out = dir.path().join("out");
        let mut options = options(&out, dir.path(), &fixtures.join(format!("{candidate}.s")));
        let canary = dir.path().join("canary.json");
        fs::write(&canary, br#"{"marker":"SYNTHETIC_METADATA_MARKER"}"#)?;
        options.metadata = Some(canary);
        assert!(!crate::native_candidate::run(options.clone())?);
        let bytes = fs::read(out.join("public-handoff/reply.json"))?;
        assert!(bytes.len() <= BYTES);
        assert!(!String::from_utf8_lossy(&bytes).contains("SYNTHETIC_METADATA_MARKER"));
        let reply: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(reply["outcome"], "mismatch");
        assert_eq!(reply["witness"]["output_index"], output_index);
        assert_eq!(reply["witness"]["invocations"].as_array().unwrap().len(), 1);
        let audit_path = out.join("public-witness-audit.json");
        let mut audit: Value = load(&audit_path)?;
        let trials = audit["trials"].as_array().unwrap();
        assert!((1..=TRIALS).contains(&trials.len()));
        assert_eq!(audit["reply_sha256"], digest(&bytes));
        options.assembly = None;
        options.metadata = None;
        options.comparison = None;
        options.feedback = false;
        options.replay = Some(out);
        options.common.out = dir.path().join("replay");
        assert!(!crate::native_candidate::run(options.clone())?);
        assert!(!options.common.out.join("public-handoff").exists());
        audit["trials"][0]["case_sha256"] = json!("changed");
        fs::write(audit_path, serde_json::to_vec(&audit)?)?;
        options.common.out = dir.path().join("changed-replay");
        assert!(crate::native_candidate::run(options).unwrap_err().to_string().contains("witness replay identity"));
    }
    Ok(())
}
