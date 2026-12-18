use super::*;

pub(super) const LOCK: &str = include_str!("controls.json");
pub(super) const CONTROL_COUNT: usize = 9;
const ADAPTER: &str = include_str!("OfficialExport.lean");
const REPLAY_TOOLCHAIN: &str = crate::lean::TOOLCHAIN;
const RELEASES: &str = include_str!("releases.json");
const REPLAY_COMMIT: &str = "819816b2e0a3bf405af45ae5c7af2491d8f5bee6";
const REPLAY_EXPORTER: &str = "15f6055e299ad5b89345e533cc2192f4cc00f659";

#[derive(Deserialize)]
struct ControlLock {
    controls: Vec<InvalidControl>,
    archive_url: String,
    archive_sha256: String,
    source_limits: Value,
}

#[derive(Deserialize)]
struct InvalidControl {
    id: String,
    export_sha256: String,
    source_url: String,
    source_sha256: String,
    fixes: Vec<u32>,
    source_change: String,
}

fn producer_revision(toolchain: &str) -> Option<(&'static str, &'static str)> {
    match toolchain {
        "leanprover/lean4:v4.29.0" => Some((
            "98dc76e3c0a9b856c9b98726b713fb04fab16740",
            "caccfbebbc99077962b3321125b2375bb3fa22db",
        )),
        "leanprover/lean4:v4.30.0-rc1" => Some((
            "714601baf118066cbf3f282361339c6d06665b2a",
            "fb517af7d71065b28c256348afdf764308acc369",
        )),
        "leanprover/lean4:v4.33.0" => {
            Some(("d8b18978322de05a8f3dba51ef03cf5461676c17", REPLAY_EXPORTER))
        }
        REPLAY_TOOLCHAIN => Some((REPLAY_COMMIT, REPLAY_EXPORTER)),
        "leanprover/lean4:v4.34.0" => Some((
            "293d5d0c0c3f3dded4688b3ccd6a33939ac5102b",
            "076e8e57707e813375e8f9da8bf989799ace9680",
        )),
        "leanprover/lean4:v4.35.0" => Some((
            "eb6cafb7290e8bd5f2937522d8d804f58f02bafc",
            "5a9a355dc6c5fd82b69058d433e2ae2e8dfbf8fe",
        )),
        _ => None,
    }
}

pub(super) fn authenticate_profile(profile: &Profile, toolchain: &str) -> Result<()> {
    let (producer, exporter) = producer_revision(toolchain)
        .context("The producer toolchain has no authenticated source revision")?;
    ensure!(
        profile.lean.source_revision == producer
            && profile.leanchecker.source_revision == producer
            && profile.exporter.source_revision == exporter,
        "The producer source revision differs from its exact toolchain"
    );
    ensure!(
        profile.replay_toolchain == REPLAY_TOOLCHAIN
            && profile.replay_lean.source_revision == REPLAY_COMMIT
            && profile.official_export.source_revision == REPLAY_COMMIT
            && profile.official_exporter_revision == REPLAY_EXPORTER
            && profile.official_adapter_sha256
                == format!("{:x}", Sha256::digest(ADAPTER.as_bytes())),
        "The fixed official replay identity is incomplete or unsupported"
    );
    let releases: BTreeMap<String, Value> = serde_json::from_str(RELEASES)?;
    ensure!(
        releases
            .values()
            .any(|release| release == &profile.replay_distribution),
        "The fixed replay distribution lacks an authenticated official release"
    );
    ensure!(
        profile.nanoda.source_revision == "8de7e0c4ed3052745a7f8725164efd9e76d84c56",
        "The independent kernel source revision is unsupported"
    );
    for (runtime, revision) in [
        (&profile.producer_runtime, producer),
        (&profile.replay_runtime, REPLAY_COMMIT),
    ] {
        ensure!(!runtime.is_empty(), "The runtime identity list is empty");
        ensure!(
            runtime.iter().all(|tool| tool.source_revision == revision),
            "A runtime library has a different source revision"
        );
    }
    for tool in profile_tools(profile) {
        ensure!(
            tool.path.is_absolute(),
            "A checker identity path is not absolute"
        );
        ensure!(
            sha256(&tool.path)? == tool.sha256,
            "A pinned Lean checker or runtime library changed"
        );
    }
    Ok(())
}

fn profile_tools(profile: &Profile) -> impl Iterator<Item = &Tool> {
    [
        &profile.lean,
        &profile.leanchecker,
        &profile.exporter,
        &profile.nanoda,
        &profile.official_export,
        &profile.replay_lean,
    ]
    .into_iter()
    .chain(profile.producer_runtime.iter())
    .chain(profile.replay_runtime.iter())
}

