use super::extract::{ArtifactFacts, FactError, FactResult, Limits, SymbolFact};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct QueryResult {
    pub id: String,
    pub definition: String,
    pub definition_blake3: String,
    pub rows: Vec<Value>,
}

pub(super) const QUERY_IDS: [&str; 5] = [
    "dependencies",
    "layout",
    "symbols",
    "relocations",
    "candidate-providers",
];

// These exact UTF-8 bytes define the queries. Fields named below are mandatory.
const DEPENDENCIES: &str = r#"{"schema":1,"id":"dependencies","scope":"explicit-input-inventory","select":"one row per artifact, including confirmed absence","row":{"locator":"logical locator","interpreter":"string or null","dynamic_status":"present or absent","needed":"ordered array of {index,value}","soname":"ordered array of {index,value}","rpath":"ordered array of {index,value}","runpath":"ordered array of {index,value}","search_path_source":"runpath, rpath, or absent"},"precedence":"DT_RUNPATH presence supersedes DT_RPATH within this object only, including an empty DT_RUNPATH","order":["locator","dynamic index within each array"],"claims":"raw observations, not dependency resolution or runtime search"}"#;
const LAYOUT: &str = r#"{"schema":1,"id":"layout","scope":"explicit-input-inventory","select":"every retained section","row":{"locator":"logical locator","section":"full SectionFact","address_range":"{start,end_exclusive}","file_range":"{start,end_exclusive}"},"arithmetic":"checked u64 half-open ranges, including zero-size sections","order":["locator","section.index"],"claims":"raw ELF ranges, not loaded addresses"}"#;
const SYMBOLS: &str = r#"{"schema":1,"id":"symbols","scope":"explicit-input-inventory","select":"every retained symbol, including null symbols","row":{"locator":"logical locator","symbol":"full SymbolFact"},"order":["locator","symbol.table","symbol.index"],"claims":"raw ELF symbol facts, not ABI compatibility or runtime bindings"}"#;
const RELOCATIONS: &str = r#"{"schema":1,"id":"relocations","scope":"explicit-input-inventory","select":"every retained relocation","row":{"locator":"logical locator","relocation":"full RelocationFact"},"order":["locator","relocation.section_index","relocation.index"],"claims":"raw ELF offsets with target section identity, not resolved symbols or loaded addresses"}"#;
const CANDIDATE_PROVIDERS: &str = r#"{"schema":1,"id":"candidate-providers","scope":"explicit-input-inventory","select":"all pairs of undefined dynamic symbols and defined dynamic symbols with the same nonempty base name, including pairs within one artifact","provider_filter":{"binding":[1,2,10],"visibility":[0,3]},"duplicates":"retain every distinct pair of symbol identities","row":{"import_locator":"logical locator","import_symbol":"full SymbolFact","provider_locator":"logical locator","provider_symbol":"full SymbolFact","version_status":"equal, different, both-unversioned, import-unversioned, or provider-unversioned","evidence_kind":"exact-base-name-match","runtime_binding":"not-observed","abi_compatibility":"not-established"},"version_comparison":"compare version names only, retain version_file and version_hidden without selection claims","order":["import_locator","import_symbol.index","provider_locator","provider_symbol.index"],"claims":"name matches only, not loader selection, runtime closure, or ABI compatibility"}"#;

pub(super) fn definition(id: &str) -> FactResult<String> {
    let text = match id {
        "dependencies" => DEPENDENCIES,
        "layout" => LAYOUT,
        "symbols" => SYMBOLS,
        "relocations" => RELOCATIONS,
        "candidate-providers" => CANDIDATE_PROVIDERS,
        _ => {
            return Err(FactError::invalid(format!(
                "unknown reviewed query ID {id}"
            )));
        }
    };
    Ok(text.to_owned())
}

struct Budget<'a> {
    limits: &'a Limits,
    work: u64,
    rows: u64,
    row_bytes: u64,
}

