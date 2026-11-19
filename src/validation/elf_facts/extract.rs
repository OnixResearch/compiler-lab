use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};
use std::mem::size_of;

use object::elf;
use object::endian::Endianness;
use object::read::SectionIndex;
use object::read::elf::{
    Dyn, FileHeader, ProgramHeader, Rel, Rela, SectionHeader, SectionTable, Sym, SymbolTable,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum FailureKind {
    Invalid,
    Unsupported,
    Exhausted,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct FactError {
    pub kind: FailureKind,
    pub detail: String,
}

pub(super) type FactResult<T> = Result<T, FactError>;

impl FactError {
    pub(super) fn invalid(detail: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::Invalid,
            detail: detail.into(),
        }
    }

    pub(super) fn unsupported(detail: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::Unsupported,
            detail: detail.into(),
        }
    }

    pub(super) fn exhausted(detail: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::Exhausted,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for FactError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:?}: {}", self.kind, self.detail)
    }
}

impl std::error::Error for FactError {}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Limits {
    pub max_files: usize,
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
    pub max_sections: usize,
    pub max_symbols: usize,
    pub max_relocations: usize,
    pub max_dynamic_entries: usize,
    pub max_string_bytes: usize,
    pub max_work: u64,
    pub max_output_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_files: 16,
            max_file_bytes: 16_777_216,
            max_total_bytes: 67_108_864,
            max_sections: 1024,
            max_symbols: 16_384,
            max_relocations: 16_384,
            max_dynamic_entries: 4096,
            max_string_bytes: 16_384,
            max_work: 1_000_000,
            max_output_bytes: 16_777_216,
        }
    }
}

