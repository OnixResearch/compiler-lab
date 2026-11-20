//! Bind repair candidates to caller-owned contracts and harnesses.

use anyhow::{Context, Result, bail, ensure};
use quote::{ToTokens, quote};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use verus_syn::visit_mut::{self, VisitMut};
use verus_syn::{Attribute, FnMode, Item};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    tasks: BTreeMap<String, Input>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    source: PathBuf,
    harness: Option<PathBuf>,
    #[serde(default)]
    postcondition_style: PostconditionStyle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum PostconditionStyle {
    #[default]
    Native,
    Legacy,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Original {
    pub task: String,
    pub source: PathBuf,
    pub source_blake3: String,
    pub contract_blake3: String,
    pub harness: Option<PathBuf>,
    pub harness_blake3: Option<String>,
    pub postcondition_style: PostconditionStyle,
    #[serde(skip)]
    snapshot: Snapshot,
}

#[derive(Debug, Serialize)]
pub(super) struct Originals {
    pub manifest_blake3: String,
    pub tasks: BTreeMap<String, Original>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ContractEvidence {
    pub original_source_blake3: String,
    pub candidate_source_blake3: String,
    pub contract_blake3: String,
    pub harness_blake3: Option<String>,
    pub implementation_repair: bool,
    pub postcondition_style: PostconditionStyle,
}

#[derive(Debug, Clone, Serialize)]
struct Function {
    contract: String,
    specification: Option<String>,
    proof: bool,
    assertions: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct Snapshot {
    context: Vec<String>,
    functions: BTreeMap<String, Function>,
}

impl Originals {
    pub fn load(manifest: &Path, destination: &Path) -> Result<Self> {
        let bytes = fs::read(manifest).with_context(|| {
            format!(
                "Cannot read the original-obligation manifest at {}",
                manifest.display()
            )
        })?;
        let input: Manifest =
            serde_json::from_slice(&bytes).context("Decode original obligations")?;
        ensure!(
            input.schema == 1,
            "The original-obligation schema is {}, not 1",
            input.schema
        );
        ensure!(
            !input.tasks.is_empty(),
            "The original-obligation manifest has no tasks"
        );
        let base = manifest.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(destination)?;
        let mut tasks = BTreeMap::new();
        for (index, (task, input)) in input.tasks.into_iter().enumerate() {
            ensure!(!task.is_empty(), "An original task has an empty name");
            let source = resolve(base, &input.source);
            let source_bytes = fs::read(&source)
                .with_context(|| format!("Read original source {}", source.display()))?;
            let text =
                std::str::from_utf8(&source_bytes).context("The original source is not UTF-8")?;
            let contract = snapshot(text).with_context(|| format!("Parse original task {task}"))?;
            let source_copy = destination.join(format!("{index:04}-original.rs"));
            fs::write(&source_copy, &source_bytes)?;
            let (harness, harness_blake3) = match input.harness {
                Some(path) => {
                    let path = resolve(base, &path);
                    let bytes = fs::read(&path)
                        .with_context(|| format!("Read harness {}", path.display()))?;
                    let text = std::str::from_utf8(&bytes).context("The harness is not UTF-8")?;
                    snapshot(text).context("Parse the frozen harness")?;
                    let copy = destination.join(format!("{index:04}-harness.rs"));
                    fs::write(&copy, &bytes)?;
                    (Some(copy), Some(digest(&bytes)))
                }
                None => (None, None),
            };
            tasks.insert(
                task.clone(),
                Original {
                    task,
                    source: source_copy,
                    source_blake3: digest(&source_bytes),
                    contract_blake3: digest(&serde_json::to_vec(&(
                        input.postcondition_style,
                        &contract,
                    ))?),
                    harness,
                    harness_blake3,
                    postcondition_style: input.postcondition_style,
                    snapshot: contract,
                },
            );
        }
        Ok(Self {
            manifest_blake3: digest(&bytes),
            tasks,
        })
    }
}

impl Original {
    pub fn compare(
        &self,
        candidate: &[u8],
        implementation_repair: bool,
    ) -> Result<ContractEvidence> {
        self.check_frozen()?;
        let text = std::str::from_utf8(candidate).context("The candidate is not UTF-8")?;
        let candidate_snapshot = snapshot(text).context("Parse the candidate contract")?;
        compare_snapshots(&self.snapshot, &candidate_snapshot)?;
        Ok(ContractEvidence {
            original_source_blake3: self.source_blake3.clone(),
            candidate_source_blake3: digest(candidate),
            contract_blake3: self.contract_blake3.clone(),
            harness_blake3: self.harness_blake3.clone(),
            implementation_repair,
            postcondition_style: self.postcondition_style,
        })
    }

    pub fn checked_source(&self, candidate: &[u8]) -> Result<Vec<u8>> {
        self.check_frozen()?;
        let prefix: &[u8] = match self.postcondition_style {
            PostconditionStyle::Native => b"",
            PostconditionStyle::Legacy => {
                b"#![verifier::deprecated_postcondition_mut_ref_style(true)]\n"
            }
        };
        let mut bytes = Vec::with_capacity(prefix.len() + candidate.len());
        bytes.extend_from_slice(prefix);
        bytes.extend_from_slice(candidate);
        if let Some(harness) = &self.harness {
            bytes.extend_from_slice(b"\n");
            bytes.extend_from_slice(&fs::read(harness)?);
        }
        Ok(bytes)
    }

    pub fn check_frozen(&self) -> Result<()> {
        ensure!(
            digest(&fs::read(&self.source)?) == self.source_blake3,
            "The frozen original source changed"
        );
        if let (Some(path), Some(expected)) = (&self.harness, &self.harness_blake3) {
            ensure!(
                digest(&fs::read(path)?) == *expected,
                "The frozen harness changed"
            );
        }
        Ok(())
    }
}

fn resolve(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_owned()
    } else {
        base.join(path)
    }
}

pub(super) fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn snapshot(text: &str) -> Result<Snapshot> {
    let file = verus_syn::parse_file(text).context("Parse Verus source")?;
    let mut snapshot = Snapshot::default();
    snapshot.context.push(tokens(&file.attrs));
    collect(&file.items, "", &mut snapshot)?;
    Ok(snapshot)
}

fn collect(items: &[Item], prefix: &str, output: &mut Snapshot) -> Result<()> {
    for item in items {
        match item {
            Item::Macro(item) if item.mac.path.is_ident("verus") => {
                ensure!(item.ident.is_none(), "A named Verus macro is not supported");
                let inner: verus_syn::File = verus_syn::parse2(item.mac.tokens.clone())
                    .context("Parse the Verus macro body")?;
                output
                    .context
                    .push(format!("{prefix}:verus:{}", tokens(&item.attrs)));
                collect(&inner.items, prefix, output)?;
            }
            Item::Fn(function) => {
                let name = format!("{prefix}{}", function.sig.ident);
                ensure!(
                    !output.functions.contains_key(&name),
                    "Duplicate function {name}"
                );
                ensure!(
                    !matches!(function.sig.mode, FnMode::ProofAxiom(_)),
                    "A proof axiom is not an admissible repair input"
                );
                let mut signature = function.sig.clone();
                signature.spec.prover = None;
                signature.spec.decreases = None;
                let attrs = filtered_attrs(&function.attrs);
                let vis = &function.vis;
                let contract = quote!(#(#attrs)* #vis #signature).to_string();
                let specification =
                    if matches!(signature.mode, FnMode::Spec(_) | FnMode::SpecChecked(_)) {
                        Some(function.block.to_token_stream().to_string())
                    } else {
                        None
                    };
                let mut assertion_collector = Assertions::default();
                assertion_collector.visit_block_mut(&mut function.block.clone());
                output.functions.insert(
                    name,
                    Function {
                        contract,
                        specification,
                        proof: matches!(signature.mode, FnMode::Proof(_)),
                        assertions: assertion_collector.assertions,
                    },
                );
            }
            Item::Mod(module) => {
                let Some((_, items)) = &module.content else {
                    bail!("External source modules require a frozen single-file input");
                };
                let mut header = module.clone();
                header.content.as_mut().expect("inline module").1.clear();
                output
                    .context
                    .push(format!("{prefix}:{}", header.to_token_stream()));
                collect(items, &format!("{prefix}{}::", module.ident), output)?;
            }
            Item::Impl(_) | Item::Trait(_) => {
                bail!("Repair contracts currently require free functions and inline modules");
            }
            other => output
                .context
                .push(format!("{prefix}:{}", other.to_token_stream())),
        }
    }
    Ok(())
}

fn filtered_attrs(attrs: &[Attribute]) -> Vec<Attribute> {
    attrs
        .iter()
        .filter(|attribute| {
            if attribute.path().is_ident("doc") {
                return false;
            }
            let path = attribute.path().to_token_stream().to_string();
            path != "verifier :: loop_isolation"
        })
        .cloned()
        .collect()
}

fn tokens<T: ToTokens>(value: &[T]) -> String {
    let mut text = String::new();
    for item in value {
        text.push_str(&item.to_token_stream().to_string());
        text.push('\n');
    }
    text
}
#[derive(Default)]
struct Assertions {
    assertions: BTreeMap<String, usize>,
    context: Vec<String>,
    block_indices: Vec<usize>,
}

impl Assertions {
    fn record(&mut self, statement: String) {
        let key = serde_json::to_string(&(&self.context, statement))
            .expect("Serialize assertion context");
        *self.assertions.entry(key).or_default() += 1;
    }
}

struct ClearBlocks;

impl VisitMut for ClearBlocks {
    fn visit_block_mut(&mut self, block: &mut verus_syn::Block) {
        block.stmts.clear();
    }
}

impl VisitMut for Assertions {
    fn visit_block_mut(&mut self, block: &mut verus_syn::Block) {
        let depth = self.context.len();
        let index = self
            .block_indices
            .last_mut()
            .map(|next| {
                let index = *next;
                *next += 1;
                index
            })
            .unwrap_or(0);
        self.context.push(format!("block:{index}"));
        for statement in &mut block.stmts {
            self.visit_stmt_mut(statement);
            self.context.push(statement.to_token_stream().to_string());
        }
        self.context.truncate(depth);
    }

    fn visit_expr_mut(&mut self, expr: &mut verus_syn::Expr) {
        // Loop proof clauses do not change execution scope.
        // Native verification still checks every new proof clause.
        match expr {
            verus_syn::Expr::While(loop_) => {
                loop_.invariant_except_break = None;
                loop_.invariant = None;
                loop_.invariant_ensures = None;
                loop_.ensures = None;
                loop_.decreases = None;
            }
            verus_syn::Expr::ForLoop(loop_) => {
                loop_.invariant_except_break = None;
                loop_.invariant = None;
                loop_.ensures = None;
                loop_.decreases = None;
            }
            verus_syn::Expr::Loop(loop_) => {
                loop_.invariant_except_break = None;
                loop_.invariant = None;
                loop_.invariant_ensures = None;
                loop_.ensures = None;
                loop_.decreases = None;
            }
            _ => {}
        }
        let statement = match expr {
            verus_syn::Expr::Assert(assertion) => {
                Some(format!("assert {}", assertion.expr.to_token_stream()))
            }
            verus_syn::Expr::AssertForall(assertion) => {
                let inputs = &assertion.inputs;
                let expr = &assertion.expr;
                let implies = &assertion.implies;
                Some(format!(
                    "assert forall {} {} {}",
                    inputs.to_token_stream(),
                    expr.to_token_stream(),
                    implies
                        .as_ref()
                        .map(|(_, expr)| expr.to_token_stream().to_string())
                        .unwrap_or_default()
                ))
            }
            _ => None,
        };
        if let Some(statement) = statement {
            self.record(statement);
            return;
        }
        let control = matches!(
            expr,
            verus_syn::Expr::If(_)
                | verus_syn::Expr::Match(_)
                | verus_syn::Expr::While(_)
                | verus_syn::Expr::ForLoop(_)
                | verus_syn::Expr::Loop(_)
                | verus_syn::Expr::Closure(_)
                | verus_syn::Expr::Unary(_)
        );
        let depth = self.context.len();
        if control {
            let mut header = expr.clone();
            ClearBlocks.visit_expr_mut(&mut header);
            self.context.push(header.to_token_stream().to_string());
            self.block_indices.push(0);
        }
        visit_mut::visit_expr_mut(self, expr);
        if control {
            self.block_indices.pop();
            self.context.truncate(depth);
        }
    }

    fn visit_macro_mut(&mut self, mac: &mut verus_syn::Macro) {
        let name = mac
            .path
            .segments
            .last()
            .map(|part| part.ident.to_string())
            .unwrap_or_default();
        if matches!(
            name.as_str(),
            "assert"
                | "assert_eq"
                | "assert_ne"
                | "debug_assert"
                | "debug_assert_eq"
                | "debug_assert_ne"
        ) {
            self.record(mac.to_token_stream().to_string());
        }
        visit_mut::visit_macro_mut(self, mac);
    }
}

fn compare_snapshots(original: &Snapshot, candidate: &Snapshot) -> Result<()> {
    ensure!(
        original.context == candidate.context,
        "The candidate changed frozen imports, attributes, types, constants, or macros"
    );
    for (name, expected) in &original.functions {
        let actual = candidate
            .functions
            .get(name)
            .with_context(|| format!("The candidate removed original function {name}"))?;
        ensure!(
            expected.contract == actual.contract,
            "The candidate changed the contract of {name}"
        );
        ensure!(
            expected.specification == actual.specification,
            "The candidate changed the specification definition of {name}"
        );
        for (assertion, count) in &expected.assertions {
            ensure!(
                actual.assertions.get(assertion).copied().unwrap_or(0) >= *count,
                "The candidate changed an original assertion or its context in {name}"
            );
        }
    }
    for (name, function) in &candidate.functions {
        ensure!(
            original.functions.contains_key(name) || function.proof,
            "The candidate added executable or specification function {name}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(original: &str, candidate: &str) -> Result<()> {
        compare_snapshots(&snapshot(original)?, &snapshot(candidate)?)
    }

    #[test]
    fn weakened_contract_and_stronger_precondition_are_rejected() {
        let original = "verus! { fn f(x: u64) -> (r: u64) ensures r == x { x } }";
        assert!(
            compare(
                original,
                "verus! { fn f(x: u64) -> (r: u64) ensures r <= x { 0 } }"
            )
            .is_err()
        );
        assert!(
            compare(
                original,
                "verus! { fn f(x: u64) -> (r: u64) requires false ensures r == x { x } }"
            )
            .is_err()
        );
    }

    #[test]
    fn specification_definitions_cannot_change() {
        let original = "verus! { spec fn p(x: int) -> bool { x > 0 } fn f() {} }";
        assert!(
            compare(
                original,
                "verus! { spec fn p(x: int) -> bool { true } fn f() {} }"
            )
            .is_err()
        );
    }

    #[test]
    fn proof_annotations_do_not_change_the_expected_contract() {
        let original = "verus! { fn f(x: u64) -> (r: u64) ensures r == x { x } }";
        let candidate = "verus! { #[verifier::loop_isolation(false)] fn f(x: u64) -> (r: u64) ensures r == x { assert(x == x); x } proof fn helper() ensures true {} }";
        assert!(compare(original, candidate).is_ok());
    }

    #[test]
    fn imports_and_missing_functions_remain_part_of_the_obligation() {
        let original = "use vstd::prelude::*; verus! { fn f() {} }";
        assert!(compare(original, "verus! { fn f() {} }").is_err());
        assert!(compare(original, "use vstd::prelude::*; verus! { proof fn g() {} }").is_err());
    }

    #[test]
    fn inline_module_names_are_not_interchangeable() {
        assert!(
            compare(
                "mod a { verus! { fn f() {} } }",
                "mod b { verus! { fn f() {} } }"
            )
            .is_err()
        );
    }

    #[test]
    fn original_assertions_cannot_disappear() {
        let original = "verus! { fn f(x: u64) { assert(x == x); } }";
        assert!(compare(original, "verus! { fn f(x: u64) {} }").is_err());
        assert!(
            compare(
                original,
                "verus! { fn f(x: u64) { assert(x == x) by {}; assert(true); } }"
            )
            .is_ok()
        );
    }

    #[test]
    fn original_assertions_keep_their_scope() {
        let original = "verus! { fn f(x: u64) { assert(x > 0); } }";
        let guarded = "verus! { fn f(x: u64) { proof { if false { assert(x > 0); } } } }";
        let shadowed = "verus! { fn f(x: u64) { proof { let x = 1; assert(x > 0); } } }";
        assert!(compare(original, guarded).is_err());
        assert!(compare(original, shadowed).is_err());
    }

    #[test]
    fn loop_proof_annotations_preserve_original_assertion_contexts() {
        let original = "verus! { fn f(mut x: u64) { while x > 0 { assert(x > 0); x = x - 1; } assert(x == 0); } }";
        let annotated = "verus! { fn f(mut x: u64) { while x > 0 invariant x >= 0 decreases x { assert(x > 0); x = x - 1; } assert(x == 0); } }";
        let changed_guard = "verus! { fn f(mut x: u64) { while x > 1 invariant x >= 0 decreases x { assert(x > 0); x = x - 1; } assert(x == 0); } }";
        assert!(compare(original, annotated).is_ok());
        assert!(compare(original, changed_guard).is_err());
    }

    #[test]
    fn postcondition_interpretation_binds_the_obligation_identity() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("source.rs"),
            "verus! { fn f(value: &mut u64) ensures *value == *old(value) {} }",
        )
        .unwrap();
        let mut identities = Vec::new();
        for style in ["native", "legacy"] {
            let manifest = root.path().join(format!("{style}.json"));
            fs::write(
                &manifest,
                serde_json::to_vec(&serde_json::json!({
                    "schema": 1,
                    "tasks": {"f": {"source": "source.rs", "postcondition_style": style}},
                }))
                .unwrap(),
            )
            .unwrap();
            let originals = Originals::load(&manifest, &root.path().join(style)).unwrap();
            let original = &originals.tasks["f"];
            identities.push((
                original.source_blake3.clone(),
                original.contract_blake3.clone(),
            ));
        }
        assert_eq!(identities[0].0, identities[1].0);
        assert_ne!(identities[0].1, identities[1].1);
    }

    #[test]
    fn candidates_cannot_override_frozen_postcondition_attributes() {
        let original = "verus! { fn f(value: &mut u64) ensures *value == *old(value) {} }";
        let crate_override = "#![verifier::deprecated_postcondition_mut_ref_style(false)]\nverus! { fn f(value: &mut u64) ensures *value == *old(value) {} }";
        let function_override = "verus! { #[verifier::deprecated_postcondition_mut_ref_style(false)] fn f(value: &mut u64) ensures *value == *old(value) {} }";
        assert!(compare(original, crate_override).is_err());
        assert!(compare(original, function_override).is_err());
    }

    #[test]
    fn frozen_source_changes_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("source.rs"), "verus! { fn f() {} }").unwrap();
        fs::write(
            root.path().join("manifest.json"),
            r#"{"schema":1,"tasks":{"f":{"source":"source.rs"}}}"#,
        )
        .unwrap();
        let originals = Originals::load(
            &root.path().join("manifest.json"),
            &root.path().join("frozen"),
        )
        .unwrap();
        let original = &originals.tasks["f"];
        fs::write(&original.source, "verus! { fn f() requires false {} }").unwrap();
        assert!(original.compare(b"verus! { fn f() {} }", false).is_err());
    }
}