impl Budget<'_> {
    fn charge(&mut self, amount: u64) -> FactResult<()> {
        self.work = self
            .work
            .checked_add(amount)
            .ok_or_else(|| FactError::exhausted("query work counter overflow"))?;
        if self.work > self.limits.max_work {
            return Err(FactError::exhausted(
                "extractor plus query work limit exceeded",
            ));
        }
        Ok(())
    }

    fn push(&mut self, rows: &mut Vec<Value>, row: Value) -> FactResult<()> {
        self.charge(1)?;
        self.rows = self
            .rows
            .checked_add(1)
            .ok_or_else(|| FactError::exhausted("query result count overflow"))?;
        if self.rows > self.limits.max_work {
            return Err(FactError::exhausted("query result count limit exceeded"));
        }
        let remaining = self
            .limits
            .max_output_bytes
            .checked_sub(self.row_bytes)
            .ok_or_else(|| FactError::exhausted("query output byte limit exceeded"))?;
        let bytes = encoded_size(&row, remaining)?;
        self.row_bytes = self
            .row_bytes
            .checked_add(bytes)
            .ok_or_else(|| FactError::exhausted("query output byte counter overflow"))?;
        rows.push(row);
        Ok(())
    }
}

// A count-only writer bounds the actual JSON encoding, including escaped strings.
// It does not allocate a second copy of the result bytes.
struct ByteCounter {
    bytes: u64,
    limit: u64,
}

impl Write for ByteCounter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = u64::try_from(bytes.len())
            .map_err(|_| io::Error::other("JSON byte counter overflow"))?;
        let total = self
            .bytes
            .checked_add(count)
            .ok_or_else(|| io::Error::other("JSON byte counter overflow"))?;
        if total > self.limit {
            return Err(io::Error::other("JSON output byte limit exceeded"));
        }
        self.bytes = total;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encoded_size(value: &impl Serialize, limit: u64) -> FactResult<u64> {
    let mut counter = ByteCounter { bytes: 0, limit };
    serde_json::to_writer(&mut counter, value)
        .map_err(|_| FactError::exhausted("encoded query output byte limit exceeded"))?;
    Ok(counter.bytes)
}

pub(super) fn encoded_size_pretty(value: &impl Serialize, limit: u64) -> FactResult<u64> {
    let mut counter = ByteCounter { bytes: 0, limit };
    serde_json::to_writer_pretty(&mut counter, value).map_err(|_| {
        FactError::exhausted(format!(
            "The encoded ELF receipt exceeds the {limit}-byte allowance"
        ))
    })?;
    Ok(counter.bytes)
}

fn check_string(text: &str, limits: &Limits) -> FactResult<()> {
    if text.len() > limits.max_string_bytes {
        return Err(FactError::exhausted("retained fact string limit exceeded"));
    }
    Ok(())
}

fn check_locator(locator: &str) -> FactResult<()> {
    let bytes = locator.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 64
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    {
        return Err(FactError::invalid("invalid logical input locator"));
    }
    Ok(())
}

fn checked_end(start: u64, size: u64) -> FactResult<u64> {
    start
        .checked_add(size)
        .ok_or_else(|| FactError::invalid("ELF range arithmetic overflow"))
}