pub(super) fn producer_soundness(toolchain: &str) -> Value {
    let old = matches!(
        toolchain,
        "leanprover/lean4:v4.29.0" | "leanprover/lean4:v4.30.0-rc1"
    );
    let mut missing = Vec::new();
    if old {
        missing.extend([14576, 14577, 14613, 14498, 14607, 14609, 14616]);
    }
    if old || toolchain == "leanprover/lean4:v4.33.0" {
        missing.extend([14807, 14843, 14806, 14838, 14833]);
    }
    json!({
        "toolchain":toolchain,"missing_fixes":missing,
        "constraint":match toolchain {
            "leanprover/lean4:v4.29.0" => "The current Sail proof library and generated model use Lean 4.29.0. This gate does not change model semantics.",
            "leanprover/lean4:v4.30.0-rc1" => "The pinned SemantEq and Mathlib closure use Lean 4.30.0-rc1. This gate does not change that closure.",
            "leanprover/lean4:v4.33.0" => "Legacy Vermilion artifacts need their original producer. Fixed replay does not change those artifacts.",
            _ => "No pre-4.33.1 producer constraint applies."
        },
        "replay_toolchain":REPLAY_TOOLCHAIN,"replay_missing_fixes":[],
        "scope":"Fixed official replay and the independent kernel must reject every required control. Producer version alone does not establish replay compatibility."
    })
}

pub(super) fn official_export(
    session: &mut Session,
    profile: &Profile,
    root: &Path,
    lean_path: &str,
    export: &Path,
    suffix: &str,
    control: bool,
) -> Result<Value> {
    let mut invocation = command(&profile.official_export.path, root, lean_path);
    let sysroot = profile
        .replay_lean
        .path
        .parent()
        .and_then(Path::parent)
        .context("The fixed replay toolchain has no root")?;
    invocation
        .env("LEAN_SYSROOT", sysroot)
        .env_remove("LEAN_TOOLCHAIN")
        .arg(export);
    measured(
        session,
        &format!("lean-recheck-official-{suffix}"),
        invocation,
        Checker::OfficialExport,
        control,
    )
}

pub(super) fn checker_error(checker: Checker<'_>, control: bool, error: anyhow::Error) -> Value {
    json!({"implementation":checker.name(),"role":if control {"invalid-control"} else {"proof"},
        "verdict":"error","detail":format!("{error:#}")})
}

pub(super) fn invalid_controls(
    session: &mut Session,
    profile: &Profile,
    root: &Path,
    paths: &str,
) -> Result<(Value, Vec<Value>, Vec<[String; 2]>)> {
    let lock: ControlLock = serde_json::from_str(LOCK)?;
    ensure!(
        lock.controls.len() == CONTROL_COUNT,
        "The required invalid control list is incomplete"
    );
    let mut records = Vec::with_capacity(lock.controls.len() * 2);
    let mut verdicts = Vec::with_capacity(lock.controls.len());
    for control in &lock.controls {
        let result = (|| -> Result<[Value; 2]> {
            let export = profile
                .controls_directory
                .join(format!("{}.ndjson", control.id));
            let source = profile
                .controls_directory
                .join(format!("{}.lean", control.id));
            ensure!(
                sha256(&export)? == control.export_sha256,
                "The frozen invalid export changed"
            );
            ensure!(
                sha256(&source)? == control.source_sha256,
                "The published invalid source changed"
            );
            let retained = root.join(format!("{}.ndjson", control.id));
            fs::copy(&export, &retained)?;
            fs::copy(&source, root.join(format!("{}.lean", control.id)))?;
            inspect_export(&retained, &[], &profile.format, false)?;
            let official =
                official_export(session, profile, root, paths, &retained, &control.id, true)
                    .unwrap_or_else(|error| checker_error(Checker::OfficialExport, true, error));
            let independent = nanoda(session, profile, root, paths, &retained, &control.id, true)
                .unwrap_or_else(|error| checker_error(Checker::Nanoda, true, error));
            let integrity = (|| -> Result<()> {
                ensure!(
                    sha256(&retained)? == control.export_sha256,
                    "The invalid export changed during replay"
                );
                ensure!(
                    sha256(&export)? == control.export_sha256
                        && sha256(&source)? == control.source_sha256,
                    "The invalid control source changed during replay"
                );
                Ok(())
            })();
            let mut pair = [official, independent];
            if let Err(error) = integrity {
                for record in &mut pair {
                    record["observed_verdict"] = record["verdict"].clone();
                    record["verdict"] = json!("error");
                    record["integrity_error"] = json!(format!("{error:#}"));
                }
            }
            Ok(pair)
        })();
        let pair = match result {
            Ok(pair) => pair,
            Err(error) => [Checker::OfficialExport, Checker::Nanoda].map(|implementation| {
                checker_error(implementation, true, anyhow::anyhow!(format!("{error:#}")))
            }),
        };
        verdicts.push(
            pair.each_ref()
                .map(|record| record["verdict"].as_str().unwrap_or("error").to_owned()),
        );
        for mut record in pair {
            record["control_id"] = json!(control.id);
            record["source"] = json!({"url":control.source_url,"sha256":control.source_sha256,"change":control.source_change,"fixes":control.fixes});
            record["export_sha256"] = json!(control.export_sha256);
            records.push(record);
        }
    }
    let metadata = json!({"archive":lock.archive_url,"archive_sha256":lock.archive_sha256,
        "control_lock_sha256":format!("{:x}",Sha256::digest(LOCK.as_bytes())),
        "required_controls":lock.controls.iter().map(|control| &control.id).collect::<Vec<_>>(),
        "source_limits":lock.source_limits});
    fs::write(
        root.join("controls-evidence.json"),
        serde_json::to_vec_pretty(&json!({
            "control":metadata,"controls":records,"verdicts":verdicts
        }))?,
    )?;
    Ok((metadata, records, verdicts))
}
