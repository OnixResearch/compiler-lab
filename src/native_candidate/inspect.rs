use anyhow::{Context, Result, ensure};
use object::{Object, ObjectSection, ObjectSymbol, SectionKind};
use serde_json::{Value, json};

pub(super) fn inspect(bytes: &[u8], darwin: bool) -> Result<(Vec<u8>, Value)> {
    let file = object::File::parse(bytes)?;
    let expected = if cfg!(target_arch = "x86_64") {
        object::Architecture::X86_64
    } else {
        object::Architecture::Aarch64
    };
    ensure!(
        file.architecture() == expected,
        "The object does not have the native machine type"
    );
    ensure!(file.is_little_endian(), "The object is not little-endian");
    ensure!(
        file.kind() == object::ObjectKind::Relocatable,
        "The input is not a relocatable object"
    );
    let mut sections = Vec::new();
    let mut code = None;
    let mut code_index = None;
    let mut code_address = 0;
    let mut relocation_count = 0;
    let mut extra_data = false;
    for section in file.sections() {
        let relocations: Vec<_> = section
            .relocations()
            .map(|(offset, relocation)| {
                relocation_count += 1;
                json!({"offset": offset, "kind": format!("{:?}", relocation.kind()),
                "encoding": format!("{:?}", relocation.encoding()), "size": relocation.size(),
                "target": format!("{:?}", relocation.target()), "addend": relocation.addend()})
            })
            .collect();
        sections.push(
            json!({"name": section.name()?, "kind": format!("{:?}", section.kind()),
            "address": section.address(), "size": section.size(), "relocations": relocations}),
        );
        if section.kind() == SectionKind::Text && section.size() > 0 {
            ensure!(code.is_none(), "Multiple code sections are unsupported");
            code = Some(section.data()?.to_vec());
            code_index = Some(section.index());
            code_address = section.address();
        } else if section.size() > 0
            && !matches!(
                section.kind(),
                SectionKind::Debug
                    | SectionKind::Metadata
                    | SectionKind::OtherString
                    | SectionKind::Linker
            )
        {
            extra_data = true;
        }
    }
    let entry_name = if darwin { "_candidate" } else { "candidate" };
    let symbols: Vec<_> = file
        .symbols()
        .map(|symbol| {
            json!({"name": symbol.name().unwrap_or("<invalid>"),
        "address": symbol.address(), "size": symbol.size(), "undefined": symbol.is_undefined(),
        "section": format!("{:?}", symbol.section())})
        })
        .collect();
    let entry = file
        .symbols()
        .find(|symbol| symbol.name().ok() == Some(entry_name));
    let valid_entry = entry.as_ref().is_some_and(|symbol| {
        symbol.section_index() == code_index
            && symbol.address() == code_address
            && !symbol.is_undefined()
    });
    let code = code.context("The object contains no code")?;
    let report = json!({"schema": 1, "sections": sections, "symbols": symbols,
        "relocation_count": relocation_count, "extra_data": extra_data,
        "entry": entry_name, "entry_at_start": valid_entry,
        "admitted": relocation_count == 0 && !extra_data && valid_entry,
        "policy": "One complete text section. No relocations or separate runtime data. Entry at byte zero."});
    Ok((code, report))
}