fn validate_facts(facts: &ArtifactFacts, budget: &mut Budget<'_>) -> FactResult<()> {
    budget.charge(facts.work)?;
    if !matches!(facts.class_bits, 32 | 64)
        || !matches!(facts.endianness.as_str(), "little" | "big")
    {
        return Err(FactError::unsupported(
            "mandatory ELF header support is absent",
        ));
    }
    if !matches!(facts.dynamic_status.as_str(), "present" | "absent")
        || !matches!(facts.versions_status.as_str(), "present" | "absent")
    {
        return Err(FactError::unsupported(
            "mandatory dynamic or version support is absent",
        ));
    }
    if facts.dynamic_status == "absent" && !facts.dynamic_entries.is_empty() {
        return Err(FactError::invalid(
            "dynamic absence conflicts with retained entries",
        ));
    }
    if facts.sections.len() > budget.limits.max_sections
        || facts.symbols.len() > budget.limits.max_symbols
        || facts.relocations.len() > budget.limits.max_relocations
        || facts.dynamic_entries.len() > budget.limits.max_dynamic_entries
    {
        return Err(FactError::exhausted(
            "retained fact record count limit exceeded",
        ));
    }
    if let Some(interpreter) = &facts.interpreter {
        check_string(interpreter, budget.limits)?;
    }
    let mut dynamic_ids = BTreeSet::new();
    for entry in &facts.dynamic_entries {
        budget.charge(1)?;
        if !dynamic_ids.insert(entry.index) {
            return Err(FactError::invalid("duplicate dynamic entry identity"));
        }
        if let Some(text) = &entry.string {
            check_string(text, budget.limits)?;
        }
        if matches!(entry.tag, 1 | 14 | 15 | 29) && entry.string.is_none() {
            return Err(FactError::unsupported(
                "mandatory dynamic string support is absent",
            ));
        }
    }
    let mut section_ids = BTreeSet::new();
    for section in &facts.sections {
        budget.charge(1)?;
        if !section_ids.insert(section.index) {
            return Err(FactError::invalid("duplicate section identity"));
        }
        check_string(&section.name, budget.limits)?;
        checked_end(section.address, section.size)?;
        checked_end(section.file_offset, section.file_size)?;
    }
    let mut symbol_ids = BTreeSet::new();
    for symbol in &facts.symbols {
        budget.charge(1)?;
        if !matches!(symbol.table.as_str(), "static" | "dynamic") {
            return Err(FactError::unsupported("symbol table support is absent"));
        }
        if !symbol_ids.insert((symbol.table.as_str(), symbol.index)) {
            return Err(FactError::invalid("duplicate symbol identity"));
        }
        check_string(&symbol.name, budget.limits)?;
        checked_end(symbol.address, symbol.size)?;
        for version in [&symbol.version, &symbol.version_file]
            .into_iter()
            .flatten()
        {
            budget.charge(1)?;
            check_string(version, budget.limits)?;
        }
        if facts.versions_status == "absent"
            && (symbol.version.is_some() || symbol.version_file.is_some() || symbol.version_hidden)
        {
            return Err(FactError::invalid(
                "version absence conflicts with retained symbol facts",
            ));
        }
    }
    let mut relocation_ids = BTreeSet::new();
    for relocation in &facts.relocations {
        budget.charge(1)?;
        if !relocation_ids.insert((relocation.section_index, relocation.index)) {
            return Err(FactError::invalid("duplicate relocation identity"));
        }
    }
    Ok(())
}

fn dependency_rows(
    inputs: &BTreeMap<&str, &ArtifactFacts>,
    budget: &mut Budget<'_>,
) -> FactResult<Vec<Value>> {
    let mut rows = Vec::new();
    for (locator, facts) in inputs {
        budget.charge(1)?;
        let mut entries = BTreeMap::new();
        for entry in &facts.dynamic_entries {
            budget.charge(1)?;
            entries.insert(entry.index, entry);
        }
        let mut needed = Vec::new();
        let mut soname = Vec::new();
        let mut rpath = Vec::new();
        let mut runpath = Vec::new();
        for entry in entries.values() {
            budget.charge(1)?;
            let selected = match entry.tag {
                1 => &mut needed,
                14 => &mut soname,
                15 => &mut rpath,
                29 => &mut runpath,
                _ => continue,
            };
            selected.push(json!({"index": entry.index, "value": entry.string}));
        }
        let source = if !runpath.is_empty() {
            "runpath"
        } else if !rpath.is_empty() {
            "rpath"
        } else {
            "absent"
        };
        budget.push(
            &mut rows,
            json!({
                "locator": locator,
                "interpreter": facts.interpreter,
                "dynamic_status": facts.dynamic_status,
                "needed": needed,
                "soname": soname,
                "rpath": rpath,
                "runpath": runpath,
                "search_path_source": source,
            }),
        )?;
    }
    Ok(rows)
}

