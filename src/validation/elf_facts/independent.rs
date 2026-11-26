use super::extract::{ArtifactFacts, FactError, FactResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct IndependentFacts {
    pub class_bits: u8,
    pub endianness: String,
    pub machine: u16,
    pub object_type: u16,
    pub entry: u64,
    pub needed: Vec<String>,
}

const HEADER_FIELDS: [&str; 19] = [
    "Magic:",
    "Class:",
    "Data:",
    "Version:",
    "OS/ABI:",
    "ABI Version:",
    "Type:",
    "Machine:",
    "Version:",
    "Entry point address:",
    "Start of program headers:",
    "Start of section headers:",
    "Flags:",
    "Size of this header:",
    "Size of program headers:",
    "Number of program headers:",
    "Size of section headers:",
    "Number of section headers:",
    "Section header string table index:",
];

fn invalid(detail: &str) -> FactError {
    FactError::invalid(format!(
        "The independent readelf observation is unusable: {detail}"
    ))
}

fn hex(value: &str) -> FactResult<u64> {
    let digits = value
        .strip_prefix("0x")
        .ok_or_else(|| invalid("missing hexadecimal prefix"))?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid("invalid hexadecimal value"));
    }
    u64::from_str_radix(digits, 16).map_err(|_| invalid("hexadecimal value exceeds u64"))
}

fn decimal(value: &str) -> FactResult<u64> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid("invalid decimal value"));
    }
    value
        .parse()
        .map_err(|_| invalid("decimal value exceeds u64"))
}

fn count(value: &str) -> FactResult<u64> {
    if let Some((raw, extended)) = value.split_once(" (") {
        decimal(raw)?;
        decimal(
            extended
                .strip_suffix(')')
                .ok_or_else(|| invalid("incomplete extended count"))?,
        )
    } else {
        decimal(value)
    }
}

fn dynamic_label(tag: u64, label: &str) -> bool {
    if let Some((kind, digits)) = label.split_once(": ") {
        let processor_specific = (0x7000_0000..=0x7fff_ffff).contains(&tag);
        let os_specific = (0x6000_000d..=0x6fff_f000).contains(&tag);
        let valid_kind = match kind {
            "<unknown>" => !processor_specific && !os_specific,
            "Processor Specific" => processor_specific,
            "Operating System specific" => os_specific,
            _ => false,
        };
        valid_kind
            && !digits.is_empty()
            && (digits.len() == 1 || !digits.starts_with('0'))
            && digits
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            && u64::from_str_radix(digits, 16) == Ok(tag)
    } else {
        !label.is_empty() && !label.chars().any(char::is_whitespace) && !label.contains(':')
    }
}

