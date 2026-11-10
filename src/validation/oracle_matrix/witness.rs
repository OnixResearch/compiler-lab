use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Witness {
    pub identity: String,
    pub function: String,
    pub mutant: u32,
    pub attempt: u64,
    pub event: String,
    pub property: Option<usize>,
    pub input_debug: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Property {
    pub index: usize,
    pub expression: String,
    pub evaluation_witness: Option<Witness>,
    pub failure_witness: Option<Witness>,
    pub engagement: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Runtime {
    pub outcome: String,
    pub contract_blake3: String,
    /// Extraction identity that supplied `contract_blake3`.
    #[serde(default = "legacy_contract_extraction")]
    pub contract_extraction: String,
    pub properties: Vec<Property>,
    pub distinguishing_input: Option<Witness>,
    pub missing_evidence: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Artifact {
    pub schema: u32,
    pub identity: String,
    pub payload: Payload,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Payload {
    pub spec_project: PathBuf,
    pub source: PathBuf,
    pub runtime_project: PathBuf,
    pub source_files: BTreeMap<PathBuf, String>,
    pub runner_files: BTreeMap<PathBuf, String>,
    pub runner_executables: Vec<PathBuf>,
    pub cargo: PathBuf,
    pub cargo_blake3: String,
    pub cargo_version: String,
    pub rustc_version: String,
    pub expansion_blake3: String,
    pub reproduction: String,
    pub runs: Vec<Run>,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Run {
    pub function: String,
    pub mutant: u32,
    pub evidence: Runtime,
}

pub(super) fn digest(value: &impl Serialize) -> Result<String> {
    Ok(blake3::hash(&serde_json::to_vec(value)?)
        .to_hex()
        .to_string())
}

pub(super) fn file_digest(path: &Path) -> Result<String> {
    crate::validation::hash_file(path)
}

fn legacy_contract_extraction() -> String {
    super::LEGACY_CONTRACT_EXTRACTION.to_owned()
}

impl Artifact {
    pub fn new(payload: Payload) -> Result<Self> {
        Ok(Self {
            schema: 1,
            identity: digest(&payload)?,
            payload,
        })
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema == 1, "The replay schema is unsupported");
        ensure!(
            digest(&self.payload)? == self.identity,
            "The replay artifact identity differs"
        );
        ensure!(
            project_files(&self.payload.spec_project, &self.payload.source)?
                == self.payload.source_files,
            "The project source identity differs"
        );
        for (path, expected) in &self.payload.runner_files {
            ensure!(
                file_digest(path)? == *expected,
                "The replay file identity differs: {}",
                path.display()
            );
        }
        ensure!(
            file_digest(&self.payload.cargo)? == self.payload.cargo_blake3,
            "The Cargo binary identity differs"
        );
        for run in &self.payload.runs {
            ensure!(
                run.evidence.contract_extraction == super::CONTRACT_EXTRACTION
                    || run.evidence.contract_extraction == super::LEGACY_CONTRACT_EXTRACTION,
                "The contract extraction identity is unsupported"
            );
            for witness in run.evidence.witnesses() {
                witness.validate()?;
            }
        }
        Ok(())
    }
}

impl Witness {
    pub fn new(
        function: String,
        mutant: u32,
        attempt: u64,
        event: String,
        property: Option<usize>,
        input_debug: String,
    ) -> Result<Self> {
        let mut witness = Self {
            identity: String::new(),
            function,
            mutant,
            attempt,
            event,
            property,
            input_debug,
        };
        witness.identity = witness.content_identity()?;
        Ok(witness)
    }

    fn content_identity(&self) -> Result<String> {
        digest(&(
            &self.function,
            self.mutant,
            self.attempt,
            &self.event,
            self.property,
            &self.input_debug,
        ))
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.content_identity()? == self.identity,
            "The witness identity differs"
        );
        Ok(())
    }
}

impl Runtime {
    pub fn witnesses(&self) -> impl Iterator<Item = &Witness> {
        self.distinguishing_input
            .iter()
            .chain(self.properties.iter().flat_map(|property| {
                property
                    .evaluation_witness
                    .iter()
                    .chain(property.failure_witness.iter())
            }))
    }
}

pub(super) fn project_files(project: &Path, source: &Path) -> Result<BTreeMap<PathBuf, String>> {
    let mut files = BTreeMap::new();
    let mut visited = BTreeSet::new();
    manifest_files(&project.join("Cargo.toml"), &mut files, &mut visited)?;
    add_file(&project.join(source), &mut files)?;
    for name in [
        "Cargo.lock",
        "rust-toolchain",
        "rust-toolchain.toml",
        ".cargo/config",
        ".cargo/config.toml",
    ] {
        let path = project.join(name);
        if path.is_file() {
            add_file(&path, &mut files)?;
        }
    }
    Ok(files)
}

fn manifest_files(
    manifest: &Path,
    files: &mut BTreeMap<PathBuf, String>,
    visited: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let manifest = manifest.canonicalize()?;
    if !visited.insert(manifest.clone()) {
        return Ok(());
    }
    add_file(&manifest, files)?;
    let root = manifest.parent().context("The manifest has no parent")?;
    if root.join("src").is_dir() {
        source_tree(&root.join("src"), files)?;
    }
    if root.join("build.rs").is_file() {
        add_file(&root.join("build.rs"), files)?;
    }
    let value: toml::Value = toml::from_str(&fs::read_to_string(&manifest)?)?;
    for path in [
        value
            .get("lib")
            .and_then(|library| library.get("path"))
            .and_then(toml::Value::as_str),
        value
            .get("package")
            .and_then(|package| package.get("build"))
            .and_then(toml::Value::as_str),
    ]
    .into_iter()
    .flatten()
    {
        if root.join(path).is_file() {
            add_file(&root.join(path), files)?;
        }
    }
    path_manifests(&value, root, files, visited)?;
    for ancestor in root.ancestors().skip(1) {
        let ancestor_manifest = ancestor.join("Cargo.toml");
        if ancestor_manifest.is_file() {
            let value: toml::Value = toml::from_str(&fs::read_to_string(&ancestor_manifest)?)?;
            if value.get("workspace").is_some() {
                add_file(&ancestor_manifest, files)?;
                if ancestor.join("Cargo.lock").is_file() {
                    add_file(&ancestor.join("Cargo.lock"), files)?;
                }
                if let Some(dependencies) = value
                    .get("workspace")
                    .and_then(|value| value.get("dependencies"))
                {
                    path_manifests(dependencies, ancestor, files, visited)?;
                }
                break;
            }
        }
    }
    Ok(())
}

fn path_manifests(
    value: &toml::Value,
    root: &Path,
    files: &mut BTreeMap<PathBuf, String>,
    visited: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    match value {
        toml::Value::Table(table) => {
            if let Some(path) = table.get("path").and_then(toml::Value::as_str) {
                let manifest = root.join(path).join("Cargo.toml");
                if manifest.is_file() {
                    manifest_files(&manifest, files, visited)?;
                }
            }
            for child in table.values() {
                path_manifests(child, root, files, visited)?;
            }
        }
        toml::Value::Array(array) => {
            for child in array {
                path_manifests(child, root, files, visited)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn source_tree(root: &Path, files: &mut BTreeMap<PathBuf, String>) -> Result<()> {
    let mut paths = fs::read_dir(root)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.sort();
    for path in paths {
        let metadata = fs::symlink_metadata(&path)?;
        ensure!(
            !metadata.file_type().is_symlink(),
            "Replay source trees must not contain symbolic links: {}",
            path.display()
        );
        if metadata.is_dir() {
            source_tree(&path, files)?;
        } else if metadata.is_file() {
            add_file(&path, files)?;
        }
    }
    Ok(())
}

pub(super) fn add_file(path: &Path, files: &mut BTreeMap<PathBuf, String>) -> Result<()> {
    let path = path.canonicalize()?;
    files.insert(path.clone(), file_digest(&path)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn witness_identity_rejects_changed_input_and_property() {
        let mut witness = Witness::new(
            "probe".into(),
            2,
            3,
            "reached".into(),
            Some(0),
            "(7,)".into(),
        )
        .unwrap();
        witness.validate().unwrap();
        witness.input_debug = "(8,)".into();
        assert!(witness.validate().is_err());
        witness.input_debug = "(7,)".into();
        witness.property = Some(1);
        assert!(witness.validate().is_err());
    }

    #[test]
    fn replay_identity_rejects_changed_source_runner_and_witness() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("Cargo.toml"),
            "[package]\nname='probe'\nversion='0.1.0'\n",
        )
        .unwrap();
        let source = root.path().join("src/lib.rs");
        fs::write(&source, "pub fn probe() {}\n").unwrap();
        let runner = root.path().join("runner");
        fs::write(&runner, "runner").unwrap();
        let cargo = root.path().join("cargo");
        fs::write(&cargo, "cargo").unwrap();
        let files = project_files(root.path(), Path::new("src/lib.rs")).unwrap();
        let mut runner_files = BTreeMap::new();
        add_file(&runner, &mut runner_files).unwrap();
        let witness =
            Witness::new("probe".into(), 0, 1, "input".into(), None, "(7,)".into()).unwrap();
        let mut artifact = Artifact::new(Payload {
            spec_project: root.path().to_owned(),
            source: "src/lib.rs".into(),
            runtime_project: root.path().to_owned(),
            source_files: files,
            runner_files,
            runner_executables: vec![],
            cargo_blake3: file_digest(&cargo).unwrap(),
            cargo,
            cargo_version: "test".into(),
            rustc_version: "test".into(),
            expansion_blake3: "test".into(),
            reproduction: "test".into(),
            runs: vec![Run {
                function: "probe".into(),
                mutant: 0,
                evidence: Runtime {
                    outcome: "killed".into(),
                    contract_blake3: "test".into(),
                    contract_extraction: super::super::CONTRACT_EXTRACTION.to_owned(),
                    properties: vec![],
                    distinguishing_input: Some(witness),
                    missing_evidence: vec![],
                },
            }],
        })
        .unwrap();
        artifact.validate().unwrap();
        fs::write(&source, "pub fn probe() { panic!() }\n").unwrap();
        assert!(artifact.validate().is_err());
        fs::write(&source, "pub fn probe() {}\n").unwrap();
        fs::write(&runner, "changed runner").unwrap();
        assert!(artifact.validate().is_err());
        fs::write(&runner, "runner").unwrap();
        artifact.payload.runs[0]
            .evidence
            .distinguishing_input
            .as_mut()
            .unwrap()
            .input_debug = "(8,)".into();
        assert!(artifact.validate().is_err());
        artifact.identity = digest(&artifact.payload).unwrap();
        assert!(artifact.validate().is_err());
    }
}