fn record_rows(
    id: &str,
    inputs: &BTreeMap<&str, &ArtifactFacts>,
    budget: &mut Budget<'_>,
) -> FactResult<Vec<Value>> {
    let mut rows = Vec::new();
    for (locator, facts) in inputs {
        budget.charge(1)?;
        match id {
            "layout" => {
                let mut ordered = BTreeMap::new();
                for section in &facts.sections {
                    budget.charge(1)?;
                    ordered.insert(section.index, section);
                }
                for section in ordered.values() {
                    budget.charge(1)?;
                    budget.push(&mut rows, json!({
                        "locator": locator,
                        "section": section,
                        "address_range": {
                            "start": section.address,
                            "end_exclusive": checked_end(section.address, section.size)?,
                        },
                        "file_range": {
                            "start": section.file_offset,
                            "end_exclusive": checked_end(section.file_offset, section.file_size)?,
                        },
                    }))?;
                }
            }
            "symbols" => {
                let mut ordered = BTreeMap::new();
                for symbol in &facts.symbols {
                    budget.charge(1)?;
                    ordered.insert((symbol.table.as_str(), symbol.index), symbol);
                }
                for symbol in ordered.values() {
                    budget.charge(1)?;
                    budget.push(&mut rows, json!({"locator": locator, "symbol": symbol}))?;
                }
            }
            "relocations" => {
                let mut ordered = BTreeMap::new();
                for relocation in &facts.relocations {
                    budget.charge(1)?;
                    ordered.insert((relocation.section_index, relocation.index), relocation);
                }
                for relocation in ordered.values() {
                    budget.charge(1)?;
                    budget.push(
                        &mut rows,
                        json!({"locator": locator, "relocation": relocation}),
                    )?;
                }
            }
            _ => return Err(FactError::invalid("unknown record query ID")),
        }
    }
    Ok(rows)
}

fn version_status(import: &SymbolFact, provider: &SymbolFact) -> &'static str {
    match (&import.version, &provider.version) {
        (Some(left), Some(right)) if left == right => "equal",
        (Some(_), Some(_)) => "different",
        (None, None) => "both-unversioned",
        (None, Some(_)) => "import-unversioned",
        (Some(_), None) => "provider-unversioned",
    }
}

fn candidate_rows(
    inputs: &BTreeMap<&str, &ArtifactFacts>,
    budget: &mut Budget<'_>,
) -> FactResult<Vec<Value>> {
    let mut imports = BTreeMap::new();
    let mut providers = BTreeMap::new();
    for (locator, facts) in inputs {
        budget.charge(1)?;
        for symbol in &facts.symbols {
            budget.charge(1)?;
            if symbol.table != "dynamic" || symbol.name.is_empty() {
                continue;
            }
            if symbol.undefined {
                imports.insert((*locator, symbol.index), symbol);
            } else if matches!(symbol.binding, 1 | 2 | 10) && matches!(symbol.visibility, 0 | 3) {
                providers.insert((*locator, symbol.index), symbol);
            }
        }
    }
    let mut rows = Vec::new();
    for ((import_locator, _), import) in imports {
        budget.charge(1)?;
        for ((provider_locator, _), provider) in &providers {
            budget.charge(1)?;
            if import.name != provider.name {
                continue;
            }
            budget.push(
                &mut rows,
                json!({
                    "import_locator": import_locator,
                    "import_symbol": import,
                    "provider_locator": provider_locator,
                    "provider_symbol": provider,
                    "version_status": version_status(import, provider),
                    "evidence_kind": "exact-base-name-match",
                    "runtime_binding": "not-observed",
                    "abi_compatibility": "not-established",
                }),
            )?;
        }
    }
    Ok(rows)
}

