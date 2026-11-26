use super::super::{Session, hash_file, safe_relative};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

const CHECKSUM_15: &str = "4a5f13b858c8d314ee3e8f639011f7ccefe71f97f96e50151fb991f267928e2c";
const CHECKSUM_14: &str = "d75a2a4b1b190afb6f5425f10f6a8f959d2ea0b9c2b1d79553551850539e4674";

#[derive(Debug, Clone)]
pub struct Revision {
    pub name: &'static str,
    pub value: u32,
    pub feature: bool,
    pub control: Option<&'static str>,
}

impl Revision {
    pub fn expected(&self) -> super::super::revisions::Expected {
        super::super::revisions::Expected {
            stdout: format!("{}\n", self.value),
            stderr: String::new(),
            exit_code: 0,
        }
    }
}

pub fn preserve_revision(session: &Session, root: &Path, revision: &Revision) -> Result<()> {
    let mut sources = std::collections::BTreeMap::new();
    for path in [
        "answer/src/lib.rs",
        "consumer/src/main.rs",
        "consumer/src/output.rs",
        "consumer/build.rs",
    ] {
        sources.insert(path.into(), fs::read_to_string(root.join(path))?);
    }
    session.write(
        &format!("revisions/{}.json", revision.name),
        &super::super::revisions::Revision {
            name: revision.name.into(),
            sources,
            expected: revision.expected(),
        },
    )
}

pub fn revisions() -> Vec<Revision> {
    vec![
        Revision {
            name: "cold",
            value: 42,
            feature: false,
            control: None,
        },
        Revision {
            name: "warm",
            value: 42,
            feature: false,
            control: None,
        },
        Revision {
            name: "application-edit",
            value: 43,
            feature: false,
            control: None,
        },
        Revision {
            name: "dependency-edit",
            value: 44,
            feature: false,
            control: None,
        },
        Revision {
            name: "lock-change",
            value: 44,
            feature: false,
            control: None,
        },
        Revision {
            name: "feature-selection",
            value: 144,
            feature: true,
            control: None,
        },
        Revision {
            name: "compile-failure",
            value: 0,
            feature: false,
            control: Some("compile-failure"),
        },
        Revision {
            name: "invalid-dependency",
            value: 0,
            feature: false,
            control: Some("invalid-dependency"),
        },
        Revision {
            name: "stale-generation",
            value: 44,
            feature: false,
            control: Some("stale-generation"),
        },
        Revision {
            name: "timeout",
            value: 44,
            feature: false,
            control: Some("timeout"),
        },
    ]
}

fn put(root: &Path, relative: &str, data: impl AsRef<[u8]>) -> Result<()> {
    safe_relative(Path::new(relative))?;
    let path = root.join(relative);
    fs::create_dir_all(path.parent().context("The source path has no parent")?)?;
    fs::write(path, data)?;
    Ok(())
}