/// Parse only the complete GNU readelf --wide --file-header --dynamic observation.
/// The caller bounds the captured bytes and retains process status separately.
pub(super) fn parse(stdout: &str) -> FactResult<IndependentFacts> {
    if !stdout.ends_with('\n') || stdout.contains('\0') {
        return Err(invalid("incomplete output or embedded null byte"));
    }
    let mut lines = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    if lines.next() != Some("ELF Header:") {
        return Err(invalid("missing ELF header"));
    }
    let mut fields = [""; HEADER_FIELDS.len()];
    for (index, label) in HEADER_FIELDS.iter().enumerate() {
        fields[index] = lines
            .next()
            .and_then(|line| line.strip_prefix(label))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| invalid("missing, repeated, or unordered header field"))?;
    }
    let mut magic = [0u8; 16];
    let mut octets = fields[0].split_whitespace();
    for byte in &mut magic {
        let octet = octets
            .next()
            .ok_or_else(|| invalid("truncated ELF magic"))?;
        if octet.len() != 2 || !octet.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid("invalid ELF magic"));
        }
        *byte = u8::from_str_radix(octet, 16).map_err(|_| invalid("invalid ELF magic"))?;
    }
    if octets.next().is_some() || magic[..4] != [0x7f, b'E', b'L', b'F'] || magic[6] != 1 {
        return Err(invalid("invalid ELF identification"));
    }
    let class_bits = match fields[1] {
        "ELF32" if magic[4] == 1 => 32,
        "ELF64" if magic[4] == 2 => 64,
        _ => return Err(invalid("invalid or inconsistent ELF class")),
    };
    let endianness = match fields[2] {
        "2's complement, little endian" if magic[5] == 1 => "little",
        "2's complement, big endian" if magic[5] == 2 => "big",
        _ => return Err(invalid("invalid or inconsistent ELF data encoding")),
    };
    if fields[3] != "1 (current)" || hex(fields[8])? != 1 {
        return Err(invalid("invalid ELF version"));
    }
    if decimal(fields[5])? != u64::from(magic[8]) {
        return Err(invalid("inconsistent ABI version"));
    }
    let (object_label, description) = fields[6]
        .split_once(" (")
        .ok_or_else(|| invalid("incomplete object type"))?;
    if !description.ends_with(')') || description.len() < 2 {
        return Err(invalid("incomplete object type description"));
    }
    let object_type = match object_label {
        "NONE" => 0,
        "REL" => 1,
        "EXEC" => 2,
        "DYN" => 3,
        "CORE" => 4,
        _ => {
            return Err(FactError::unsupported(
                "independent readelf object type is unsupported",
            ));
        }
    };
    let machine = match fields[7] {
        "AArch64" => 183,
        "Advanced Micro Devices X86-64" => 62,
        "RISC-V" => 243,
        _ => {
            return Err(FactError::unsupported(
                "independent readelf machine label is unsupported",
            ));
        }
    };
    let entry = hex(fields[9])?;
    for index in [10, 11] {
        decimal(
            fields[index]
                .strip_suffix(" (bytes into file)")
                .ok_or_else(|| invalid("incomplete header offset"))?,
        )?;
    }
    hex(fields[12]
        .split_once(',')
        .map_or(fields[12], |(value, _)| value))?;
    for index in [13, 14, 16] {
        decimal(
            fields[index]
                .strip_suffix(" (bytes)")
                .ok_or_else(|| invalid("incomplete header size"))?,
        )?;
    }
    for index in [15, 17, 18] {
        count(fields[index])?;
    }
    let observation = lines
        .next()
        .ok_or_else(|| invalid("missing dynamic observation"))?;
    let mut needed = Vec::new();
    if observation == "There is no dynamic section in this file." {
        if lines.next().is_some() {
            return Err(invalid("unexpected data after absent dynamic section"));
        }
    } else {
        let summary = observation
            .strip_prefix("Dynamic section at offset ")
            .ok_or_else(|| invalid("invalid dynamic observation"))?;
        let (offset, summary) = summary
            .split_once(" contains ")
            .ok_or_else(|| invalid("incomplete dynamic summary"))?;
        hex(offset)?;
        let entries = decimal(
            summary
                .strip_suffix(" entries:")
                .or_else(|| summary.strip_suffix(" entry:"))
                .ok_or_else(|| invalid("incomplete dynamic entry count"))?,
        )?;
        if entries == 0 || entries > stdout.len() as u64 {
            return Err(invalid("invalid dynamic entry count"));
        }
        let mut columns = lines
            .next()
            .ok_or_else(|| invalid("missing dynamic table header"))?
            .split_whitespace();
        if columns.next() != Some("Tag")
            || columns.next() != Some("Type")
            || columns.next() != Some("Name/Value")
            || columns.next().is_some()
        {
            return Err(invalid("invalid dynamic table header"));
        }
        let mut saw_null = false;
        for index in 0..entries {
            let row = lines
                .next()
                .ok_or_else(|| invalid("truncated dynamic table"))?;
            let (raw_tag, rest) = row
                .split_once(char::is_whitespace)
                .ok_or_else(|| invalid("incomplete dynamic row"))?;
            let tag = hex(raw_tag)?;
            let (label, value) = rest
                .trim()
                .strip_prefix('(')
                .and_then(|rest| rest.split_once(')'))
                .ok_or_else(|| invalid("invalid dynamic tag label"))?;
            let value = value.trim();
            if !dynamic_label(tag, label)
                || (value.is_empty() && (tag != 24 || label != "BIND_NOW"))
                || (tag == 24) != (label == "BIND_NOW")
                || saw_null
            {
                return Err(invalid("invalid or repeated dynamic row"));
            }
            if tag == 1 || label == "NEEDED" {
                if tag != 1 || label != "NEEDED" {
                    return Err(invalid("inconsistent NEEDED tag"));
                }
                let value = value.strip_suffix(" program interpreter").unwrap_or(value);
                let name = value
                    .strip_prefix("Shared library: [")
                    .and_then(|name| name.strip_suffix(']'))
                    .filter(|name| !name.is_empty())
                    .ok_or_else(|| invalid("malformed NEEDED value"))?;
                needed.push(name.to_owned());
            }
            if tag == 0 || label == "NULL" {
                if tag != 0 || label != "NULL" || index + 1 != entries {
                    return Err(invalid("invalid dynamic terminator"));
                }
                hex(value)?;
                saw_null = true;
            }
        }
        if !saw_null || lines.next().is_some() {
            return Err(invalid("incomplete or repeated dynamic observation"));
        }
    }
    Ok(IndependentFacts {
        class_bits,
        endianness: endianness.to_owned(),
        machine,
        object_type,
        entry,
        needed,
    })
}