pub(super) fn evaluate(
    inputs: &[(&str, &ArtifactFacts)],
    ids: &[String],
    limits: &Limits,
) -> FactResult<Vec<QueryResult>> {
    limits.validate()?;
    if inputs.is_empty() {
        return Err(FactError::invalid("explicit input inventory is empty"));
    }
    if inputs.len() > limits.max_files {
        return Err(FactError::exhausted(
            "query input file count limit exceeded",
        ));
    }
    if ids.is_empty() || ids.len() > QUERY_IDS.len() {
        return Err(FactError::invalid("invalid reviewed query selection"));
    }
    let mut budget = Budget {
        limits,
        work: 0,
        rows: 0,
        row_bytes: 0,
    };
    let mut selected = BTreeSet::new();
    for id in ids {
        budget.charge(1)?;
        if !QUERY_IDS.contains(&id.as_str()) || !selected.insert(id.as_str()) {
            return Err(FactError::invalid("unknown or repeated reviewed query ID"));
        }
    }
    let mut ordered = BTreeMap::new();
    for &(locator, facts) in inputs {
        budget.charge(1)?;
        check_locator(locator)?;
        if ordered.insert(locator, facts).is_some() {
            return Err(FactError::invalid("duplicate logical input locator"));
        }
        validate_facts(facts, &mut budget)?;
    }
    let mut results = Vec::new();
    let mut output_bytes = 2_u64;
    for id in QUERY_IDS {
        budget.charge(1)?;
        if !selected.contains(id) {
            continue;
        }
        let rows = match id {
            "dependencies" => dependency_rows(&ordered, &mut budget)?,
            "candidate-providers" => candidate_rows(&ordered, &mut budget)?,
            _ => record_rows(id, &ordered, &mut budget)?,
        };
        let definition = definition(id)?;
        let definition_blake3 = blake3::hash(definition.as_bytes()).to_hex().to_string();
        let result = QueryResult {
            id: id.to_owned(),
            definition,
            definition_blake3,
            rows,
        };
        output_bytes = output_bytes
            .checked_add(u64::from(!results.is_empty()))
            .ok_or_else(|| FactError::exhausted("query output byte counter overflow"))?;
        let remaining = limits
            .max_output_bytes
            .checked_sub(output_bytes)
            .ok_or_else(|| FactError::exhausted("encoded query output byte limit exceeded"))?;
        output_bytes = output_bytes
            .checked_add(encoded_size(&result, remaining)?)
            .ok_or_else(|| FactError::exhausted("query output byte counter overflow"))?;
        results.push(result);
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::super::extract::{DynamicFact, FailureKind, RelocationFact, SectionFact};
    use super::*;

    #[derive(Clone)]
    struct NamedFacts {
        locator: String,
        facts: ArtifactFacts,
    }

    fn evaluate(
        inputs: &[NamedFacts],
        ids: &[String],
        limits: &Limits,
    ) -> FactResult<Vec<QueryResult>> {
        let borrowed = inputs
            .iter()
            .map(|input| (input.locator.as_str(), &input.facts))
            .collect::<Vec<_>>();
        super::evaluate(&borrowed, ids, limits)
    }

    fn artifact(locator: &str) -> NamedFacts {
        NamedFacts {
            locator: locator.to_owned(),
            facts: ArtifactFacts {
                class_bits: 64,
                endianness: "little".to_owned(),
                machine: 183,
                object_type: 3,
                entry: 0,
                interpreter: None,
                dynamic_status: "present".to_owned(),
                versions_status: "present".to_owned(),
                dynamic_entries: Vec::new(),
                sections: Vec::new(),
                symbols: Vec::new(),
                relocations: Vec::new(),
                work: 1,
            },
        }
    }

    fn symbol(index: usize, name: &str, undefined: bool, version: Option<&str>) -> SymbolFact {
        SymbolFact {
            table: "dynamic".to_owned(),
            index,
            name: name.to_owned(),
            address: 0,
            size: 0,
            binding: 1,
            symbol_type: 2,
            visibility: 0,
            undefined,
            section_index: if undefined { 0 } else { 1 },
            version: version.map(str::to_owned),
            version_file: if undefined {
                Some("lib-a.so".to_owned())
            } else {
                None
            },
            version_hidden: !undefined,
        }
    }

    fn run(inputs: &[NamedFacts], ids: &[&str]) -> Vec<QueryResult> {
        evaluate(
            inputs,
            &ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>(),
            &Limits::default(),
        )
        .unwrap()
    }

    fn join_fixture() -> Vec<NamedFacts> {
        let mut workload = artifact("workload");
        workload
            .facts
            .symbols
            .push(symbol(1, "compute", true, Some("V1")));
        let mut first = artifact("lib-a");
        first
            .facts
            .symbols
            .push(symbol(4, "compute", false, Some("V1")));
        let mut second = artifact("lib-b");
        let mut export = symbol(7, "compute", false, Some("V2"));
        export.binding = 2;
        export.visibility = 3;
        second.facts.symbols.push(export);
        vec![workload, first, second]
    }

    #[test]
    fn name_join_keeps_duplicate_providers_and_raw_version_facts() {
        let results = run(&join_fixture(), &["candidate-providers"]);
        let rows = &results[0].rows;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["provider_locator"], "lib-a");
        assert_eq!(rows[0]["version_status"], "equal");
        assert_eq!(rows[1]["provider_locator"], "lib-b");
        assert_eq!(rows[1]["version_status"], "different");
        assert_eq!(rows[1]["provider_symbol"]["binding"], 2);
        assert_eq!(rows[1]["provider_symbol"]["visibility"], 3);
        assert_eq!(rows[1]["provider_symbol"]["version_hidden"], true);
        assert_eq!(rows[0]["import_symbol"]["version_file"], "lib-a.so");
        assert_eq!(rows[0]["runtime_binding"], "not-observed");
    }

    #[test]
    fn provider_filter_excludes_static_local_hidden_and_unrelated_symbols() {
        let mut inputs = join_fixture();
        let library = &mut inputs[1].facts;
        let mut static_symbol = symbol(8, "compute", false, Some("V1"));
        static_symbol.table = "static".to_owned();
        library.symbols.push(static_symbol);
        let mut local = symbol(9, "compute", false, Some("V1"));
        local.binding = 0;
        library.symbols.push(local);
        let mut hidden = symbol(10, "compute", false, Some("V1"));
        hidden.visibility = 2;
        library.symbols.push(hidden);
        library.symbols.push(symbol(11, "other", false, Some("V1")));
        let mut unique = symbol(12, "compute", false, None);
        unique.binding = 10;
        library.symbols.push(unique);
        let rows = &run(&inputs, &["candidate-providers"])[0].rows;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1]["provider_symbol"]["index"], 12);
        assert_eq!(rows[1]["version_status"], "provider-unversioned");
    }

    #[test]
    fn unversioned_imports_remain_name_matches_without_version_claims() {
        let mut inputs = join_fixture();
        inputs[0].facts.symbols[0].version = None;
        inputs[1].facts.symbols[0].version = None;
        let results = run(&inputs, &["candidate-providers"]);
        assert_eq!(results[0].rows[0]["version_status"], "both-unversioned");
        assert_eq!(results[0].rows[1]["version_status"], "import-unversioned");
    }

    #[test]
    fn dependency_rows_apply_presence_precedence_and_retain_dynamic_order() {
        let mut input = artifact("workload");
        input.facts.interpreter = Some("/lib/ld.so".to_owned());
        input.facts.dynamic_entries = vec![
            DynamicFact {
                index: 9,
                tag: 1,
                value: 0,
                string: Some("second.so".to_owned()),
            },
            DynamicFact {
                index: 5,
                tag: 15,
                value: 0,
                string: Some("/legacy".to_owned()),
            },
            DynamicFact {
                index: 6,
                tag: 29,
                value: 0,
                string: Some(String::new()),
            },
            DynamicFact {
                index: 2,
                tag: 1,
                value: 0,
                string: Some("first.so".to_owned()),
            },
            DynamicFact {
                index: 3,
                tag: 14,
                value: 0,
                string: Some("self.so".to_owned()),
            },
        ];
        let results = run(&[input.clone()], &["dependencies"]);
        let row = &results[0].rows[0];
        assert_eq!(row["search_path_source"], "runpath");
        assert_eq!(row["needed"][0]["value"], "first.so");
        assert_eq!(row["needed"][1]["value"], "second.so");
        assert_eq!(row["rpath"][0]["value"], "/legacy");
        assert_eq!(row["runpath"][0]["value"], "");
        input.facts.dynamic_entries.retain(|entry| entry.tag != 29);
        assert_eq!(
            run(&[input.clone()], &["dependencies"])[0].rows[0]["search_path_source"],
            "rpath"
        );
        input.facts.dynamic_entries.clear();
        input.facts.dynamic_status = "absent".to_owned();
        assert_eq!(
            run(&[input], &["dependencies"])[0].rows[0]["search_path_source"],
            "absent"
        );
    }

    #[test]
    fn all_queries_are_canonical_under_inventory_and_record_permutations() {
        let mut inputs = join_fixture();
        inputs[0].facts.symbols.push(symbol(3, "other", true, None));
        inputs[0].facts.sections = vec![
            SectionFact {
                index: 4,
                name: ".bss".to_owned(),
                section_type: 8,
                address: 40,
                size: 8,
                file_offset: 20,
                file_size: 0,
                flags: 3,
            },
            SectionFact {
                index: 1,
                name: ".text".to_owned(),
                section_type: 1,
                address: 10,
                size: 4,
                file_offset: 16,
                file_size: 4,
                flags: 6,
            },
        ];
        inputs[0].facts.relocations = vec![
            RelocationFact {
                section_index: 4,
                index: 1,
                target_section_index: 1,
                symbol_table_section_index: 5,
                offset: 8,
                relocation_type: 257,
                symbol_index: 3,
                addend: Some(-4),
            },
            RelocationFact {
                section_index: 4,
                index: 0,
                target_section_index: 1,
                symbol_table_section_index: 5,
                offset: 0,
                relocation_type: 257,
                symbol_index: 1,
                addend: None,
            },
        ];
        inputs[0].facts.dynamic_entries = vec![
            DynamicFact {
                index: 3,
                tag: 1,
                value: 2,
                string: Some("b.so".to_owned()),
            },
            DynamicFact {
                index: 1,
                tag: 1,
                value: 1,
                string: Some("a.so".to_owned()),
            },
        ];
        let first = run(&inputs, &QUERY_IDS);
        inputs.reverse();
        for input in &mut inputs {
            input.facts.symbols.reverse();
            input.facts.sections.reverse();
            input.facts.relocations.reverse();
            input.facts.dynamic_entries.reverse();
        }
        let mut ids = QUERY_IDS;
        ids.reverse();
        assert_eq!(first, run(&inputs, &ids));
        assert_eq!(
            first[1].rows[1]["file_range"],
            json!({"start": 20, "end_exclusive": 20})
        );
        assert_eq!(first[3].rows[0]["relocation"]["addend"], Value::Null);
    }

    #[test]
    fn invalid_query_scope_and_stale_ids_fail() {
        let inputs = [artifact("workload")];
        for ids in [
            vec![],
            vec!["symbols", "symbols"],
            vec!["symbols-v0"],
            vec![""],
        ] {
            let ids = ids.into_iter().map(str::to_owned).collect::<Vec<_>>();
            assert!(matches!(
                evaluate(&inputs, &ids, &Limits::default())
                    .unwrap_err()
                    .kind,
                FailureKind::Invalid
            ));
        }
        assert!(evaluate(&[], &["symbols".to_owned()], &Limits::default()).is_err());
        for locator in ["", "../file", "/tmp/workload", "a/b", "a\\b", ".", ".."] {
            assert!(
                evaluate(
                    &[artifact(locator)],
                    &["symbols".to_owned()],
                    &Limits::default()
                )
                .is_err()
            );
        }
    }

    #[test]
    fn conflicting_locators_and_record_identities_fail() {
        let inputs = join_fixture();
        let mut duplicate = inputs.clone();
        duplicate[1].locator = duplicate[0].locator.clone();
        assert!(evaluate(&duplicate, &["symbols".to_owned()], &Limits::default()).is_err());
        let mut duplicate = inputs;
        let repeated_symbol = duplicate[0].facts.symbols[0].clone();
        duplicate[0].facts.symbols.push(repeated_symbol);
        assert!(evaluate(&duplicate, &["symbols".to_owned()], &Limits::default()).is_err());
        let mut input = artifact("workload");
        input.facts.dynamic_entries = vec![
            DynamicFact {
                index: 1,
                tag: 1,
                value: 0,
                string: Some("a.so".to_owned()),
            },
            DynamicFact {
                index: 1,
                tag: 1,
                value: 0,
                string: Some("b.so".to_owned()),
            },
        ];
        assert!(evaluate(&[input], &["dependencies".to_owned()], &Limits::default()).is_err());
    }

    #[test]
    fn missing_support_and_conflicting_absence_cannot_succeed_empty() {
        for status in ["unsupported", "", "unknown"] {
            let mut input = artifact("workload");
            input.facts.versions_status = status.to_owned();
            let error = evaluate(
                &[input],
                &["candidate-providers".to_owned()],
                &Limits::default(),
            )
            .unwrap_err();
            assert!(matches!(error.kind, FailureKind::Unsupported));
        }
        let mut input = artifact("workload");
        input.facts.dynamic_entries.push(DynamicFact {
            index: 1,
            tag: 1,
            value: 0,
            string: None,
        });
        assert!(matches!(
            evaluate(
                &[input.clone()],
                &["dependencies".to_owned()],
                &Limits::default()
            )
            .unwrap_err()
            .kind,
            FailureKind::Unsupported
        ));
        input.facts.dynamic_status = "absent".to_owned();
        assert!(matches!(
            evaluate(&[input], &["dependencies".to_owned()], &Limits::default())
                .unwrap_err()
                .kind,
            FailureKind::Invalid
        ));
    }

    #[test]
    fn address_and_file_range_overflow_fail_before_empty_results() {
        for file_range in [false, true] {
            let mut input = artifact("workload");
            input.facts.sections.push(SectionFact {
                index: 1,
                name: ".text".to_owned(),
                section_type: 1,
                address: if file_range { 0 } else { u64::MAX },
                size: 1,
                file_offset: if file_range { u64::MAX } else { 0 },
                file_size: 1,
                flags: 6,
            });
            assert!(matches!(
                evaluate(
                    &[input],
                    &["candidate-providers".to_owned()],
                    &Limits::default()
                )
                .unwrap_err()
                .kind,
                FailureKind::Invalid
            ));
        }
    }

    #[test]
    fn extractor_plus_query_work_and_candidate_comparisons_share_one_limit() {
        let mut input = artifact("workload");
        let limits = Limits {
            max_work: 20,
            ..Limits::default()
        };
        input.facts.work = 20;
        assert!(matches!(
            evaluate(&[input], &["symbols".to_owned()], &limits)
                .unwrap_err()
                .kind,
            FailureKind::Exhausted
        ));
        let mut inputs = join_fixture();
        for index in 2..12 {
            inputs[0]
                .facts
                .symbols
                .push(symbol(index, "unrelated", true, None));
        }
        let limits = Limits {
            max_work: 80,
            ..Limits::default()
        };
        assert!(matches!(
            evaluate(&inputs, &["candidate-providers".to_owned()], &limits)
                .unwrap_err()
                .kind,
            FailureKind::Exhausted
        ));
    }

    #[test]
    fn encoded_byte_limit_includes_definitions_structure_and_json_escapes() {
        let mut input = artifact("workload");
        input.facts.interpreter = Some("\"\\\n".repeat(50));
        let ids = ["dependencies".to_owned()];
        let result = evaluate(&[input.clone()], &ids, &Limits::default()).unwrap();
        let size = serde_json::to_vec(&result).unwrap().len() as u64;
        let exact = Limits {
            max_output_bytes: size,
            ..Limits::default()
        };
        assert_eq!(result, evaluate(&[input.clone()], &ids, &exact).unwrap());
        let short = Limits {
            max_output_bytes: size - 1,
            ..Limits::default()
        };
        assert!(matches!(
            evaluate(&[input], &ids, &short).unwrap_err().kind,
            FailureKind::Exhausted
        ));
    }

    #[test]
    fn input_and_record_limits_reject_without_truncation() {
        let inputs = join_fixture();
        let limits = Limits {
            max_files: 2,
            ..Limits::default()
        };
        assert!(matches!(
            evaluate(&inputs, &["symbols".to_owned()], &limits)
                .unwrap_err()
                .kind,
            FailureKind::Exhausted
        ));
        let mut input = artifact("workload");
        input.facts.symbols = vec![symbol(1, "a", true, None), symbol(2, "b", true, None)];
        let limits = Limits {
            max_symbols: 1,
            ..Limits::default()
        };
        assert!(matches!(
            evaluate(&[input], &["symbols".to_owned()], &limits)
                .unwrap_err()
                .kind,
            FailureKind::Exhausted
        ));
    }
}