pub fn materialize(root: &Path, revision: &Revision) -> Result<()> {
    fs::create_dir_all(root)?;
    put(
        root,
        "Cargo.toml",
        include_bytes!("../corpus_fixtures/workspace/Cargo.toml"),
    )?;
    put(
        root,
        "answer/Cargo.toml",
        include_bytes!("../corpus_fixtures/workspace/answer/Cargo.toml"),
    )?;
    let dependency = !matches!(revision.name, "cold" | "warm" | "application-edit");
    let library = include_str!("../corpus_fixtures/workspace/answer/src/lib.rs");
    put(
        root,
        "answer/src/lib.rs",
        if dependency {
            library
                .replace("6 * 7", "43")
                .replace("(), 42", "(), 43")
                .replace("! 42", "! 43")
        } else {
            library.to_owned()
        },
    )?;
    let old_lock = revision.control != Some("stale-generation")
        && (revision.name == "lock-change" || revision.feature || revision.control.is_some());
    let version = if old_lock { "1.0.14" } else { "1.0.15" };
    let checksum = if old_lock { CHECKSUM_14 } else { CHECKSUM_15 };
    let manifest = include_str!("../corpus_fixtures/workspace/consumer/Cargo.toml");
    put(
        root,
        "consumer/Cargo.toml",
        format!("{manifest}\nitoa = \"={version}\"\n\n[features]\nextra = []\n"),
    )?;
    let app_edit = !matches!(revision.name, "cold" | "warm");
    let app = format!(
        r#"mod output;
fn value() -> u32 {{
    corpus_answer::answer() + {} + if cfg!(feature = "extra") {{ 100 }} else {{ 0 }}
        + env!("LAB_BUILD_VALUE").parse::<u32>().unwrap()
}}
fn main() {{
    let mut buffer = itoa::Buffer::new();
    crate::output::line(format_args!("{{}}", buffer.format(value())));
}}
#[cfg(test)]
mod tests {{
    #[test]
    fn feature_and_build_script_value() {{
        assert_eq!(super::value(), {} + if cfg!(feature = "extra") {{ 100 }} else {{ 0 }});
    }}
}}
"#,
        u32::from(app_edit),
        if dependency {
            44
        } else if app_edit {
            43
        } else {
            42
        }
    );
    put(root, "consumer/src/main.rs", app)?;
    put(
        root,
        "consumer/src/output.rs",
        "pub fn line(args: core::fmt::Arguments<'_>) {\n    println!(\"{}\", args);\n}\n",
    )?;
    let script = if revision.control == Some("timeout") {
        "fn main() { std::fs::write(\"timeout-control-entered\", \"compiler-lab:timeout-control-entered\").unwrap(); eprintln!(\"compiler-lab:timeout-control-entered\"); std::thread::sleep(std::time::Duration::from_secs(3600)); println!(\"cargo:rustc-env=LAB_BUILD_VALUE=0\"); }\n"
    } else {
        "fn main() { println!(\"cargo:rerun-if-changed=build.rs\"); println!(\"cargo:rustc-env=LAB_BUILD_VALUE=0\"); }\n"
    };
    put(root, "consumer/build.rs", script)?;
    if revision.control == Some("compile-failure") {
        put(
            root,
            "consumer/src/main.rs",
            "compile_error!(\"compiler-lab controlled compilation failure\");\nfn main() {}\n",
        )?;
    }
    let checksum = if revision.control == Some("invalid-dependency") {
        "0000000000000000000000000000000000000000000000000000000000000000"
    } else {
        checksum
    };
    put(
        root,
        "Cargo.lock",
        format!(
            r#"version = 4

[[package]]
name = "corpus-answer"
version = "0.1.0"

[[package]]
name = "corpus-consumer"
version = "0.1.0"
dependencies = ["corpus-answer", "itoa"]

[[package]]
name = "itoa"
version = "{version}"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{checksum}"
"#
        ),
    )?;
    Ok(())
}

#[derive(Serialize)]
struct FileIdentity {
    path: PathBuf,
    blake3: String,
    bytes: u64,
    executable: bool,
}

pub fn preserve_identity(session: &Session, root: &Path, label: &str) -> Result<()> {
    let mut files = Vec::new();
    identities(root, root, &mut files)?;
    session.write(&format!("sources/{label}.json"), &files)
}

pub fn tree_identity(root: &Path) -> Result<String> {
    let mut files = Vec::new();
    identities(root, root, &mut files)?;
    Ok(blake3::hash(&serde_json::to_vec(&files)?)
        .to_hex()
        .to_string())
}

pub fn tree_identity_excluding(root: &Path, excluded: &[&Path]) -> Result<String> {
    let mut files = Vec::new();
    identities(root, root, &mut files)?;
    files.retain(|file| !excluded.iter().any(|path| file.path.starts_with(path)));
    Ok(blake3::hash(&serde_json::to_vec(&files)?)
        .to_hex()
        .to_string())
}