pub(super) fn compare(actual: &ArtifactFacts, independent: &IndependentFacts) -> FactResult<()> {
    if actual.class_bits != independent.class_bits
        || actual.endianness != independent.endianness
        || actual.machine != independent.machine
        || actual.object_type != independent.object_type
        || actual.entry != independent.entry
    {
        return Err(invalid("ELF header differs from extracted facts"));
    }
    let mut needed = independent.needed.iter();
    for entry in &actual.dynamic_entries {
        if entry.tag == 1
            && (entry.string.as_ref().is_none() || entry.string.as_ref() != needed.next())
        {
            return Err(invalid("DT_NEEDED differs from extracted facts"));
        }
    }
    if needed.next().is_some() {
        return Err(invalid("DT_NEEDED count differs from extracted facts"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::extract::DynamicFact;
    use super::*;

    const HEADER: &str = "ELF Header:\n  Magic:   7f 45 4c 46 02 01 01 00 00 00 00 00 00 00 00 00\n  Class:                             ELF64\n  Data:                              2's complement, little endian\n  Version:                           1 (current)\n  OS/ABI:                            UNIX - System V\n  ABI Version:                       0\n  Type:                              EXEC (Executable file)\n  Machine:                           AArch64\n  Version:                           0x1\n  Entry point address:               0x210200\n  Start of program headers:          64 (bytes into file)\n  Start of section headers:          2048 (bytes into file)\n  Flags:                             0x0\n  Size of this header:               64 (bytes)\n  Size of program headers:           56 (bytes)\n  Number of program headers:         8\n  Size of section headers:           64 (bytes)\n  Number of section headers:         16\n  Section header string table index: 14\n";
    const ABSENT: &str = "\nThere is no dynamic section in this file.\n";
    const DYNAMIC: &str = "\nDynamic section at offset 0x700 contains 3 entries:\n  Tag                Type                 Name/Value\n 0x0000000000000001 (NEEDED)             Shared library: [libprovider-a.so]\n 0x0000000000000001 (NEEDED)             Shared library: [libprovider-b.so]\n 0x0000000000000000 (NULL)               0x0\n";

    fn facts() -> ArtifactFacts {
        ArtifactFacts {
            class_bits: 64,
            endianness: "little".to_owned(),
            machine: 183,
            object_type: 2,
            entry: 0x210200,
            interpreter: None,
            dynamic_status: "present".to_owned(),
            versions_status: "absent".to_owned(),
            dynamic_entries: ["libprovider-a.so", "libprovider-b.so"]
                .iter()
                .enumerate()
                .map(|(index, name)| DynamicFact {
                    index,
                    tag: 1,
                    value: 0,
                    string: Some((*name).to_owned()),
                })
                .collect(),
            sections: Vec::new(),
            symbols: Vec::new(),
            relocations: Vec::new(),
            work: 0,
        }
    }

    fn dynamic_observation(rows: &[&str]) -> String {
        format!(
            "{HEADER}\nDynamic section at offset 0x700 contains {} entries:\n  Tag Type Name/Value\n{}\n",
            rows.len(),
            rows.join("\n")
        )
    }

    #[test]
    fn complete_header_and_dynamic_table_match() {
        let independent = parse(&format!("{HEADER}{DYNAMIC}")).unwrap();
        assert_eq!(independent.needed, ["libprovider-a.so", "libprovider-b.so"]);
        compare(&facts(), &independent).unwrap();
    }

    #[test]
    fn absent_dynamic_section_requires_explicit_observation() {
        assert!(
            parse(&format!("{HEADER}{ABSENT}"))
                .unwrap()
                .needed
                .is_empty()
        );
        assert!(parse(HEADER).is_err());
        assert!(parse(&format!("{HEADER}{ABSENT}{ABSENT}")).is_err());
    }

    #[test]
    fn truncated_and_repeated_headers_fail() {
        let complete = format!("{HEADER}{DYNAMIC}");
        for (offset, _) in complete.char_indices().skip(1) {
            assert!(
                parse(&complete[..offset]).is_err(),
                "accepted prefix {offset}"
            );
        }
        for line in HEADER.lines().skip(1) {
            assert!(parse(&complete.replacen(line, &format!("{line}\n{line}"), 1)).is_err());
        }
    }

    #[test]
    fn malformed_numeric_header_fields_fail() {
        for (before, after) in [
            ("0x210200", "0x"),
            ("0x210200", "0x10000000000000000"),
            ("64 (bytes into file)", "64 (bytes into"),
            ("56 (bytes)", "56"),
            ("1 (current)", "2 (current)"),
            ("0x1\n", "0xz\n"),
            (
                "ABI Version:                       0",
                "ABI Version:                       invalid",
            ),
            (
                "Number of program headers:         8",
                "Number of program headers:         -1",
            ),
        ] {
            assert!(parse(&format!("{}{ABSENT}", HEADER.replace(before, after))).is_err());
        }
    }

    #[test]
    fn elf32_and_big_endian_identification_are_supported() {
        let observation = HEADER
            .replace("7f 45 4c 46 02 01 01", "7f 45 4c 46 01 02 01")
            .replace("ELF64", "ELF32")
            .replace("little endian", "big endian");
        let independent = parse(&format!("{observation}{ABSENT}")).unwrap();
        assert_eq!(independent.class_bits, 32);
        assert_eq!(independent.endianness, "big");
        assert!(parse(&format!("{}{ABSENT}", HEADER.replace("ELF64", "ELF32"))).is_err());
    }

    #[test]
    fn malformed_needed_and_dynamic_counts_fail() {
        for changed in [
            DYNAMIC.replace("[libprovider-a.so]", "[libprovider-a.so"),
            DYNAMIC.replace("(NEEDED)", "(NEEDED"),
            DYNAMIC.replace("contains 3 entries", "contains 4 entries"),
            DYNAMIC.replace("contains 3 entries", "contains 2 entries"),
            DYNAMIC.replace("0x0000000000000001", "0x0000000000000002"),
            DYNAMIC.replace(" (NULL)               0x0", " (NULL)"),
        ] {
            assert!(parse(&format!("{HEADER}{changed}")).is_err());
        }
    }

    #[test]
    fn bind_now_accepts_an_empty_value_only_with_the_correct_tag() {
        let observation = dynamic_observation(&["0x18 (BIND_NOW)", "0x0 (NULL) 0x0"]);
        assert!(parse(&observation).unwrap().needed.is_empty());
        for row in [
            "0x19 (BIND_NOW)",
            "0x18 (INIT_ARRAY)",
            "0x19 (INIT_ARRAY)",
            "0x19 (BIND_NOW) 0x1",
            "0x18 (INIT_ARRAY) 0x1",
            "0x1 (NEEDED)",
        ] {
            assert!(parse(&dynamic_observation(&[row, "0x0 (NULL) 0x0"])).is_err());
        }
    }

    #[test]
    fn null_accepts_any_numeric_payload_only_at_the_final_position() {
        for value in ["0x0", "0x1", "0xffffffffffffffff"] {
            let row = format!("0x0 (NULL) {value}");
            assert_eq!(
                parse(&dynamic_observation(&[&row])).unwrap(),
                parse(&dynamic_observation(&["0x0 (NULL) 0x0"])).unwrap(),
            );
        }
        for row in [
            "0x0 (NULL)",
            "0x0 (NULL) 1",
            "0x0 (NULL) 0x",
            "0x0 (NULL) 0x10000000000000000",
            "0x0 (NULL) 0x1 extra",
            "0x1 (NULL) 0x1",
            "0x0 (NEEDED) Shared library: [lib.so]",
        ] {
            assert!(parse(&dynamic_observation(&[row])).is_err());
        }
        assert!(parse(&dynamic_observation(&["0x0 (NULL) 0x1", "0x18 (BIND_NOW)"])).is_err());
        assert!(parse(&dynamic_observation(&["0x0 (NULL) 0x1", "0x0 (NULL) 0x2"])).is_err());
        assert!(parse(&dynamic_observation(&["0x18 (BIND_NOW)"])).is_err());
    }

    #[test]
    fn gnu_fallback_labels_require_exact_shapes_and_consistent_tags() {
        for row in [
            "0x27 (<unknown>: 27) 0x1",
            "0x70000012 (Processor Specific: 70000012) 0x1",
            "0x60000010 (Operating System specific: 60000010) 0x1",
        ] {
            let observation = dynamic_observation(&[
                row,
                "0x1 (NEEDED) Shared library: [lib.so]",
                "0x0 (NULL) 0x0",
            ]);
            assert_eq!(parse(&observation).unwrap().needed, ["lib.so"]);
        }
        for row in [
            "0x27 (<unknown>: 28) 0x1",
            "0x27 (<unknown>: 0x27) 0x1",
            "0x27 (<unknown>: 027) 0x1",
            "0x2a (<unknown>: 2A) 0x1",
            "0x27 (<unknown>: ) 0x1",
            "0x27 (<unknown>:27) 0x1",
            "0x27 (<unknown>: 10000000000000000) 0x1",
            "0x70000012 (Processor Specific: 70000013) 0x1",
            "0x27 (Processor Specific: 27) 0x1",
            "0x70000012 (<unknown>: 70000012) 0x1",
            "0x60000010 (Operating System Specific: 60000010) 0x1",
            "0x60000010 (Operating System specific: 60000011) 0x1",
            "0x27 (Operating System specific: 27) 0x1",
            "0x27 (Unexpected label) 0x1",
            "0x1 (<unknown>: 1) Shared library: [lib.so]",
            "0x0 (<unknown>: 0) 0x0",
        ] {
            assert!(parse(&dynamic_observation(&[row, "0x0 (NULL) 0x0"])).is_err());
        }
    }

    #[test]
    fn needed_preserves_internal_brackets_and_excludes_interpreter_annotation() {
        for name in [
            "lib[variant].so",
            "lib]left[.so",
            "lib[ü].so",
            " leading and trailing ",
            "lib] program interpreter",
        ] {
            for annotation in ["", " program interpreter"] {
                let row = format!("0x1 (NEEDED) Shared library: [{name}]{annotation}");
                let independent = parse(&dynamic_observation(&[&row, "0x0 (NULL) 0x0"])).unwrap();
                assert_eq!(independent.needed, [name]);
                let mut actual = facts();
                actual.dynamic_entries.truncate(1);
                actual.dynamic_entries[0].string = Some(name.to_owned());
                compare(&actual, &independent).unwrap();
            }
        }
        for value in [
            "Shared library: []",
            "Shared library: [] program interpreter",
            "Shared library: [lib.so",
            "Shared library: lib.so]",
            "Shared library: [lib.so] program interprete",
            "Shared library: [lib.so] Program interpreter",
            "Shared library: [lib.so] program interpreter program interpreter",
        ] {
            let row = format!("0x1 (NEEDED) {value}");
            assert!(parse(&dynamic_observation(&[&row, "0x0 (NULL) 0x0"])).is_err());
        }
    }

    #[test]
    fn selected_machine_labels_are_explicit() {
        for (label, machine) in [
            ("AArch64", 183),
            ("Advanced Micro Devices X86-64", 62),
            ("RISC-V", 243),
        ] {
            let observation = format!("{}{ABSENT}", HEADER.replace("AArch64", label));
            assert_eq!(parse(&observation).unwrap().machine, machine);
        }
        assert!(parse(&format!("{}{ABSENT}", HEADER.replace("AArch64", "unknown"))).is_err());
    }

    #[test]
    fn each_changed_expected_fact_fails() {
        let independent = parse(&format!("{HEADER}{DYNAMIC}")).unwrap();
        let mut changed = facts();
        changed.entry += 1;
        assert!(compare(&changed, &independent).is_err());
        changed = facts();
        changed.class_bits = 32;
        assert!(compare(&changed, &independent).is_err());
        changed = facts();
        changed.machine = 62;
        assert!(compare(&changed, &independent).is_err());
        changed = facts();
        changed.object_type = 3;
        assert!(compare(&changed, &independent).is_err());
        changed = facts();
        changed.endianness = "big".to_owned();
        assert!(compare(&changed, &independent).is_err());
        changed = facts();
        changed.dynamic_entries[0].string = Some("libwrong.so".to_owned());
        assert!(compare(&changed, &independent).is_err());
        changed = facts();
        changed.dynamic_entries.pop();
        assert!(compare(&changed, &independent).is_err());
        changed = facts();
        changed.dynamic_entries[0].string = None;
        assert!(compare(&changed, &independent).is_err());
    }
}
