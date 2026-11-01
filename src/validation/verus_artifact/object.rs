use super::source::ENTRY;
use crate::engine::NativeArtifact;
use anyhow::{Context, Result, ensure};
use object::{Object, ObjectSection, ObjectSymbol, SectionKind, SymbolKind};
use serde_json::{Value, json};

pub(super) const FLAGS: &[&str] = &[
    "--crate-type=lib",
    "--crate-name=compiler_lab_verus_artifact",
    "--edition=2024",
    "--emit=obj",
    "-Copt-level=2",
    "-Cpanic=abort",
    "-Ccodegen-units=1",
    "-Cforce-unwind-tables=no",
    "-Crelocation-model=static",
    "-Cdebuginfo=0",
];

pub(super) fn capture(
    bytes: &[u8],
    target: &str,
    compiler: &str,
) -> Result<(NativeArtifact, Value)> {
    let file = object::File::parse(bytes)?;
    ensure!(
        file.architecture() == object::Architecture::Aarch64,
        "The object is not AArch64"
    );
    ensure!(file.is_little_endian(), "The object is not little-endian");
    ensure!(
        file.kind() == object::ObjectKind::Relocatable,
        "The input is not a relocatable object"
    );
    let name = if file.format() == object::BinaryFormat::MachO {
        format!("_{ENTRY}")
    } else {
        ENTRY.into()
    };
    let symbols: Vec<_> = file
        .symbols()
        .filter(|symbol| symbol.name().ok() == Some(name.as_str()) && !symbol.is_undefined())
        .collect();
    ensure!(symbols.len() == 1, "The object entry is not unique");
    let symbol = &symbols[0];
    ensure!(
        symbol.kind() == SymbolKind::Text,
        "The object entry is not code"
    );
    let index = symbol
        .section_index()
        .context("The function has no section")?;
    let section = file.section_by_index(index)?;
    ensure!(
        section.kind() == SectionKind::Text,
        "The function section is not code"
    );
    ensure!(
        symbol.address() == section.address(),
        "The function does not start its code section"
    );
    ensure!(
        symbol.size() == 0 || symbol.size() == section.size(),
        "The function does not cover its code section"
    );
    for other in file.symbols() {
        ensure!(
            other.section_index() != Some(index)
                || other.kind() != SymbolKind::Text
                || other.address() == symbol.address(),
            "The code section contains a second function"
        );
    }
    let mut sections = Vec::new();
    for candidate in file.sections() {
        ensure!(
            candidate.relocations().next().is_none(),
            "The object contains a relocation"
        );
        ensure!(
            candidate.kind() != SectionKind::Text
                || candidate.size() == 0
                || candidate.index() == index,
            "The object contains a second code section"
        );
        sections
            .push(json!({"name": candidate.name()?, "size": candidate.size(), "relocations": 0}));
    }
    let code = section.data()?.to_vec();
    ensure!(
        !code.is_empty() && code.len().is_multiple_of(4),
        "The captured code range is invalid"
    );
    let report = json!({
        "entry": name, "section": section.name()?, "symbol_size": symbol.size(),
        "function_bytes": code.len(), "sections": sections, "relocations": 0,
        "capture": "The one complete code section starts at the unique function entry. No object relocation is admissible.",
        "placement": "HOL loads the relocation-free function bytes at virtual address 4096.",
    });
    Ok((
        NativeArtifact {
            code_address: 4096,
            bytes: code,
            target: target.into(),
            optimization: "external".into(),
            compiler: compiler.into(),
            flags: FLAGS.join(" "),
            isa_flags: Vec::new(),
            call_convention: if target.contains("apple") {
                "AppleAarch64"
            } else {
                "SystemV"
            }
            .into(),
        },
        report,
    ))
}