fn identities(root: &Path, directory: &Path, output: &mut Vec<FileIdentity>) -> Result<()> {
    let mut entries = fs::read_dir(directory)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let kind = entry.file_type()?;
        ensure!(
            !kind.is_symlink(),
            "Source links are not supported. Replace the link at {} with the file",
            entry.path().display()
        );
        if kind.is_dir() {
            identities(root, &entry.path(), output)?;
        } else if kind.is_file() {
            let metadata = entry.metadata()?;
            #[cfg(unix)]
            let executable = {
                use std::os::unix::fs::PermissionsExt;
                metadata.permissions().mode() & 0o111 != 0
            };
            #[cfg(not(unix))]
            let executable = false;
            output.push(FileIdentity {
                path: entry.path().strip_prefix(root)?.to_owned(),
                blake3: hash_file(&entry.path())?,
                bytes: metadata.len(),
                executable,
            });
        }
    }
    Ok(())
}

pub fn copy_source(source: &Path, destination: &Path, excluded: &[&Path]) -> Result<()> {
    ensure!(source != destination, "Source and destination must differ");
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        if [".git", "target", ".tools", ".devenv", "runs", "result"]
            .iter()
            .any(|name| entry.file_name() == *name)
            || excluded
                .iter()
                .any(|excluded| entry.path().as_path() == *excluded)
            || destination.starts_with(entry.path())
        {
            continue;
        }
        let kind = entry.file_type()?;
        ensure!(
            !kind.is_symlink(),
            "Source links are not supported: {}",
            entry.path().display()
        );
        let target = destination.join(entry.file_name());
        if kind.is_dir() {
            copy_source(&entry.path(), &target, excluded)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_revisions_change_the_expected_product() {
        let revisions = revisions();
        assert_eq!(revisions[0].value, 42);
        assert_eq!(revisions[2].value, 43);
        assert_eq!(revisions[3].value, 44);
        assert!(
            revisions
                .iter()
                .any(|revision| revision.feature && revision.value == 144)
        );
    }

    #[test]
    fn application_and_dependency_snapshots_differ() {
        let temp = tempfile::tempdir().unwrap();
        materialize(temp.path(), &revisions()[0]).unwrap();
        let base = fs::read(temp.path().join("answer/src/lib.rs")).unwrap();
        materialize(temp.path(), &revisions()[2]).unwrap();
        assert_eq!(
            base,
            fs::read(temp.path().join("answer/src/lib.rs")).unwrap()
        );
        materialize(temp.path(), &revisions()[3]).unwrap();
        assert_ne!(
            base,
            fs::read(temp.path().join("answer/src/lib.rs")).unwrap()
        );
    }

    #[test]
    fn stale_generation_changes_the_dependency_graph() {
        let temp = tempfile::tempdir().unwrap();
        materialize(temp.path(), &revisions()[5]).unwrap();
        let prior = fs::read(temp.path().join("Cargo.lock")).unwrap();
        materialize(temp.path(), &revisions()[8]).unwrap();
        let stale = fs::read(temp.path().join("Cargo.lock")).unwrap();
        assert_ne!(prior, stale);
        assert!(String::from_utf8(stale).unwrap().contains("1.0.15"));
    }

    #[test]
    fn controls_change_real_inputs() {
        let temp = tempfile::tempdir().unwrap();
        materialize(temp.path(), &revisions()[6]).unwrap();
        assert!(
            fs::read_to_string(temp.path().join("consumer/src/main.rs"))
                .unwrap()
                .contains("compile_error!")
        );
        materialize(temp.path(), &revisions()[7]).unwrap();
        assert!(
            fs::read_to_string(temp.path().join("Cargo.lock"))
                .unwrap()
                .contains(&"0".repeat(64))
        );
        materialize(temp.path(), &revisions()[9]).unwrap();
        assert!(
            fs::read_to_string(temp.path().join("consumer/build.rs"))
                .unwrap()
                .contains("from_secs(3600)")
        );
    }

    #[test]
    fn custom_setup_root_is_not_copied_into_sources() {
        let temporary = tempfile::tempdir().unwrap();
        let source = temporary.path().join("source");
        let setup = source.join("custom-build-tools");
        let destination = temporary.path().join("snapshot");
        fs::create_dir_all(&setup).unwrap();
        fs::write(source.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::write(setup.join("private-state"), "not source").unwrap();
        copy_source(&source, &destination, &[setup.as_path()]).unwrap();
        assert!(destination.join("Cargo.toml").is_file());
        assert!(!destination.join("custom-build-tools").exists());
    }
}
