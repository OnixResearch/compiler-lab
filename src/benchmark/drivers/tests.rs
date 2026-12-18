use crate::benchmark::{
    CCompiler, Change, Comparison, Language, Outcome, Report, SCHEMA, Target, compare,
    distribution, generate, row,
};
use serde_json::json;
use std::fs::File;

fn report() -> Report {
    let hash = blake3::hash(b"driver").to_hex().to_string();
    let mut report: Report = serde_json::from_value(json!({
        "schema": SCHEMA, "kind": "compiler-lab-benchmark", "commit": "test", "dirty": false,
        "binary_blake3": hash, "debug_assertions": true, "dependency_lock_blake3": hash,
        "host": {"os": "linux", "architecture": "x86_64", "cpu": "test", "logical_cpus": 1, "os_version": "test"},
        "configuration": {"cache": ["cold"]}, "campaign_setup_ns": 0,
        "rows": [], "outcome": "pass", "detail": ""
    })).unwrap();
    for role in ["cpp-compiler", "cpp-clang++", "javac", "java"] {
        report.identities.insert(
            role.to_owned(),
            json!({"path": format!("/tools/{role}"), "blake3": hash}),
        );
    }
    let case = generate(1, 3);
    for target in [
        Target::Cpp {
            optimization: 0,
            compiler: CCompiler::selected("c++"),
            native_arch: false,
        },
        Target::Cpp {
            optimization: 0,
            compiler: CCompiler {
                name: "clang++".into(),
                program: "clang++".into(),
                arguments: vec![],
            },
            native_arch: false,
        },
        Target::Source {
            language: Language::Java,
            optimized: false,
        },
    ] {
        let mut row = row(
            &case,
            3,
            "compiler",
            &target.name(),
            "cold",
            "private",
            "case",
        )
        .unwrap();
        row.target = Some(target);
        row.outcome = Outcome::Pass;
        row.distributions
            .insert("total".into(), distribution(&[(100, 1)]));
        report.rows.push(row);
    }
    report
}

fn comparison(before: &Report, after: &Report, allow: bool) -> Comparison {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.json");
    serde_json::to_writer(File::create(&path).unwrap(), before).unwrap();
    compare(after, &path, allow).unwrap()
}

fn change<'a>(c: &'a Comparison, key: &str) -> &'a Change {
    c.rows.iter().find(|r| r.key == key).unwrap()
}

// r[verify benchmarks.tool_identity] r[verify benchmarks.cross_compiler]
#[test]
fn path_and_digest_each_bind_only_the_affected_rows() {
    let before = report();
    let key = &before.rows[0].key;
    let matrix = &before.rows[1].key;
    for (field, value) in [
        ("path", json!("/other/c++")),
        (
            "blake3",
            json!(blake3::hash(b"new driver").to_hex().as_str()),
        ),
    ] {
        let mut after = report();
        after.identities.get_mut("cpp-compiler").unwrap()[field] = value;
        after.identities.get_mut("cpp-clang++").unwrap()["process"] = json!({"elapsed_ms": 999});
        let refused = comparison(&before, &after, false);
        assert!(!refused.compatible);
        assert_eq!(change(&refused, key).outcome, "different_compiler");
        assert_eq!(change(&refused, key).percent_change, None);
        assert_eq!(change(&refused, matrix).percent_change, Some(0.0));

        let allowed = comparison(&before, &after, true);
        assert!(allowed.compatible && allowed.allow_cross_compiler);
        assert_eq!(change(&allowed, key).outcome, "compared_cross_compiler");
        assert_eq!(change(&allowed, key).percent_change, Some(0.0));
        let pair = serde_json::to_value(&allowed.drivers["cpp-compiler"]).unwrap();
        assert_eq!(
            pair["baseline"][field],
            before.identities["cpp-compiler"][field]
        );
        assert_eq!(
            pair["current"][field],
            after.identities["cpp-compiler"][field]
        );

        after.configuration["cache"] = json!(["cold", "warm"]);
        let incompatible = comparison(&before, &after, true);
        assert!(!incompatible.compatible);
        assert!(incompatible.rows.iter().all(|r| r.percent_change.is_none()));
    }
}

// r[verify benchmarks.tool_identity]
#[test]
fn a_known_compiler_change_cannot_excuse_an_absent_runtime_digest() {
    let mut before = report();
    let mut after = report();
    before
        .identities
        .get_mut("java")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("blake3");
    after.identities.get_mut("javac").unwrap()["path"] = json!("/other/javac");
    for allow in [false, true] {
        let result = comparison(&before, &after, allow);
        let rejected = change(&result, &after.rows[2].key);
        assert!(!result.compatible);
        assert_eq!(rejected.outcome, "missing_compiler_identity");
        assert_eq!(rejected.percent_change, None);
        assert!(
            result
                .reasons
                .iter()
                .any(|r| r.contains("baseline") && r.contains("BLAKE3 digest for java"))
        );
        assert_eq!(change(&result, &after.rows[0].key).outcome, "compared");
    }
}