impl Limits {
    pub(super) fn validate(&self) -> FactResult<()> {
        for (name, value, cap) in [
            ("max_files", self.max_files as u64, 32),
            ("max_file_bytes", self.max_file_bytes, 33_554_432),
            ("max_total_bytes", self.max_total_bytes, 134_217_728),
            ("max_sections", self.max_sections as u64, 8192),
            ("max_symbols", self.max_symbols as u64, 131_072),
            ("max_relocations", self.max_relocations as u64, 131_072),
            (
                "max_dynamic_entries",
                self.max_dynamic_entries as u64,
                32_768,
            ),
            ("max_string_bytes", self.max_string_bytes as u64, 1_048_576),
            ("max_work", self.max_work, 8_000_000),
            ("max_output_bytes", self.max_output_bytes, 67_108_864),
        ] {
            if value == 0 || value > cap {
                return Err(FactError::invalid(format!(
                    "{name} holds {value}, outside the bound of 1 to {cap}"
                )));
            }
        }
        if self.max_total_bytes < self.max_file_bytes {
            return Err(FactError::invalid(format!(
                "max_total_bytes {} is less than max_file_bytes {}",
                self.max_total_bytes, self.max_file_bytes
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct ArtifactFacts {
    pub class_bits: u8,
    pub endianness: String,
    pub machine: u16,
    pub object_type: u16,
    pub entry: u64,
    pub interpreter: Option<String>,
    pub dynamic_status: String,
    pub versions_status: String,
    pub dynamic_entries: Vec<DynamicFact>,
    pub sections: Vec<SectionFact>,
    pub symbols: Vec<SymbolFact>,
    pub relocations: Vec<RelocationFact>,
    pub work: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct DynamicFact {
    pub index: usize,
    pub tag: u32,
    pub value: u64,
    pub string: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct SectionFact {
    pub index: usize,
    pub name: String,
    pub section_type: u32,
    pub address: u64,
    pub size: u64,
    pub file_offset: u64,
    pub file_size: u64,
    pub flags: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct SymbolFact {
    pub table: String,
    pub index: usize,
    pub name: String,
    pub address: u64,
    pub size: u64,
    pub binding: u8,
    pub symbol_type: u8,
    pub visibility: u8,
    pub undefined: bool,
    pub section_index: u32,
    pub version: Option<String>,
    pub version_file: Option<String>,
    pub version_hidden: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct RelocationFact {
    pub section_index: usize,
    pub index: usize,
    pub target_section_index: u32,
    pub symbol_table_section_index: u32,
    pub offset: u64,
    pub relocation_type: u32,
    pub symbol_index: u32,
    pub addend: Option<i64>,
}

fn parsed<T>(result: object::read::Result<T>) -> FactResult<T> {
    result.map_err(|error| FactError::invalid(error.to_string()))
}

fn end(offset: u64, size: u64) -> FactResult<u64> {
    offset
        .checked_add(size)
        .ok_or_else(|| FactError::invalid("ELF range overflows"))
}

fn file_range(bytes: &[u8], offset: u64, size: u64) -> FactResult<&[u8]> {
    let finish = end(offset, size)?;
    if finish > bytes.len() as u64 {
        return Err(FactError::invalid("ELF file range exceeds the input"));
    }
    Ok(&bytes[offset as usize..finish as usize])
}

fn count(size: u64, entry_size: usize, cap: usize) -> FactResult<usize> {
    let entry_size = entry_size as u64;
    if !size.is_multiple_of(entry_size) {
        return Err(FactError::invalid("ELF table has a partial record"));
    }
    let records = size / entry_size;
    if records > cap as u64 {
        return Err(FactError::exhausted("ELF table exceeds its record limit"));
    }
    Ok(records as usize)
}

struct Budget<'a> {
    limits: &'a Limits,
    work: u64,
    retained_bytes: u64,
}

impl Budget<'_> {
    fn charge(&mut self, amount: u64) -> FactResult<()> {
        self.work = self
            .work
            .checked_add(amount)
            .ok_or_else(|| FactError::exhausted("ELF work count overflows"))?;
        if self.work > self.limits.max_work {
            return Err(FactError::exhausted("ELF work limit exceeded"));
        }
        Ok(())
    }

    fn string<'a>(&mut self, bytes: &'a [u8], offset: u64) -> FactResult<&'a str> {
        let offset = usize::try_from(offset)
            .map_err(|_| FactError::invalid("ELF string offset overflows"))?;
        let tail = bytes
            .get(offset..)
            .ok_or_else(|| FactError::invalid("ELF string offset exceeds its table"))?;
        for (length, byte) in tail.iter().enumerate() {
            self.charge(1)?;
            if length > self.limits.max_string_bytes {
                return Err(FactError::exhausted("ELF string limit exceeded"));
            }
            if *byte == 0 {
                self.charge(length as u64)?;
                return std::str::from_utf8(&tail[..length])
                    .map_err(|_| FactError::unsupported("ELF names require UTF-8"));
            }
        }
        Err(FactError::invalid("ELF string has no null terminator"))
    }

    fn own(&mut self, value: &str) -> FactResult<String> {
        self.charge(value.len() as u64)?;
        self.retained_bytes = self
            .retained_bytes
            .checked_add(value.len() as u64)
            .ok_or_else(|| FactError::exhausted("ELF retained string count overflows"))?;
        if self.retained_bytes > self.limits.max_output_bytes {
            return Err(FactError::exhausted(
                "ELF retained strings exceed the output limit",
            ));
        }
        Ok(value.to_owned())
    }

    fn owned_string(&mut self, bytes: &[u8], offset: u64) -> FactResult<String> {
        let value = self.string(bytes, offset)?;
        self.own(value)
    }
}

struct OutputCount {
    bytes: u64,
    cap: u64,
}

impl Write for OutputCount {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes = self
            .bytes
            .checked_add(bytes.len() as u64)
            .filter(|value| *value <= self.cap)
            .ok_or_else(|| io::Error::other("ELF output limit exceeded"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn extract(bytes: &[u8], limits: &Limits) -> FactResult<ArtifactFacts> {
    limits.validate()?;
    if bytes.len() as u64 > limits.max_file_bytes {
        return Err(FactError::exhausted(
            "ELF input exceeds the file byte limit",
        ));
    }
    if bytes.len() < 16 {
        return Err(FactError::invalid("ELF identification is truncated"));
    }
    if &bytes[..4] != b"\x7fELF" {
        return Err(FactError::unsupported("Input format is not ELF"));
    }
    if !matches!(bytes[5], 1 | 2) || bytes[6] != 1 {
        return Err(FactError::unsupported(
            "ELF encoding or version is unsupported",
        ));
    }
    match bytes[4] {
        1 => extract_class::<elf::FileHeader32<Endianness>>(bytes, limits),
        2 => extract_class::<elf::FileHeader64<Endianness>>(bytes, limits),
        _ => Err(FactError::unsupported("ELF class is unsupported")),
    }
}

fn string_section<'a, E: FileHeader>(
    sections: &SectionTable<'a, E>,
    endian: E::Endian,
    bytes: &'a [u8],
    index: u32,
) -> FactResult<&'a [u8]> {
    let section = parsed(sections.section(SectionIndex(index as usize)))?;
    if section.sh_type(endian) != elf::SHT_STRTAB {
        return Err(FactError::invalid(
            "ELF string table has the wrong section type",
        ));
    }
    if section.sh_flags(endian).contains(elf::SHF_COMPRESSED) {
        return Err(FactError::unsupported(
            "Compressed ELF fact tables are unsupported",
        ));
    }
    let data = parsed(section.data(endian, bytes))?;
    if data.first() != Some(&0) || data.last() != Some(&0) {
        return Err(FactError::invalid(
            "ELF string table lacks boundary null bytes",
        ));
    }
    Ok(data)
}

fn table_count<E: FileHeader>(
    section: &E::SectionHeader,
    endian: E::Endian,
    entry_size: usize,
    cap: usize,
) -> FactResult<usize> {
    if section.sh_entsize(endian).into() != entry_size as u64 {
        return Err(FactError::invalid("ELF table entry size is invalid"));
    }
    count(section.sh_size(endian).into(), entry_size, cap)
}

fn extract_class<E: FileHeader>(bytes: &[u8], limits: &Limits) -> FactResult<ArtifactFacts> {
    let header = parsed(E::parse(bytes))?;
    let endian = parsed(header.endian())?;
    if header.e_ehsize(endian) as usize != size_of::<E>() {
        return Err(FactError::invalid("ELF header size is invalid"));
    }
    if header.e_version(endian) != 1 {
        return Err(FactError::unsupported("ELF header version is unsupported"));
    }
    let section_count = parsed(header.shnum(endian, bytes))? as usize;
    if section_count > limits.max_sections {
        return Err(FactError::exhausted("ELF section limit exceeded"));
    }
    let program_count = parsed(header.phnum(endian, bytes))? as usize;
    let mut budget = Budget {
        limits,
        work: 0,
        retained_bytes: 0,
    };
    budget.charge(1)?;
    if section_count != 0 && header.e_shoff(endian).into() == 0 {
        return Err(FactError::invalid("ELF section count has no table offset"));
    }
    if program_count != 0 && header.e_phoff(endian).into() == 0 {
        return Err(FactError::invalid("ELF program count has no table offset"));
    }
    budget.charge(program_count as u64)?;
    let programs = parsed(header.program_headers(endian, bytes))?;
    budget.charge(section_count as u64)?;
    let raw_sections = parsed(header.section_headers(endian, bytes))?;
    // A missing section-name table is valid only when all name offsets are zero.
    let sections = if header.e_shstrndx(endian) == elf::SHN_UNDEF {
        SectionTable::<E>::new(raw_sections, Default::default())
    } else {
        parsed(header.sections(endian, bytes))?
    };
    let names = if header.e_shstrndx(endian) == elf::SHN_UNDEF {
        None
    } else {
        Some(string_section(
            &sections,
            endian,
            bytes,
            parsed(header.shstrndx(endian, bytes))?,
        )?)
    };
    let mut facts = ArtifactFacts {
        class_bits: if header.is_type_64() { 64 } else { 32 },
        endianness: if header.is_little_endian() {
            "little"
        } else {
            "big"
        }
        .to_owned(),
        machine: header.e_machine(endian).0,
        object_type: header.e_type(endian).0,
        entry: header.e_entry(endian).into(),
        interpreter: None,
        dynamic_status: "absent".to_owned(),
        versions_status: "absent".to_owned(),
        dynamic_entries: Vec::new(),
        sections: Vec::with_capacity(section_count),
        symbols: Vec::new(),
        relocations: Vec::new(),
        work: 0,
    };
    let mut dynamic_segment = None;
    for program in programs {
        // The budget includes the raw program-header scan.
        if program.p_type(endian) == elf::PT_NULL {
            continue;
        }
        let offset = program.p_offset(endian).into();
        let size = program.p_filesz(endian).into();
        let data = file_range(bytes, offset, size)?;
        end(
            program.p_vaddr(endian).into(),
            program.p_memsz(endian).into(),
        )?;
        if program.p_type(endian) == elf::PT_LOAD && size > program.p_memsz(endian).into() {
            return Err(FactError::invalid(
                "ELF load file size exceeds its memory size",
            ));
        }
        if program.p_type(endian) == elf::PT_INTERP {
            if facts.interpreter.is_some() {
                return Err(FactError::invalid("ELF has repeated interpreter segments"));
            }
            let value = budget.string(data, 0)?;
            if value.is_empty() || value.len().checked_add(1) != Some(data.len()) {
                return Err(FactError::invalid(
                    "ELF interpreter has an invalid terminator",
                ));
            }
            facts.interpreter = Some(budget.own(value)?);
        }
        if program.p_type(endian) == elf::PT_DYNAMIC
            && dynamic_segment.replace((offset, size)).is_some()
        {
            return Err(FactError::unsupported(
                "Multiple ELF dynamic segments are unsupported",
            ));
        }
    }
    if sections.is_empty() && dynamic_segment.is_some() {
        return Err(FactError::unsupported(
            "Sectionless dynamic ELF facts are unavailable in object 0.40.0",
        ));
    }
    let mut static_index = None;
    let mut dynamic_index = None;
    let mut dynamic_section_index = None;
    let mut versym_index = None;
    let mut verdef_index = None;
    let mut verneed_index = None;
    let mut total_symbols = 0usize;
    let mut total_relocations = 0usize;
    for (index, section) in sections.enumerate() {
        let section_type = section.sh_type(endian);
        let size = section.sh_size(endian).into();
        let offset = section.sh_offset(endian).into();
        let address = section.sh_addr(endian).into();
        end(address, size)?;
        // The null section stores extended header counts, not file contents.
        let file_size = if section_type == elf::SHT_NOBITS || section_type == elf::SHT_NULL {
            0
        } else {
            size
        };
        if file_size != 0 {
            file_range(bytes, offset, file_size)?;
        }
        let name = match names {
            Some(names) => budget.owned_string(names, section.sh_name(endian) as u64)?,
            None if section.sh_name(endian) == 0 => String::new(),
            None => return Err(FactError::invalid("ELF section names have no string table")),
        };
        facts.sections.push(SectionFact {
            index: index.0,
            name,
            section_type: section_type.0,
            address,
            size,
            file_offset: offset,
            file_size,
            flags: section.sh_flags(endian).0,
        });
        if matches!(
            section_type,
            elf::SHT_RELR
                | elf::SHT_CREL
                | elf::SHT_ANDROID_REL
                | elf::SHT_ANDROID_RELA
                | elf::SHT_ANDROID_RELR
        ) || (header.e_machine(endian) == elf::EM_AARCH64 && section_type.0 == 0x7000_0004)
        {
            return Err(FactError::unsupported(
                "ELF relocation encoding is unsupported",
            ));
        }
        if matches!(
            section_type,
            elf::SHT_SYMTAB
                | elf::SHT_DYNSYM
                | elf::SHT_DYNAMIC
                | elf::SHT_REL
                | elf::SHT_RELA
                | elf::SHT_SYMTAB_SHNDX
                | elf::SHT_GNU_VERSYM
                | elf::SHT_GNU_VERDEF
                | elf::SHT_GNU_VERNEED
        ) && section.sh_flags(endian).contains(elf::SHF_COMPRESSED)
        {
            return Err(FactError::unsupported(
                "Compressed ELF fact tables are unsupported",
            ));
        }
        match section_type {
            elf::SHT_SYMTAB | elf::SHT_DYNSYM => {
                let slot = if section_type == elf::SHT_SYMTAB {
                    &mut static_index
                } else {
                    &mut dynamic_index
                };
                if slot.replace(index).is_some() {
                    return Err(FactError::unsupported(
                        "Repeated ELF symbol table kinds cannot retain unique identities",
                    ));
                }
                let remaining = limits
                    .max_symbols
                    .checked_sub(total_symbols)
                    .ok_or_else(|| FactError::exhausted("ELF symbol limit exceeded"))?;
                let length = table_count::<E>(section, endian, size_of::<E::Sym>(), remaining)?;
                if length == 0 || section.sh_info(endian) as usize > length {
                    return Err(FactError::invalid("ELF symbol table has an invalid count"));
                }
                total_symbols += length;
            }
            elf::SHT_REL | elf::SHT_RELA => {
                let entry_size = if section_type == elf::SHT_REL {
                    size_of::<E::Rel>()
                } else {
                    size_of::<E::Rela>()
                };
                let remaining = limits
                    .max_relocations
                    .checked_sub(total_relocations)
                    .ok_or_else(|| FactError::exhausted("ELF relocation limit exceeded"))?;
                total_relocations += table_count::<E>(section, endian, entry_size, remaining)?;
            }
            elf::SHT_DYNAMIC => {
                unique_section(&mut dynamic_section_index, index)?;
                table_count::<E>(
                    section,
                    endian,
                    size_of::<E::Dyn>(),
                    limits.max_dynamic_entries,
                )?;
            }
            elf::SHT_GNU_VERSYM => unique_section(&mut versym_index, index)?,
            elf::SHT_GNU_VERDEF => unique_section(&mut verdef_index, index)?,
            elf::SHT_GNU_VERNEED => unique_section(&mut verneed_index, index)?,
            _ => {}
        }
    }
    if let Some((offset, size)) = dynamic_segment {
        let index = dynamic_section_index.ok_or_else(|| {
            FactError::unsupported("ELF dynamic segment has no supported section table")
        })?;
        let section = parsed(sections.section(index))?;
        if (
            section.sh_offset(endian).into(),
            section.sh_size(endian).into(),
        ) != (offset, size)
        {
            return Err(FactError::invalid(
                "ELF dynamic section and segment disagree",
            ));
        }
    }
    let versions = read_versions::<E>(
        &sections,
        endian,
        bytes,
        verdef_index,
        verneed_index,
        &mut budget,
    )?;
    let versyms = if let Some(index) = versym_index {
        let section = parsed(sections.section(index))?;
        let length = table_count::<E>(
            section,
            endian,
            size_of::<elf::Versym<E::Endian>>(),
            limits.max_symbols,
        )?;
        let linked = dynamic_index
            .ok_or_else(|| FactError::invalid("ELF symbol versions have no dynamic symbols"))?;
        if section.sh_link(endian) as usize != linked.0 {
            return Err(FactError::invalid(
                "ELF version table links to the wrong symbol table",
            ));
        }
        let symbols = parsed(sections.section(linked))?;
        if length != table_count::<E>(symbols, endian, size_of::<E::Sym>(), limits.max_symbols)? {
            return Err(FactError::invalid("ELF version and symbol counts disagree"));
        }
        let (values, _) = parsed(section.gnu_versym(endian, bytes))?
            .ok_or_else(|| FactError::invalid("ELF version table is missing"))?;
        Some(values)
    } else {
        if verdef_index.is_some() || verneed_index.is_some() {
            return Err(FactError::invalid(
                "ELF version definitions have no symbol version table",
            ));
        }
        None
    };
    if versyms.is_some() {
        facts.versions_status = "present".to_owned();
    }
    let mut symbol_counts = BTreeMap::new();
    // Charge each raw symbol and both table-kind visits before allocation.
    budget.charge(total_symbols as u64)?;
    budget.charge(2)?;
    facts.symbols.reserve(total_symbols);
    for (kind, index) in [("static", static_index), ("dynamic", dynamic_index)] {
        let Some(index) = index else { continue };
        let section = parsed(sections.section(index))?;
        let strings = string_section(&sections, endian, bytes, section.sh_link(endian))?;
        // SymbolTable::parse scans section headers for extended symbol indices.
        budget.charge(sections.len() as u64)?;
        let table = parsed(SymbolTable::<E>::parse(
            endian, bytes, &sections, index, section,
        ))?;
        symbol_counts.insert(index.0, table.len());
        for (symbol_index, symbol) in table.enumerate() {
            if symbol_index.0 == 0
                && (symbol.st_name(endian) != 0
                    || symbol.st_info().0 != 0
                    || symbol.st_other().0 != 0
                    || symbol.st_shndx(endian) != elf::SHN_UNDEF
                    || symbol.st_value(endian).into() != 0
                    || symbol.st_size(endian).into() != 0)
            {
                return Err(FactError::invalid("ELF symbol table lacks its null symbol"));
            }
            let raw_section = symbol.st_shndx(endian);
            let section_index = if raw_section == elf::SHN_XINDEX {
                table
                    .shndx(endian, symbol_index)
                    .ok_or_else(|| FactError::invalid("ELF extended symbol index is missing"))?
            } else {
                raw_section.0 as u32
            };
            if (raw_section.index().is_some() || raw_section == elf::SHN_XINDEX)
                && section_index as usize >= sections.len()
            {
                return Err(FactError::invalid(
                    "ELF symbol section index exceeds the section count",
                ));
            }
            let (version, version_file, version_hidden) = if kind == "dynamic" {
                if let Some(values) = versyms {
                    budget.charge(1)?;
                    let version_index = values[symbol_index.0].0.get(endian);
                    let version = if version_index.index().is_special() {
                        None
                    } else {
                        Some(versions.get(&version_index.index().0).ok_or_else(|| {
                            FactError::invalid("ELF symbol version index is undefined")
                        })?)
                    };
                    let name = version.map(|value| budget.own(value.name)).transpose()?;
                    let file = version
                        .and_then(|value| value.file)
                        .map(|value| budget.own(value))
                        .transpose()?;
                    (name, file, version_index.is_hidden())
                } else {
                    (None, None, false)
                }
            } else {
                (None, None, false)
            };
            end(
                symbol.st_value(endian).into(),
                symbol.st_size(endian).into(),
            )?;
            facts.symbols.push(SymbolFact {
                table: budget.own(kind)?,
                index: symbol_index.0,
                name: budget.owned_string(strings, symbol.st_name(endian) as u64)?,
                address: symbol.st_value(endian).into(),
                size: symbol.st_size(endian).into(),
                binding: symbol.st_bind().0,
                symbol_type: symbol.st_type().0,
                visibility: symbol.st_visibility().0,
                undefined: section_index == 0,
                section_index,
                version,
                version_file,
                version_hidden,
            });
        }
    }
    validate_shndx::<E>(&sections, endian, bytes, &symbol_counts, &mut budget)?;
    if let Some(index) = dynamic_section_index {
        let section = parsed(sections.section(index))?;
        let length = table_count::<E>(
            section,
            endian,
            size_of::<E::Dyn>(),
            limits.max_dynamic_entries,
        )?;
        let strings = string_section(&sections, endian, bytes, section.sh_link(endian))?;
        let (entries, _) = parsed(section.dynamic(endian, bytes))?
            .ok_or_else(|| FactError::invalid("ELF dynamic table is missing"))?;
        budget.charge(length as u64)?;
        facts.dynamic_entries.reserve(length);
        let mut terminated = false;
        for (index, entry) in entries.iter().enumerate() {
            let raw_tag = entry.d_tag(endian);
            let tag = u32::try_from(raw_tag.0).map_err(|_| {
                FactError::unsupported("ELF dynamic tag does not fit the fact schema")
            })?;
            if terminated && raw_tag != elf::DT_NULL {
                return Err(FactError::invalid(
                    "ELF dynamic records follow the null terminator",
                ));
            }
            if raw_tag == elf::DT_NULL {
                terminated = true;
            }
            if matches!(
                raw_tag,
                elf::DT_RELR
                    | elf::DT_RELRSZ
                    | elf::DT_RELRENT
                    | elf::DT_ANDROID_REL
                    | elf::DT_ANDROID_RELSZ
                    | elf::DT_ANDROID_RELA
                    | elf::DT_ANDROID_RELASZ
                    | elf::DT_ANDROID_RELR
                    | elf::DT_ANDROID_RELRSZ
                    | elf::DT_ANDROID_RELRENT
                    | elf::DT_GNU_CONFLICT
            ) || (header.e_machine(endian) == elf::EM_AARCH64
                && matches!(tag, 0x7000_0011..=0x7000_0013))
            {
                return Err(FactError::unsupported(
                    "ELF dynamic relocation encoding is unsupported",
                ));
            }
            let value = entry.d_val(endian).into();
            let string = if entry.is_string(endian)
                || matches!(raw_tag, elf::DT_CONFIG | elf::DT_DEPAUDIT | elf::DT_AUDIT)
            {
                Some(budget.owned_string(strings, value)?)
            } else {
                None
            };
            facts.dynamic_entries.push(DynamicFact {
                index,
                tag,
                value,
                string,
            });
        }
        if !terminated {
            return Err(FactError::invalid(
                "ELF dynamic table has no null terminator",
            ));
        }
        facts.dynamic_status = "present".to_owned();
        validate_dynamic::<E>(
            &sections,
            endian,
            &facts.dynamic_entries,
            section.sh_link(endian),
            &mut budget,
        )?;
    }
    // Charge the section scan and all raw relocation records before allocation.
    budget.charge(sections.len() as u64)?;
    budget.charge(total_relocations as u64)?;
    facts.relocations.reserve(total_relocations);
    for (section_index, section) in sections.enumerate() {
        let section_type = section.sh_type(endian);
        if section_type != elf::SHT_REL && section_type != elf::SHT_RELA {
            continue;
        }
        let link = section.sh_link(endian);
        let target = section.sh_info(endian);
        if target as usize >= sections.len() {
            return Err(FactError::invalid(
                "ELF relocation target exceeds the section count",
            ));
        }
        let symbol_count = if link == 0 {
            0
        } else {
            *symbol_counts.get(&(link as usize)).ok_or_else(|| {
                FactError::invalid("ELF relocation has an invalid symbol table link")
            })?
        };
        if section_type == elf::SHT_REL {
            if header.is_mips64el(endian) {
                return Err(FactError::unsupported(
                    "MIPS64 little-endian REL encoding is unsupported",
                ));
            }
            let records = parsed(section.data_as_array::<E::Rel, _>(endian, bytes))?;
            for (index, record) in records.iter().enumerate() {
                let symbol_index = record.r_sym(endian);
                validate_relocation_symbol(symbol_index, symbol_count)?;
                facts.relocations.push(RelocationFact {
                    section_index: section_index.0,
                    index,
                    target_section_index: target,
                    symbol_table_section_index: link,
                    offset: record.r_offset(endian).into(),
                    relocation_type: record.r_type(endian).0,
                    symbol_index,
                    addend: None,
                });
            }
        } else {
            let records = parsed(section.data_as_array::<E::Rela, _>(endian, bytes))?;
            for (index, record) in records.iter().enumerate() {
                let symbol_index = record.r_sym(endian, header.is_mips64el(endian));
                validate_relocation_symbol(symbol_index, symbol_count)?;
                facts.relocations.push(RelocationFact {
                    section_index: section_index.0,
                    index,
                    target_section_index: target,
                    symbol_table_section_index: link,
                    offset: record.r_offset(endian).into(),
                    relocation_type: record.r_type(endian, header.is_mips64el(endian)).0,
                    symbol_index,
                    addend: Some(record.r_addend(endian).into()),
                });
            }
        }
    }
    // Serialization traverses each retained record once.
    budget.charge(facts.sections.len() as u64)?;
    budget.charge(facts.symbols.len() as u64)?;
    budget.charge(facts.relocations.len() as u64)?;
    budget.charge(facts.dynamic_entries.len() as u64)?;
    facts.work = budget.work;
    let mut output = OutputCount {
        bytes: 0,
        cap: limits.max_output_bytes,
    };
    serde_json::to_writer(&mut output, &facts)
        .map_err(|_| FactError::exhausted("ELF fact output limit exceeded"))?;
    Ok(facts)
}

fn unique_section(slot: &mut Option<SectionIndex>, index: SectionIndex) -> FactResult<()> {
    if slot.replace(index).is_some() {
        return Err(FactError::unsupported(
            "Repeated ELF fact table sections are unsupported",
        ));
    }
    Ok(())
}

fn validate_relocation_symbol(index: u32, symbol_count: usize) -> FactResult<()> {
    if index != 0 && index as usize >= symbol_count {
        return Err(FactError::invalid(
            "ELF relocation symbol index exceeds its table",
        ));
    }
    Ok(())
}

fn validate_shndx<E: FileHeader>(
    sections: &SectionTable<'_, E>,
    endian: E::Endian,
    bytes: &[u8],
    symbol_counts: &BTreeMap<usize, usize>,
    budget: &mut Budget<'_>,
) -> FactResult<()> {
    let mut linked = Vec::new();
    for section in sections.iter() {
        budget.charge(1)?;
        if section.sh_type(endian) != elf::SHT_SYMTAB_SHNDX {
            continue;
        }
        let link = section.sh_link(endian) as usize;
        let symbols = symbol_counts.get(&link).ok_or_else(|| {
            FactError::invalid("ELF extended indices have an invalid symbol table link")
        })?;
        if linked.contains(&link) {
            return Err(FactError::invalid(
                "ELF has repeated extended symbol index tables",
            ));
        }
        linked.push(link);
        let length = table_count::<E>(section, endian, 4, budget.limits.max_symbols)?;
        if length != *symbols {
            return Err(FactError::invalid(
                "ELF extended index and symbol counts disagree",
            ));
        }
        // The reader must also reject bad alignment before any index lookup.
        parsed(section.data_as_array::<object::endian::U32<E::Endian>, _>(endian, bytes))?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Version<'a> {
    name: &'a str,
    file: Option<&'a str>,
}

fn chain_record(
    offset: u64,
    size: u64,
    header_size: usize,
    auxiliary: u32,
    count: u16,
    next: u32,
) -> FactResult<(u64, u64)> {
    let header_end = end(offset, header_size as u64)?;
    let record_end = if next == 0 {
        size
    } else {
        end(offset, next as u64)?
    };
    let auxiliary = end(offset, auxiliary as u64)?;
    if header_end > record_end
        || record_end > size
        || auxiliary < header_end
        || auxiliary >= record_end
        || count == 0
    {
        return Err(FactError::invalid(
            "ELF version record has an invalid range or count",
        ));
    }
    Ok((auxiliary, record_end))
}

fn chain_aux(offset: u64, record_end: u64, size: usize, next: u32, last: bool) -> FactResult<u64> {
    let finish = end(offset, size as u64)?;
    if finish > record_end || (last && next != 0) || (!last && (next as usize) < size) {
        return Err(FactError::invalid(
            "ELF version auxiliary chain is malformed",
        ));
    }
    let following = end(offset, next as u64)?;
    if following > record_end {
        return Err(FactError::invalid(
            "ELF version auxiliary offset exceeds its record",
        ));
    }
    Ok(following)
}

fn read_versions<'a, E: FileHeader>(
    sections: &SectionTable<'a, E>,
    endian: E::Endian,
    bytes: &'a [u8],
    definitions: Option<SectionIndex>,
    requirements: Option<SectionIndex>,
    budget: &mut Budget<'_>,
) -> FactResult<BTreeMap<u16, Version<'a>>> {
    let mut versions = BTreeMap::new();
    if let Some(index) = definitions {
        let section = parsed(sections.section(index))?;
        let strings = string_section(sections, endian, bytes, section.sh_link(endian))?;
        let (mut iterator, _) = parsed(section.gnu_verdef(endian, bytes))?
            .ok_or_else(|| FactError::invalid("ELF version definitions are missing"))?;
        let mut offset = 0u64;
        let mut parents = 0u32;
        loop {
            budget.charge(1)?;
            let Some((record, mut auxiliary)) = parsed(iterator.next())? else {
                break;
            };
            parents = parents
                .checked_add(1)
                .ok_or_else(|| FactError::invalid("ELF version count overflows"))?;
            if record.vd_version.get(endian) != elf::VER_DEF_CURRENT {
                return Err(FactError::unsupported(
                    "ELF version definition revision is unsupported",
                ));
            }
            let count = record.vd_cnt.get(endian);
            let next = record.vd_next.get(endian);
            let (mut aux_offset, record_end) = chain_record(
                offset,
                section.sh_size(endian).into(),
                size_of::<elf::Verdef<E::Endian>>(),
                record.vd_aux.get(endian),
                count,
                next,
            )?;
            let mut name = None;
            for index in 0..count {
                budget.charge(1)?;
                let aux = parsed(auxiliary.next())?.ok_or_else(|| {
                    FactError::invalid("ELF version definition auxiliary record is missing")
                })?;
                aux_offset = chain_aux(
                    aux_offset,
                    record_end,
                    size_of::<elf::Verdaux<E::Endian>>(),
                    aux.vda_next.get(endian),
                    index + 1 == count,
                )?;
                let value = budget.string(strings, aux.vda_name.get(endian) as u64)?;
                if index == 0 {
                    name = Some(value);
                }
            }
            let version_index = record.vd_ndx.get(endian);
            let base = record.vd_flags.get(endian).contains(elf::VER_FLG_BASE);
            if version_index.0 >= 0x8000
                || (base && version_index != elf::VER_NDX_GLOBAL)
                || (!base && version_index.is_special())
            {
                return Err(FactError::invalid(
                    "ELF version definition index is invalid",
                ));
            }
            insert_version(
                &mut versions,
                version_index.0,
                Version {
                    name: name
                        .ok_or_else(|| FactError::invalid("ELF version definition has no name"))?,
                    file: None,
                },
            )?;
            if (next == 0) != (parents == section.sh_info(endian)) {
                return Err(FactError::invalid(
                    "ELF version definition count disagrees with its chain",
                ));
            }
            offset = end(offset, next as u64)?;
        }
        if parents != section.sh_info(endian) || parents == 0 {
            return Err(FactError::invalid(
                "ELF version definition count is invalid",
            ));
        }
    }
    if let Some(index) = requirements {
        let section = parsed(sections.section(index))?;
        let strings = string_section(sections, endian, bytes, section.sh_link(endian))?;
        let (mut iterator, _) = parsed(section.gnu_verneed(endian, bytes))?
            .ok_or_else(|| FactError::invalid("ELF version requirements are missing"))?;
        let mut offset = 0u64;
        let mut parents = 0u32;
        loop {
            budget.charge(1)?;
            let Some((record, mut auxiliary)) = parsed(iterator.next())? else {
                break;
            };
            parents = parents
                .checked_add(1)
                .ok_or_else(|| FactError::invalid("ELF version count overflows"))?;
            if record.vn_version.get(endian) != elf::VER_NEED_CURRENT {
                return Err(FactError::unsupported(
                    "ELF version requirement revision is unsupported",
                ));
            }
            let file = budget.string(strings, record.vn_file.get(endian) as u64)?;
            let count = record.vn_cnt.get(endian);
            let next = record.vn_next.get(endian);
            let (mut aux_offset, record_end) = chain_record(
                offset,
                section.sh_size(endian).into(),
                size_of::<elf::Verneed<E::Endian>>(),
                record.vn_aux.get(endian),
                count,
                next,
            )?;
            for index in 0..count {
                budget.charge(1)?;
                let aux = parsed(auxiliary.next())?.ok_or_else(|| {
                    FactError::invalid("ELF version requirement auxiliary record is missing")
                })?;
                aux_offset = chain_aux(
                    aux_offset,
                    record_end,
                    size_of::<elf::Vernaux<E::Endian>>(),
                    aux.vna_next.get(endian),
                    index + 1 == count,
                )?;
                let name = budget.string(strings, aux.vna_name.get(endian) as u64)?;
                let version_index = aux.vna_other(endian).index();
                if version_index.is_special() {
                    return Err(FactError::invalid(
                        "ELF version requirement index is invalid",
                    ));
                }
                insert_version(
                    &mut versions,
                    version_index.0,
                    Version {
                        name,
                        file: Some(file),
                    },
                )?;
            }
            if (next == 0) != (parents == section.sh_info(endian)) {
                return Err(FactError::invalid(
                    "ELF version requirement count disagrees with its chain",
                ));
            }
            offset = end(offset, next as u64)?;
        }
        if parents != section.sh_info(endian) || parents == 0 {
            return Err(FactError::invalid(
                "ELF version requirement count is invalid",
            ));
        }
    }
    Ok(versions)
}

fn insert_version<'a>(
    versions: &mut BTreeMap<u16, Version<'a>>,
    index: u16,
    version: Version<'a>,
) -> FactResult<()> {
    if versions.insert(index, version).is_some() {
        return Err(FactError::invalid("ELF has repeated version indices"));
    }
    Ok(())
}

fn dynamic_value(
    entries: &[DynamicFact],
    tag: elf::DynamicTag,
    budget: &mut Budget<'_>,
) -> FactResult<Option<u64>> {
    let mut result = None;
    for entry in entries {
        budget.charge(1)?;
        if entry.tag as i64 == tag.0 && result.replace(entry.value).is_some() {
            return Err(FactError::invalid(
                "ELF has a repeated dynamic table descriptor",
            ));
        }
    }
    Ok(result)
}

fn dynamic_section<E: FileHeader>(
    sections: &SectionTable<'_, E>,
    endian: E::Endian,
    address: u64,
    section_type: elf::SectionType,
    budget: &mut Budget<'_>,
) -> FactResult<SectionIndex> {
    let mut found = None;
    for (index, section) in sections.enumerate() {
        budget.charge(1)?;
        if section.sh_type(endian) == section_type
            && section.sh_addr(endian).into() == address
            && found.replace(index).is_some()
        {
            return Err(FactError::invalid(
                "ELF dynamic address has repeated section matches",
            ));
        }
    }
    found.ok_or_else(|| {
        FactError::unsupported("ELF dynamic table has no supported section representation")
    })
}

fn dynamic_relocations<E: FileHeader>(
    sections: &SectionTable<'_, E>,
    endian: E::Endian,
    address: u64,
    size: u64,
    section_type: elf::SectionType,
    entry_size: usize,
    budget: &mut Budget<'_>,
) -> FactResult<()> {
    count(size, entry_size, budget.limits.max_relocations)?;
    let finish = end(address, size)?;
    let mut current = address;
    while current < finish {
        budget.charge(1)?;
        let index = dynamic_section::<E>(sections, endian, current, section_type, budget)?;
        let section = parsed(sections.section(index))?;
        let section_size = section.sh_size(endian).into();
        if section_size == 0 {
            return Err(FactError::invalid(
                "ELF dynamic relocation section is empty",
            ));
        }
        current = end(current, section_size)?;
        if current > finish {
            return Err(FactError::unsupported(
                "Partial dynamic relocation sections are unsupported",
            ));
        }
    }
    Ok(())
}

fn validate_dynamic<E: FileHeader>(
    sections: &SectionTable<'_, E>,
    endian: E::Endian,
    entries: &[DynamicFact],
    string_index: u32,
    budget: &mut Budget<'_>,
) -> FactResult<()> {
    for (address_tag, detail_tag) in [
        (elf::DT_SYMTAB, elf::DT_SYMENT),
        (elf::DT_STRTAB, elf::DT_STRSZ),
        (elf::DT_VERDEF, elf::DT_VERDEFNUM),
        (elf::DT_VERNEED, elf::DT_VERNEEDNUM),
    ] {
        budget.charge(1)?;
        if dynamic_value(entries, address_tag, budget)?.is_some()
            != dynamic_value(entries, detail_tag, budget)?.is_some()
        {
            return Err(FactError::invalid(
                "ELF dynamic table descriptor is incomplete",
            ));
        }
    }
    for (tag, section_type, entry_size) in [
        (elf::DT_SYMTAB, elf::SHT_DYNSYM, Some(size_of::<E::Sym>())),
        (elf::DT_STRTAB, elf::SHT_STRTAB, None),
        (elf::DT_VERSYM, elf::SHT_GNU_VERSYM, None),
        (elf::DT_VERDEF, elf::SHT_GNU_VERDEF, None),
        (elf::DT_VERNEED, elf::SHT_GNU_VERNEED, None),
        (elf::DT_SYMTAB_SHNDX, elf::SHT_SYMTAB_SHNDX, None),
    ] {
        budget.charge(1)?;
        if let Some(address) = dynamic_value(entries, tag, budget)? {
            let index = dynamic_section::<E>(sections, endian, address, section_type, budget)?;
            let section = parsed(sections.section(index))?;
            if tag == elf::DT_STRTAB {
                let size = dynamic_value(entries, elf::DT_STRSZ, budget)?
                    .ok_or_else(|| FactError::invalid("ELF dynamic string size is missing"))?;
                if index.0 != string_index as usize || size != section.sh_size(endian).into() {
                    return Err(FactError::invalid(
                        "ELF dynamic string descriptors disagree",
                    ));
                }
            }
            if let Some(entry_size) = entry_size {
                if dynamic_value(entries, elf::DT_SYMENT, budget)? != Some(entry_size as u64) {
                    return Err(FactError::invalid(
                        "ELF dynamic symbol entry size is invalid",
                    ));
                }
                if section.sh_link(endian) != string_index {
                    return Err(FactError::invalid(
                        "ELF dynamic symbols use a different string table",
                    ));
                }
            }
            if tag == elf::DT_VERDEF || tag == elf::DT_VERNEED {
                let count_tag = if tag == elf::DT_VERDEF {
                    elf::DT_VERDEFNUM
                } else {
                    elf::DT_VERNEEDNUM
                };
                if dynamic_value(entries, count_tag, budget)?
                    != Some(section.sh_info(endian) as u64)
                {
                    return Err(FactError::invalid(
                        "ELF dynamic version count disagrees with its section",
                    ));
                }
            }
        }
    }
    for (address_tag, size_tag, entry_tag, section_type, entry_size) in [
        (
            elf::DT_REL,
            elf::DT_RELSZ,
            elf::DT_RELENT,
            elf::SHT_REL,
            size_of::<E::Rel>(),
        ),
        (
            elf::DT_RELA,
            elf::DT_RELASZ,
            elf::DT_RELAENT,
            elf::SHT_RELA,
            size_of::<E::Rela>(),
        ),
    ] {
        budget.charge(1)?;
        let address = dynamic_value(entries, address_tag, budget)?;
        let size = dynamic_value(entries, size_tag, budget)?;
        let entry = dynamic_value(entries, entry_tag, budget)?;
        if address.is_some() || size.is_some() {
            let address = address
                .ok_or_else(|| FactError::invalid("ELF dynamic relocation address is missing"))?;
            let size =
                size.ok_or_else(|| FactError::invalid("ELF dynamic relocation size is missing"))?;
            if entry != Some(entry_size as u64) {
                return Err(FactError::invalid(
                    "ELF dynamic relocation entry size is invalid",
                ));
            }
            dynamic_relocations::<E>(
                sections,
                endian,
                address,
                size,
                section_type,
                entry_size,
                budget,
            )?;
        }
    }
    let address = dynamic_value(entries, elf::DT_JMPREL, budget)?;
    let size = dynamic_value(entries, elf::DT_PLTRELSZ, budget)?;
    let encoding = dynamic_value(entries, elf::DT_PLTREL, budget)?;
    if address.is_some() || size.is_some() || encoding.is_some() {
        let address =
            address.ok_or_else(|| FactError::invalid("ELF PLT relocation address is missing"))?;
        let size = size.ok_or_else(|| FactError::invalid("ELF PLT relocation size is missing"))?;
        let (section_type, entry_size) = match encoding {
            Some(value) if value == elf::DT_REL.0 as u64 => (elf::SHT_REL, size_of::<E::Rel>()),
            Some(value) if value == elf::DT_RELA.0 as u64 => (elf::SHT_RELA, size_of::<E::Rela>()),
            Some(_) => {
                return Err(FactError::unsupported(
                    "ELF PLT relocation encoding is unsupported",
                ));
            }
            None => return Err(FactError::invalid("ELF PLT relocation encoding is missing")),
        };
        dynamic_relocations::<E>(
            sections,
            endian,
            address,
            size,
            section_type,
            entry_size,
            budget,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_elf64() -> Vec<u8> {
        let mut bytes = vec![0u8; 64];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16..18].copy_from_slice(&1u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&183u16.to_le_bytes());
        bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
        bytes[52..54].copy_from_slice(&64u16.to_le_bytes());
        bytes
    }

    #[test]
    fn limits_reject_zero_caps_and_inconsistent_bytes() {
        let mut limits = Limits {
            max_work: 0,
            ..Limits::default()
        };
        assert_eq!(limits.validate().unwrap_err().kind, FailureKind::Invalid);
        limits.max_work = 8_000_001;
        assert_eq!(limits.validate().unwrap_err().kind, FailureKind::Invalid);
        limits.max_work = 1;
        limits.max_total_bytes = limits.max_file_bytes - 1;
        assert_eq!(limits.validate().unwrap_err().kind, FailureKind::Invalid);
    }

    #[test]
    fn range_and_partial_table_errors_are_invalid() {
        assert_eq!(end(u64::MAX, 1).unwrap_err().kind, FailureKind::Invalid);
        assert_eq!(
            file_range(&[0; 4], 3, 2).unwrap_err().kind,
            FailureKind::Invalid
        );
        assert_eq!(count(25, 24, 10).unwrap_err().kind, FailureKind::Invalid);
        assert_eq!(count(48, 24, 1).unwrap_err().kind, FailureKind::Exhausted);
    }

    #[test]
    fn malformed_unsupported_and_exhausted_inputs_are_distinct() {
        let limits = Limits::default();
        assert_eq!(
            extract(b"\x7fELF", &limits).unwrap_err().kind,
            FailureKind::Invalid
        );
        let mut bytes = empty_elf64();
        bytes[4] = 3;
        assert_eq!(
            extract(&bytes, &limits).unwrap_err().kind,
            FailureKind::Unsupported
        );
        let mut limits = limits;
        limits.max_file_bytes = 32;
        assert_eq!(
            extract(&empty_elf64(), &limits).unwrap_err().kind,
            FailureKind::Exhausted
        );
    }

    #[test]
    fn absent_tables_are_confirmed_and_output_is_bounded() {
        let bytes = empty_elf64();
        let facts = extract(&bytes, &Limits::default()).unwrap();
        assert_eq!(facts.dynamic_status, "absent");
        assert_eq!(facts.versions_status, "absent");
        assert_eq!(facts.class_bits, 64);
        assert_eq!(facts.machine, 183);
        let mut limits = Limits {
            max_output_bytes: 1,
            ..Limits::default()
        };
        assert_eq!(
            extract(&bytes, &limits).unwrap_err().kind,
            FailureKind::Exhausted
        );
        limits = Limits {
            max_work: 1,
            ..Limits::default()
        };
        assert_eq!(
            extract(&bytes, &limits).unwrap_err().kind,
            FailureKind::Exhausted
        );
    }

    #[test]
    fn strings_require_utf8_termination_and_exact_limits() {
        let limits = Limits {
            max_string_bytes: 2,
            ..Limits::default()
        };
        let mut budget = Budget {
            limits: &limits,
            work: 0,
            retained_bytes: 0,
        };
        assert_eq!(budget.string(b"ab\0", 0).unwrap(), "ab");
        assert_eq!(
            budget.string(b"abc\0", 0).unwrap_err().kind,
            FailureKind::Exhausted
        );
        assert_eq!(
            budget.string(b"ab", 0).unwrap_err().kind,
            FailureKind::Invalid
        );
        assert_eq!(
            budget.string(b"\xff\0", 0).unwrap_err().kind,
            FailureKind::Unsupported
        );
    }

    #[test]
    fn sectionless_dynamic_data_is_not_an_empty_success() {
        let mut bytes = empty_elf64();
        bytes[32..40].copy_from_slice(&64u64.to_le_bytes());
        bytes[54..56].copy_from_slice(&56u16.to_le_bytes());
        bytes[56..58].copy_from_slice(&1u16.to_le_bytes());
        bytes.resize(120, 0);
        bytes[64..68].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(
            extract(&bytes, &Limits::default()).unwrap_err().kind,
            FailureKind::Unsupported
        );
    }

    #[test]
    fn malformed_version_chains_do_not_repeat_auxiliary_records() {
        assert!(chain_record(0, 32, 20, 20, 1, 0).is_ok());
        assert_eq!(
            chain_record(0, 32, 20, 1, 1, 0).unwrap_err().kind,
            FailureKind::Invalid
        );
        assert_eq!(
            chain_aux(20, 32, 8, 0, false).unwrap_err().kind,
            FailureKind::Invalid
        );
        assert_eq!(
            chain_aux(28, 32, 8, 0, true).unwrap_err().kind,
            FailureKind::Invalid
        );
    }

    fn section64(bytes: &mut [u8], index: usize, fields: (u32, u64, u64, u32, u32, u64)) {
        let (kind, offset, size, link, info, entry_size) = fields;
        let start = 64 + index * 64;
        bytes[start + 4..start + 8].copy_from_slice(&kind.to_le_bytes());
        bytes[start + 24..start + 32].copy_from_slice(&offset.to_le_bytes());
        bytes[start + 32..start + 40].copy_from_slice(&size.to_le_bytes());
        bytes[start + 40..start + 44].copy_from_slice(&link.to_le_bytes());
        bytes[start + 44..start + 48].copy_from_slice(&info.to_le_bytes());
        bytes[start + 56..start + 64].copy_from_slice(&entry_size.to_le_bytes());
    }

    fn versioned_relocation_elf64() -> Vec<u8> {
        let mut bytes = empty_elf64();
        bytes.resize(584, 0);
        bytes[40..48].copy_from_slice(&64u64.to_le_bytes());
        bytes[58..60].copy_from_slice(&64u16.to_le_bytes());
        bytes[60..62].copy_from_slice(&6u16.to_le_bytes());
        section64(&mut bytes, 1, (3, 448, 19, 0, 0, 0));
        section64(&mut bytes, 2, (11, 472, 48, 1, 1, 24));
        section64(&mut bytes, 3, (0x6fff_ffff, 520, 4, 2, 0, 2));
        section64(&mut bytes, 4, (0x6fff_fffe, 524, 32, 1, 1, 0));
        section64(&mut bytes, 5, (4, 560, 24, 2, 0, 24));
        bytes[448..467].copy_from_slice(b"\0name\0VER_1\0lib.so\0");
        bytes[496..500].copy_from_slice(&1u32.to_le_bytes());
        bytes[500] = 0x12;
        bytes[501] = 3;
        bytes[504..512].copy_from_slice(&0x55u64.to_le_bytes());
        bytes[512..520].copy_from_slice(&8u64.to_le_bytes());
        bytes[522..524].copy_from_slice(&0x8002u16.to_le_bytes());
        bytes[524..526].copy_from_slice(&1u16.to_le_bytes());
        bytes[526..528].copy_from_slice(&1u16.to_le_bytes());
        bytes[528..532].copy_from_slice(&12u32.to_le_bytes());
        bytes[532..536].copy_from_slice(&16u32.to_le_bytes());
        bytes[546..548].copy_from_slice(&2u16.to_le_bytes());
        bytes[548..552].copy_from_slice(&6u32.to_le_bytes());
        bytes[560..568].copy_from_slice(&0x7788u64.to_le_bytes());
        bytes[568..576].copy_from_slice(&((1u64 << 32) | 1026).to_le_bytes());
        bytes[576..584].copy_from_slice(&(-7i64).to_le_bytes());
        bytes
    }

    #[test]
    fn versioned_symbols_and_actual_relocations_retain_raw_indices() {
        let facts = extract(&versioned_relocation_elf64(), &Limits::default()).unwrap();
        assert_eq!(facts.symbols.len(), 2);
        assert_eq!(facts.symbols[0].index, 0);
        assert_eq!(facts.symbols[0].name, "");
        let symbol = &facts.symbols[1];
        assert_eq!(
            (symbol.binding, symbol.visibility, symbol.symbol_type),
            (1, 3, 2)
        );
        assert_eq!(symbol.version.as_deref(), Some("VER_1"));
        assert_eq!(symbol.version_file.as_deref(), Some("lib.so"));
        assert!(symbol.version_hidden);
        assert!(symbol.undefined);
        assert_eq!(facts.versions_status, "present");
        assert_eq!(
            facts.relocations,
            vec![RelocationFact {
                section_index: 5,
                index: 0,
                target_section_index: 0,
                symbol_table_section_index: 2,
                offset: 0x7788,
                relocation_type: 1026,
                symbol_index: 1,
                addend: Some(-7),
            }]
        );
    }

    #[test]
    fn missing_versions_partial_records_and_excessive_counts_cannot_complete() {
        let original = versioned_relocation_elf64();
        let mut bytes = original.clone();
        bytes[522..524].copy_from_slice(&3u16.to_le_bytes());
        assert_eq!(
            extract(&bytes, &Limits::default()).unwrap_err().kind,
            FailureKind::Invalid
        );
        bytes = original.clone();
        section64(&mut bytes, 5, (4, 560, 23, 2, 0, 24));
        assert_eq!(
            extract(&bytes, &Limits::default()).unwrap_err().kind,
            FailureKind::Invalid
        );
        bytes = original.clone();
        bytes[568..576].copy_from_slice(&((2u64 << 32) | 1026).to_le_bytes());
        assert_eq!(
            extract(&bytes, &Limits::default()).unwrap_err().kind,
            FailureKind::Invalid
        );
        let mut limits = Limits {
            max_symbols: 1,
            ..Limits::default()
        };
        assert_eq!(
            extract(&original, &limits).unwrap_err().kind,
            FailureKind::Exhausted
        );
        bytes = original;
        bytes.resize(608, 0);
        section64(&mut bytes, 5, (4, 560, 48, 2, 0, 24));
        limits = Limits {
            max_relocations: 1,
            ..Limits::default()
        };
        assert_eq!(
            extract(&bytes, &limits).unwrap_err().kind,
            FailureKind::Exhausted
        );
    }

    #[test]
    fn packed_relocations_are_explicitly_unsupported() {
        let mut bytes = versioned_relocation_elf64();
        section64(&mut bytes, 5, (19, 560, 24, 0, 0, 8));
        assert_eq!(
            extract(&bytes, &Limits::default()).unwrap_err().kind,
            FailureKind::Unsupported
        );
    }

    #[test]
    fn authenticated_packed_relocations_are_machine_specific_and_unsupported() {
        let mut bytes = versioned_relocation_elf64();
        section64(&mut bytes, 5, (0x7000_0004, 560, 24, 0, 0, 8));
        assert_eq!(
            extract(&bytes, &Limits::default()).unwrap_err().kind,
            FailureKind::Unsupported
        );
        for machine in [62u16, 243] {
            bytes[18..20].copy_from_slice(&machine.to_le_bytes());
            let facts = extract(&bytes, &Limits::default()).unwrap();
            assert_eq!(facts.machine, machine);
            assert_eq!(facts.sections[5].section_type, 0x7000_0004);
        }
    }

    #[test]
    fn authenticated_dynamic_relocations_cannot_be_empty_success() {
        for tag in 0x7000_0011u64..=0x7000_0013 {
            let mut bytes = empty_elf64();
            bytes.resize(296, 0);
            bytes[40..48].copy_from_slice(&64u64.to_le_bytes());
            bytes[58..60].copy_from_slice(&64u16.to_le_bytes());
            bytes[60..62].copy_from_slice(&3u16.to_le_bytes());
            section64(&mut bytes, 1, (3, 256, 1, 0, 0, 0));
            section64(&mut bytes, 2, (6, 264, 32, 1, 0, 16));
            bytes[264..272].copy_from_slice(&tag.to_le_bytes());
            bytes[272..280].copy_from_slice(&8u64.to_le_bytes());
            assert_eq!(
                extract(&bytes, &Limits::default()).unwrap_err().kind,
                FailureKind::Unsupported
            );
            for machine in [62u16, 243] {
                bytes[18..20].copy_from_slice(&machine.to_le_bytes());
                let facts = extract(&bytes, &Limits::default()).unwrap();
                assert_eq!(facts.dynamic_entries[0].tag, tag as u32);
                assert_eq!(facts.dynamic_entries[0].value, 8);
            }
        }
    }

    #[test]
    fn elf32_big_endian_retains_machine_type_and_entry() {
        let mut bytes = vec![0u8; 52];
        bytes[..7].copy_from_slice(b"\x7fELF\x01\x02\x01");
        bytes[16..18].copy_from_slice(&2u16.to_be_bytes());
        bytes[18..20].copy_from_slice(&3u16.to_be_bytes());
        bytes[20..24].copy_from_slice(&1u32.to_be_bytes());
        bytes[24..28].copy_from_slice(&0x1234u32.to_be_bytes());
        bytes[40..42].copy_from_slice(&52u16.to_be_bytes());
        let facts = extract(&bytes, &Limits::default()).unwrap();
        assert_eq!(facts.class_bits, 32);
        assert_eq!(facts.endianness, "big");
        assert_eq!(
            (facts.machine, facts.object_type, facts.entry),
            (3, 2, 0x1234)
        );
    }
}
