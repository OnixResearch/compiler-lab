//! Record native Lean declaration references without a second proof checker.

use super::{
    hash_file,
    repair_checker::{Artifact, Checker},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

pub(super) const EXTRACTOR: &str = include_str!("repair_support/Provenance.lean");
const EDGE_KIND: &str = "Expr.const_reference";
const OUTPUT: &str = "proof-provenance.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Status {
    Complete,
    Partial,
    Unavailable,
}

#[derive(Debug, Serialize)]
pub(super) struct Summary {
    pub status: Status,
    pub path: Option<PathBuf>,
    pub blake3: Option<String>,
    pub declarations: usize,
    pub type_edges: usize,
    pub body_edges: usize,
    pub detail: Option<String>,
}

impl Summary {
    pub fn unavailable(detail: String) -> Self {
        Self {
            status: Status::Unavailable,
            path: None,
            blake3: None,
            declarations: 0,
            type_edges: 0,
            body_edges: 0,
            detail: Some(detail),
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Native {
    schema: u32,
    edge_kind: String,
    roots: Vec<Root>,
    nodes: Vec<Node>,
    modules: Vec<Module>,
    missing: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Root {
    name: String,
    axioms: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Node {
    name: String,
    kind: String,
    module: Option<String>,
    body_available: bool,
    body_expected: bool,
    type_references: Vec<String>,
    body_references: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Module {
    name: String,
    path: Option<PathBuf>,
}

#[derive(Serialize)]
struct Scope {
    case: PathBuf,
    checker_blake3: String,
    candidate_blake3: String,
    manifest_blake3: String,
    extractor_blake3: String,
}

#[derive(Serialize)]
struct ModuleBinding {
    name: String,
    origin: &'static str,
    source: Option<Artifact>,
    compiled: Option<Artifact>,
    companions: Vec<Artifact>,
}

#[derive(Serialize)]
struct Record<'a> {
    schema: u32,
    edge_kind: &'static str,
    scope_blake3: String,
    scope: Scope,
    declaration_identity: &'static str,
    coverage: &'static str,
    status: Status,
    incomplete: BTreeSet<String>,
    obligations: &'a Value,
    native: Native,
    module_bindings: Vec<ModuleBinding>,
}

pub(super) fn capture(
    checker: &Checker,
    case: &Path,
    manifest: &Value,
    manifest_bytes: &[u8],
    roots: &BTreeSet<String>,
    modules: &BTreeSet<(String, PathBuf)>,
    axioms: &BTreeSet<String>,
) -> Result<Summary> {
    capture_record(
        &checker.root,
        &checker.evidence.closure_blake3,
        &checker.evidence.artifacts,
        case,
        manifest,
        manifest_bytes,
        roots,
        modules,
        axioms,
    )
}

#[allow(clippy::too_many_arguments)]
fn capture_record(
    checker_root: &Path,
    checker_blake3: &str,
    artifacts: &[Artifact],
    case: &Path,
    manifest: &Value,
    manifest_bytes: &[u8],
    roots: &BTreeSet<String>,
    modules: &BTreeSet<(String, PathBuf)>,
    axioms: &BTreeSet<String>,
) -> Result<Summary> {
    ensure!(
        serde_json::from_slice::<Value>(manifest_bytes)? == *manifest,
        "The manifest bytes differ from the obligation records"
    );
    let obligations = manifest
        .get("obligations")
        .context("The manifest has no obligations")?;
    let obligation_list = obligations
        .as_array()
        .context("The obligations are not an array")?;
    ensure!(!obligation_list.is_empty(), "The obligation list is empty");
    let manifest_roots = obligation_list
        .iter()
        .map(|obligation| {
            obligation
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .context("An obligation has no declaration name")
        })
        .collect::<Result<BTreeSet<_>>>()?;
    ensure!(
        &manifest_roots == roots,
        "The manifest roots differ from the audited roots"
    );
    let case = case
        .canonicalize()
        .with_context(|| format!("The provenance case is absent at {}", case.display()))?;
    let native: Native = serde_json::from_slice(
        &fs::read(case.join("proof-provenance-native.json"))
            .context("Read native proof provenance")?,
    )
    .context("Decode native proof provenance")?;
    let mut incomplete = validate(&native, roots, axioms)?;
    validate_root_ownership(&native, obligation_list, modules)?;
    ensure!(
        artifacts.windows(2).all(|pair| pair[0].path < pair[1].path),
        "The trusted artifact paths are not unique and sorted"
    );
    let module_bindings = bind_modules(
        checker_root,
        &case,
        modules,
        artifacts,
        &native,
        &mut incomplete,
    )?;
    let scope = Scope {
        candidate_blake3: hash_file(&case.join("candidate.rs"))?,
        manifest_blake3: digest(manifest_bytes),
        extractor_blake3: digest(EXTRACTOR.as_bytes()),
        checker_blake3: checker_blake3.to_owned(),
        case,
    };
    // A declaration key is the scope digest plus its Lean name, never the name alone.
    let mut identity = blake3::Hasher::new();
    serde_json::to_writer(&mut identity, &(&scope, &module_bindings))?;
    let scope_blake3 = identity.finalize().to_hex().to_string();
    let status = if incomplete.is_empty() {
        Status::Complete
    } else {
        Status::Partial
    };
    let declarations = native.nodes.len();
    let type_edges = native
        .nodes
        .iter()
        .map(|node| node.type_references.len())
        .sum();
    let body_edges = native
        .nodes
        .iter()
        .map(|node| node.body_references.len())
        .sum();
    let detail = if incomplete.is_empty() {
        None
    } else {
        Some(incomplete.iter().cloned().collect::<Vec<_>>().join("\n"))
    };
    let record = Record {
        schema: 1,
        edge_kind: EDGE_KIND,
        scope_blake3,
        scope,
        declaration_identity: "(scope_blake3, native.nodes[].name)",
        coverage: "Expr.const references in declaration types and available bodies. This graph does not establish premise necessity or all structural kernel dependencies.",
        status,
        incomplete,
        obligations,
        native,
        module_bindings,
    };
    let mut bytes = serde_json::to_vec_pretty(&record)?;
    bytes.push(b'\n');
    fs::write(record.scope.case.join(OUTPUT), &bytes).context("Write proof provenance")?;
    Ok(Summary {
        status,
        path: Some(PathBuf::from(OUTPUT)),
        blake3: Some(digest(&bytes)),
        declarations,
        type_edges,
        body_edges,
        detail,
    })
}

fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

// Lean private and auxiliary names do not use the generated theorem-name grammar.
fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && !name.chars().any(char::is_control),
        "A native declaration or module name is empty or contains control characters"
    );
    Ok(())
}

fn unique_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<BTreeSet<&'a str>> {
    let mut result = BTreeSet::new();
    for name in names {
        check_name(name)?;
        ensure!(result.insert(name), "A native name occurs twice: {name}");
    }
    Ok(result)
}

fn validate(
    native: &Native,
    roots: &BTreeSet<String>,
    axioms: &BTreeSet<String>,
) -> Result<BTreeSet<String>> {
    ensure!(
        native.schema == 1,
        "The native provenance schema is not supported"
    );
    ensure!(
        native.edge_kind == EDGE_KIND,
        "The native reference semantics differ"
    );
    ensure!(!roots.is_empty(), "The audited root set is empty");
    let native_roots = unique_names(native.roots.iter().map(|root| root.name.as_str()))?;
    ensure!(
        native_roots
            .iter()
            .copied()
            .eq(roots.iter().map(String::as_str)),
        "The native root set differs from the audited obligations"
    );
    let node_names = unique_names(native.nodes.iter().map(|node| node.name.as_str()))?;
    let module_names = unique_names(native.modules.iter().map(|module| module.name.as_str()))?;
    let nodes: BTreeMap<_, _> = native
        .nodes
        .iter()
        .map(|node| (node.name.as_str(), node))
        .collect();
    let mut incomplete = BTreeSet::new();
    let missing = unique_names(native.missing.iter().map(String::as_str))?;
    for item in missing {
        incomplete.insert(format!("Native evidence is absent: {item}"));
    }
    let mut native_axioms = BTreeSet::new();
    for root in &native.roots {
        for axiom in unique_names(root.axioms.iter().map(String::as_str))? {
            native_axioms.insert(axiom.to_owned());
            if !node_names.contains(axiom) {
                incomplete.insert(format!("An axiom declaration is absent: {axiom}"));
            } else {
                let node = nodes[axiom];
                ensure!(
                    node.kind == "axiom",
                    "A reported axiom is not an axiom: {axiom}"
                );
            }
        }
        match nodes.get(root.name.as_str()) {
            Some(node) if node.body_available && node.body_expected => {}
            _ => {
                incomplete.insert(format!("A root proof body is absent: {}", root.name));
            }
        }
    }
    ensure!(
        &native_axioms == axioms,
        "The native axiom union differs from the assumption audit"
    );
    for node in &native.nodes {
        ensure!(
            matches!(
                node.kind.as_str(),
                "axiom"
                    | "definition"
                    | "theorem"
                    | "opaque"
                    | "quotient"
                    | "inductive"
                    | "constructor"
                    | "recursor"
            ),
            "An unknown declaration kind occurs: {}",
            node.kind
        );
        if matches!(node.kind.as_str(), "definition" | "theorem" | "opaque") {
            ensure!(
                node.body_expected,
                "An expression declaration denies its expected body: {}",
                node.name
            );
        } else if node.kind != "axiom" {
            ensure!(
                !node.body_expected,
                "A structural declaration claims an expression body: {}",
                node.name
            );
        }
        ensure!(
            !node.body_available || node.body_expected,
            "An unexpected expression body occurs: {}",
            node.name
        );
        ensure!(
            node.body_available || node.body_references.is_empty(),
            "An absent body claims references: {}",
            node.name
        );
        if node.body_expected && !node.body_available {
            incomplete.insert(format!(
                "An expected declaration body is absent: {}",
                node.name
            ));
        }
        match &node.module {
            Some(module) => {
                check_name(module)?;
                if !module_names.contains(module.as_str()) {
                    incomplete.insert(format!("A declaration module record is absent: {module}"));
                }
            }
            None => {
                incomplete.insert(format!(
                    "A declaration module owner is absent: {}",
                    node.name
                ));
            }
        }
        for references in [&node.type_references, &node.body_references] {
            for reference in unique_names(references.iter().map(String::as_str))? {
                if !node_names.contains(reference) {
                    incomplete.insert(format!("A referenced declaration is absent: {reference}"));
                }
            }
        }
    }
    Ok(incomplete)
}

fn generated_relative(name: &str) -> Result<PathBuf> {
    check_name(name)?;
    let mut path = PathBuf::new();
    for component in name.split('.') {
        ensure!(
            !component.is_empty()
                && Path::new(component).components().count() == 1
                && matches!(
                    Path::new(component).components().next(),
                    Some(Component::Normal(_))
                )
                && !component.contains(['/', '\\']),
            "A generated module name is not a safe path: {name}"
        );
        path.push(component);
    }
    Ok(path.with_extension("olean"))
}

fn validate_root_ownership(
    native: &Native,
    obligations: &[Value],
    generated: &BTreeSet<(String, PathBuf)>,
) -> Result<()> {
    let mut sources = BTreeMap::new();
    for (module, source) in generated {
        let source = source.canonicalize()?;
        if let Some(previous) = sources.insert(source, module.as_str()) {
            ensure!(
                previous == module.as_str(),
                "A generated source has multiple module identities"
            );
        }
    }
    let nodes: BTreeMap<_, _> = native
        .nodes
        .iter()
        .map(|node| (node.name.as_str(), node))
        .collect();
    for obligation in obligations {
        let name = obligation["name"]
            .as_str()
            .context("An obligation has no declaration name")?;
        let source = Path::new(
            obligation["lean_file"]
                .as_str()
                .context("An obligation has no Lean source")?,
        )
        .canonicalize()?;
        let module = sources
            .get(&source)
            .context("An obligation source has no audited generated module")?;
        if let Some(owner) = nodes.get(name).and_then(|node| node.module.as_deref()) {
            ensure!(
                owner == *module,
                "A root declaration belongs to another module: {name}"
            );
        }
    }
    Ok(())
}

fn bind_modules(
    checker_root: &Path,
    case: &Path,
    generated: &BTreeSet<(String, PathBuf)>,
    artifacts: &[Artifact],
    native: &Native,
    incomplete: &mut BTreeSet<String>,
) -> Result<Vec<ModuleBinding>> {
    let native_modules: BTreeMap<_, _> = native
        .modules
        .iter()
        .map(|module| (module.name.as_str(), module))
        .collect();
    let mut bindings = BTreeMap::new();
    for (name, source) in generated {
        ensure!(
            !bindings.contains_key(name),
            "A generated module has multiple sources: {name}"
        );
        let source = source
            .canonicalize()
            .context("Resolve a generated module source")?;
        let relative_source = source
            .strip_prefix(case)
            .context("A generated source escaped its case")?;
        let relative = generated_relative(name)?;
        let expected = checker_root.join(".lake/build/lib/lean").join(&relative);
        // The lexical output must also be the actual file, not an alias to another module.
        ensure!(
            !fs::symlink_metadata(&expected)?.file_type().is_symlink(),
            "A generated compiled module is a symbolic link: {name}"
        );
        let actual = expected
            .canonicalize()
            .context("Resolve a generated compiled module")?;
        let build = checker_root.join(".lake/build/lib/lean").canonicalize()?;
        ensure!(
            actual == build.join(&relative),
            "A generated compiled module escaped its expected output: {name}"
        );
        if let Some(module) = native_modules.get(name.as_str()) {
            match &module.path {
                Some(path) if !path.is_absolute() => {
                    anyhow::bail!("A native generated module path is not absolute: {name}")
                }
                Some(path) => ensure!(
                    path.canonicalize()? == actual,
                    "A generated module resolved to another compiled artifact: {name}"
                ),
                None => {
                    incomplete.insert(format!("A native compiled module path is absent: {name}"));
                }
            }
        }
        let snapshot = PathBuf::from("proof-modules").join(&relative);
        let compiled = snapshot_file(&actual, case, &snapshot)?;
        let mut companions = Vec::new();
        for suffix in ["olean.private", "olean.server", "ilean", "ir"] {
            let companion = actual.with_extension(suffix);
            if companion.is_file() {
                companions.push(snapshot_file(
                    &companion,
                    case,
                    &snapshot.with_extension(suffix),
                )?);
            }
        }
        bindings.insert(
            name.clone(),
            ModuleBinding {
                name: name.clone(),
                origin: "generated",
                source: Some(Artifact {
                    path: relative_source.to_owned(),
                    blake3: hash_file(&source)?,
                }),
                compiled: Some(compiled),
                companions,
            },
        );
    }
    for module in &native.modules {
        if bindings.contains_key(&module.name) {
            continue;
        }
        let compiled = if let Some(path) = &module.path {
            ensure!(
                path.is_absolute(),
                "A native library module path is not absolute: {}",
                module.name
            );
            let path = path
                .canonicalize()
                .context("Resolve a native library compiled path")?;
            let index = artifacts
                .binary_search_by(|artifact| artifact.path.cmp(&path))
                .ok()
                .with_context(|| {
                    format!(
                        "A native library module is not a trusted artifact: {}",
                        path.display()
                    )
                })?;
            Some(artifacts[index].clone())
        } else {
            incomplete.insert(format!(
                "A native compiled module path is absent: {}",
                module.name
            ));
            None
        };
        bindings.insert(
            module.name.clone(),
            ModuleBinding {
                name: module.name.clone(),
                origin: "trusted-library",
                source: None,
                compiled,
                companions: Vec::new(),
            },
        );
    }
    Ok(bindings.into_values().collect())
}

fn snapshot_file(source: &Path, case: &Path, relative: &Path) -> Result<Artifact> {
    let destination = case.join(relative);
    fs::create_dir_all(destination.parent().context("A snapshot has no parent")?)?;
    ensure!(
        destination
            .parent()
            .context("A snapshot has no parent")?
            .canonicalize()?
            .starts_with(case),
        "A compiled snapshot escaped its case"
    );
    let mut input = fs::File::open(source).context("Read a generated compiled artifact")?;
    // Exclusive creation prevents a later case from replacing an earlier case snapshot.
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
        .with_context(|| {
            format!(
                "Create an immutable proof snapshot at {}",
                destination.display()
            )
        })?;
    let mut hash = blake3::Hasher::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        output.write_all(&buffer[..count])?;
        hash.update(&buffer[..count]);
    }
    output.sync_all()?;
    let mut permissions = output.metadata()?.permissions();
    permissions.set_readonly(true);
    output.set_permissions(permissions)?;
    Ok(Artifact {
        path: relative.to_owned(),
        blake3: hash.finalize().to_hex().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Fixture {
        _temporary: tempfile::TempDir,
        checker: PathBuf,
        case: PathBuf,
        manifest: Value,
        native: Value,
        artifacts: Vec<Artifact>,
        roots: BTreeSet<String>,
        modules: BTreeSet<(String, PathBuf)>,
        axioms: BTreeSet<String>,
    }

    impl Fixture {
        fn new() -> Self {
            let temporary = tempfile::tempdir().unwrap();
            let checker = temporary.path().join("checker");
            let case = temporary.path().join("case");
            let source = case.join("generated/Proof.lean");
            fs::create_dir_all(source.parent().unwrap()).unwrap();
            fs::write(&source, "theorem proof : True := True.intro\n").unwrap();
            fs::write(case.join("candidate.rs"), "fn candidate() {}\n").unwrap();
            let compiled = checker.join(".lake/build/lib/lean/generated/Proof.olean");
            fs::create_dir_all(compiled.parent().unwrap()).unwrap();
            fs::write(&compiled, b"case proof bytes").unwrap();
            fs::write(
                compiled.with_extension("olean.private"),
                b"private proof bytes",
            )
            .unwrap();
            let library = temporary.path().join("Library.olean");
            fs::write(&library, b"trusted library bytes").unwrap();
            let manifest = json!({"obligations": [{"name": "proof", "lean_file": source, "claim": "original claim", "binders": ["premise"]}]});
            let native = json!({
                "schema": 1, "edge_kind": EDGE_KIND,
                "roots": [{"name": "proof", "axioms": ["axiom"]}],
                "nodes": [
                    {"name": "axiom", "kind": "axiom", "module": "Library", "body_available": false, "body_expected": false, "type_references": [], "body_references": []},
                    {"name": "private._@.aux", "kind": "definition", "module": "generated.Proof", "body_available": true, "body_expected": true, "type_references": [], "body_references": ["axiom"]},
                    {"name": "proof", "kind": "theorem", "module": "generated.Proof", "body_available": true, "body_expected": true, "type_references": ["axiom"], "body_references": ["private._@.aux"]}
                ],
                "modules": [{"name": "Library", "path": library}, {"name": "generated.Proof", "path": compiled}],
                "missing": []
            });
            let artifacts = vec![Artifact {
                path: library.canonicalize().unwrap(),
                blake3: hash_file(&library).unwrap(),
            }];
            Self {
                _temporary: temporary,
                checker,
                case,
                manifest,
                native,
                artifacts,
                roots: BTreeSet::from(["proof".to_owned()]),
                modules: BTreeSet::from([("generated.Proof".to_owned(), source)]),
                axioms: BTreeSet::from(["axiom".to_owned()]),
            }
        }

        fn capture(&self) -> Result<Summary> {
            fs::write(
                self.case.join("proof-provenance-native.json"),
                serde_json::to_vec(&self.native)?,
            )?;
            capture_record(
                &self.checker,
                "checker-closure",
                &self.artifacts,
                &self.case,
                &self.manifest,
                &serde_json::to_vec(&self.manifest)?,
                &self.roots,
                &self.modules,
                &self.axioms,
            )
        }

        fn graph(&self) -> Value {
            serde_json::from_slice(&fs::read(self.case.join(OUTPUT)).unwrap()).unwrap()
        }
    }

    #[test]
    fn compiled_snapshots_survive_shared_cache_replacement() {
        let fixture = Fixture::new();
        let summary = fixture.capture().unwrap();
        assert_eq!(summary.status, Status::Complete);
        let bytes = fs::read(fixture.case.join(OUTPUT)).unwrap();
        assert_eq!(summary.blake3.as_deref(), Some(digest(&bytes).as_str()));
        let graph = fixture.graph();
        let generated = &graph["module_bindings"][1];
        let snapshot = fixture
            .case
            .join(generated["compiled"]["path"].as_str().unwrap());
        assert_eq!(
            hash_file(&snapshot).unwrap(),
            generated["compiled"]["blake3"]
        );
        let companion = &generated["companions"][0];
        let companion = fixture.case.join(companion["path"].as_str().unwrap());
        assert_eq!(fs::read(companion).unwrap(), b"private proof bytes");
        fs::write(
            fixture.native["modules"][1]["path"].as_str().unwrap(),
            b"later case bytes",
        )
        .unwrap();
        assert_eq!(fs::read(snapshot).unwrap(), b"case proof bytes");
    }

    #[test]
    fn absent_reference_and_native_missing_report_prevent_complete_status() {
        let mut fixture = Fixture::new();
        fixture.native["nodes"][2]["body_references"] = json!(["absent"]);
        fixture.native["missing"] = json!(["declaration:absent"]);
        let summary = fixture.capture().unwrap();
        assert_eq!(summary.status, Status::Partial);
        assert!(summary.detail.unwrap().contains("absent"));
        assert_eq!(fixture.graph()["status"], "partial");
    }

    #[test]
    fn absent_root_body_and_library_binding_remain_explicit() {
        let mut fixture = Fixture::new();
        fixture.native["nodes"][2]["body_available"] = json!(false);
        fixture.native["nodes"][2]["body_references"] = json!([]);
        fixture.native["modules"][0]["path"] = Value::Null;
        let summary = fixture.capture().unwrap();
        assert_eq!(summary.status, Status::Partial);
        let detail = summary.detail.unwrap();
        assert!(detail.contains("root proof body"));
        assert!(detail.contains("compiled module path"));
        assert_eq!(
            fixture.graph()["module_bindings"][0]["compiled"],
            Value::Null
        );
    }

    #[test]
    fn missing_root_node_or_module_owner_cannot_produce_complete_status() {
        let mut fixture = Fixture::new();
        fixture.native["nodes"].as_array_mut().unwrap().remove(2);
        assert_eq!(fixture.capture().unwrap().status, Status::Partial);
        let mut fixture = Fixture::new();
        fixture.native["nodes"][2]["module"] = Value::Null;
        assert_eq!(fixture.capture().unwrap().status, Status::Partial);
    }

    #[test]
    fn inconsistent_roots_axioms_duplicates_and_body_flags_are_rejected() {
        for change in 0..5 {
            let mut fixture = Fixture::new();
            match change {
                0 => fixture.native["roots"][0]["name"] = json!("another"),
                1 => fixture.native["roots"][0]["axioms"] = json!([]),
                2 => {
                    let duplicate = fixture.native["nodes"][0].clone();
                    fixture.native["nodes"]
                        .as_array_mut()
                        .unwrap()
                        .push(duplicate);
                }
                3 => fixture.native["nodes"][2]["body_available"] = json!(false),
                _ => fixture.native["nodes"][2]["body_expected"] = json!(false),
            }
            assert!(fixture.capture().is_err(), "inconsistent record {change}");
        }
    }

    #[test]
    fn wrong_generated_or_untrusted_library_artifacts_are_rejected() {
        let mut fixture = Fixture::new();
        fixture.native["modules"][1]["path"] = fixture.native["modules"][0]["path"].clone();
        assert!(fixture.capture().is_err());
        let mut fixture = Fixture::new();
        fixture.artifacts.clear();
        assert!(fixture.capture().is_err());
    }

    #[test]
    fn identical_declaration_names_in_different_cases_have_distinct_scope_keys() {
        let first = Fixture::new();
        let second = Fixture::new();
        first.capture().unwrap();
        second.capture().unwrap();
        assert_eq!(
            first.graph()["native"]["roots"],
            second.graph()["native"]["roots"]
        );
        assert_ne!(
            first.graph()["scope_blake3"],
            second.graph()["scope_blake3"]
        );
    }

    #[test]
    fn absent_graph_fields_and_wrong_root_module_are_rejected() {
        for field in ["roots", "nodes", "modules", "missing"] {
            let mut fixture = Fixture::new();
            fixture.native.as_object_mut().unwrap().remove(field);
            assert!(fixture.capture().is_err(), "absent field {field}");
        }
        let mut fixture = Fixture::new();
        fixture.native["nodes"][2]["module"] = json!("Library");
        assert!(fixture.capture().is_err());
    }

    #[test]
    fn unavailable_auxiliary_body_and_absent_module_record_are_partial() {
        let mut fixture = Fixture::new();
        fixture.native["nodes"][1]["body_available"] = json!(false);
        fixture.native["nodes"][1]["body_references"] = json!([]);
        fixture.native["modules"].as_array_mut().unwrap().remove(0);
        let summary = fixture.capture().unwrap();
        assert_eq!(summary.status, Status::Partial);
        let detail = summary.detail.unwrap();
        assert!(detail.contains("private._@.aux"));
        assert!(detail.contains("module record is absent: Library"));
    }

    #[test]
    fn a_case_snapshot_cannot_be_replaced_by_another_capture() {
        let fixture = Fixture::new();
        fixture.capture().unwrap();
        let first = fs::read(fixture.case.join(OUTPUT)).unwrap();
        fs::write(
            fixture.native["modules"][1]["path"].as_str().unwrap(),
            b"new compiled bytes",
        )
        .unwrap();
        assert!(fixture.capture().is_err());
        assert_eq!(fs::read(fixture.case.join(OUTPUT)).unwrap(), first);
        assert_eq!(
            fs::read(fixture.case.join("proof-modules/generated/Proof.olean")).unwrap(),
            b"case proof bytes"
        );
    }

    #[test]
    fn absent_native_output_is_unavailable_not_an_empty_complete_graph() {
        let fixture = Fixture::new();
        let result = capture_record(
            &fixture.checker,
            "checker-closure",
            &fixture.artifacts,
            &fixture.case,
            &fixture.manifest,
            &serde_json::to_vec(&fixture.manifest).unwrap(),
            &fixture.roots,
            &fixture.modules,
            &fixture.axioms,
        );
        let summary = Summary::unavailable(result.unwrap_err().to_string());
        let summary = serde_json::to_value(summary).unwrap();
        assert_eq!(summary["status"], "unavailable");
        assert_eq!(summary["path"], Value::Null);
        assert_eq!(summary["blake3"], Value::Null);
    }
}
