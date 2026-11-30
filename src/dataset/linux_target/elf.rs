use super::{ENTRY, Profile};
use anyhow::{Context, Result, ensure};
use object::elf;
use object::read::elf::{FileHeader, SectionHeader, Sym};
use object::{Object, ObjectSection, ObjectSymbol};
use std::{fs::File, io::Read, path::Path};

const IMAGE_LIMIT: usize = 1024 * 1024;
const OBJECT_LIMIT: u64 = 4 * 1024 * 1024;

pub(super) fn read(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(OBJECT_LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= OBJECT_LIMIT, "The ELF object exceeds the size limit");
    Ok(bytes)
}

// r[impl linux_model.elf]
pub(super) fn text(profile: Profile, bytes: &[u8]) -> Result<&[u8]> {
    ensure!(bytes.len() as u64 <= OBJECT_LIMIT, "The ELF object exceeds the size limit");
    let object::File::Elf64(file) = object::File::parse(bytes)? else {
        anyhow::bail!("The object must be ELF64");
    };
    let e = file.endian();
    let header = file.elf_header();
    ensure!(file.is_little_endian(), "The ELF object must be little-endian");
    ensure!(header.e_machine(e) == profile.machine(), "The ELF machine does not match the target");
    ensure!(header.e_type(e) == elf::ET_REL && header.e_entry(e) == 0
        && header.e_phnum(e) == 0 && header.e_phoff(e) == 0 && header.e_flags(e).0 == 0,
        "The ELF header is not a plain relocatable object for this target");
    let ident = header.e_ident();
    ensure!(matches!(ident.os_abi, elf::ELFOSABI_NONE | elf::ELFOSABI_GNU)
        && ident.abi_version == 0, "Unsupported ELF OS ABI");

    let text_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
    let mut text = None;
    let mut symtabs = 0;
    for section in file.sections() {
        let name = section.name()?;
        let raw = section.elf_section_header();
        let flags = raw.sh_flags(e);
        let kind = raw.sh_type(e);
        ensure!(!matches!(kind, elf::SHT_REL | elf::SHT_RELA | elf::SHT_RELR),
            "The ELF object contains relocations");
        ensure!(!matches!(kind, elf::SHT_DYNAMIC | elf::SHT_DYNSYM | elf::SHT_GROUP),
            "The ELF object contains dynamic or grouped sections");
        if kind == elf::SHT_SYMTAB { symtabs += 1; }
        if name == ".text" {
            ensure!(text.is_none() && kind == elf::SHT_PROGBITS && flags == text_flags
                && section.address() == 0 && section.align() >= profile.alignment() as u64
                && section.align().is_power_of_two(), "Invalid ELF .text section");
            let code = section.data()?;
            ensure!(!code.is_empty() && code.len() <= IMAGE_LIMIT && code.len() as u64 == section.size()
                && code.len().is_multiple_of(profile.alignment()), "Invalid ELF .text extent");
            text = Some((section.index(), code));
        } else {
            ensure!((flags & elf::SHF_EXECINSTR).0 == 0,
                "The ELF object contains a separate executable section");
            ensure!((flags & (elf::SHF_ALLOC | elf::SHF_TLS)).0 == 0 || section.size() == 0,
                "The ELF object contains separate runtime data");
        }
    }
    let (text_index, code) = text.context("The ELF object contains no .text section")?;
    ensure!(symtabs == 1, "The ELF object must contain one symbol table");
    let mut entry = false;
    // The ELF iterator excludes the null symbol only.
    for symbol in file.symbols() {
        let name = symbol.name()?;
        let raw = symbol.elf_symbol();
        ensure!(!symbol.is_undefined(), "Undefined ELF symbol: {name}");
        if name == ENTRY {
            ensure!(!entry && raw.st_bind() == elf::STB_GLOBAL && raw.st_type() == elf::STT_FUNC
                && raw.st_other().0 == 0 && symbol.section_index() == Some(text_index)
                && symbol.address() == 0 && symbol.size() == code.len() as u64,
                "The ELF entry must be one global function that spans .text at offset zero");
            entry = true;
        } else {
            ensure!(raw.st_bind() == elf::STB_LOCAL && raw.st_type() != elf::STT_FUNC && !symbol.is_common(),
                "Additional ELF entry or external symbol: {name}");
            if symbol.section_index() == Some(text_index) {
                ensure!(symbol.address() <= code.len() as u64 && symbol.size() <= code.len() as u64 - symbol.address(),
                    "The ELF symbol is outside the callable image: {name}");
            }
        }
    }
    ensure!(entry, "The ELF object has no candidate function");
    Ok(code)
}

pub(super) fn exact(profile: Profile, object: &[u8], expected: &[u8]) -> Result<String> {
    let bytes = text(profile, object)?;
    ensure!(bytes == expected, "The entire ELF .text image differs from final.bin ({} bytes, SHA-256 {})",
        bytes.len(), super::super::digest(bytes));
    Ok(super::super::digest(bytes))
}
