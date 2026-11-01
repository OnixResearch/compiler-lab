use crate::engine::NativeArtifact;
use std::fmt::Write;

const MARKER: &str = "COMPILER_LAB_JUMP_TABLE_DECODE:";

pub(super) const COMPARISON_FIXTURE: &[u8] = include_bytes!("jump-table-comparison-artifact.json");
pub(super) const COMPARISON_CASE: &[u8] = include_bytes!("jump-table-comparison-case.json");

pub(super) fn comparison_artifact() -> serde_json::Result<NativeArtifact> {
    serde_json::from_slice(COMPARISON_FIXTURE)
}

fn instruction_name(word: u32) -> Option<&'static str> {
    if word & 0xffff_fc1f == 0xd61f_0000 {
        Some("indirect-branch")
    } else if word & 0xffe0_fc00 == 0xb8a0_5800 {
        Some("ldrsw-uxtw")
    } else if word == 0xd503_229f {
        Some("csdb")
    } else {
        None
    }
}

fn candidates(artifact: &NativeArtifact) -> impl Iterator<Item = (usize, u32, &'static str)> + '_ {
    artifact
        .bytes
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(index, bytes)| {
            let word = u32::from_le_bytes(*bytes);
            instruction_name(word).map(|name| (index * 4, word, name))
        })
}

// These probes classify decoder results. They do not define instruction semantics.
pub(super) fn decode_probe(artifact: &NativeArtifact) -> String {
    if !artifact.target.starts_with("aarch64") {
        return String::new();
    }
    let mut source = String::new();
    for (offset, word, name) in candidates(artifact) {
        writeln!(source,
            "let _ = let th = (GEN_REWRITE_CONV I [decode] THENC BITMATCH_SEQ_CONV) `decode (word {word})` in\n  print_thm th;\n  let result = rhs(concl th) in\n  if is_const result && name_of result = \"NONE\" then\n    Printf.printf \"\\n{MARKER}unsupported-decode:{name}:{offset}:{word:08x}\\n%!\";;"
        ).unwrap();
    }
    source
}

// Accept only an exact marker for the retained bytes after an upstream decode failure.
pub(super) fn unsupported_decode(artifact: &NativeArtifact, output: &str) -> Option<String> {
    if !artifact.target.starts_with("aarch64")
        || !output
            .lines()
            .any(|line| line.starts_with("LAB_UNSUPPORTED_DECODE:"))
    {
        return None;
    }
    for (offset, word, name) in candidates(artifact) {
        let marker = format!("{MARKER}unsupported-decode:{name}:{offset}:{word:08x}");
        let failure = format!("LAB_UNSUPPORTED_DECODE:PURE_DECODE_CONV: decode (word {word})");
        if output.lines().any(|line| line == marker) && output.lines().any(|line| line == failure) {
            return Some(format!(
                "unsupported-decode: {name} at byte {offset} (0x{word:08x})."
            ));
        }
    }
    None
}

#[derive(Debug)]
struct Table {
    offset: usize,
    count: usize,
    compare: usize,
}

fn word_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

// This recognizer finds mutation sites. It does not establish a machine-code theorem.
fn tables(artifact: &NativeArtifact) -> impl Iterator<Item = Table> + '_ {
    let end = if artifact.target.starts_with("aarch64") {
        artifact.bytes.len().saturating_sub(16)
    } else {
        8
    };
    (8..end).step_by(4).filter_map(move |offset| {
        let adr = word_at(&artifact.bytes, offset)?;
        if adr & !31 != 0x1000_0080 {
            return None;
        }
        let base = adr & 31;
        let load = word_at(&artifact.bytes, offset + 4)?;
        if instruction_name(load) != Some("ldrsw-uxtw") || (load >> 5) & 31 != base {
            return None;
        }
        let index = load & 31;
        if (load >> 16) & 31 != index {
            return None;
        }
        let add = 0x8b00_0000 | (index << 16) | (base << 5) | base;
        if word_at(&artifact.bytes, offset + 8) != Some(add)
            || word_at(&artifact.bytes, offset + 12) != Some(0xd61f_0000 | (base << 5))
        {
            return None;
        }
        let csel_offset = if word_at(&artifact.bytes, offset - 4) == Some(0xd503_229f) {
            offset - 8
        } else {
            offset - 4
        };
        let csel = word_at(&artifact.bytes, csel_offset)?;
        if csel & 0xffe0_fc00 != 0x9a80_3000 || csel & 31 != index || (csel >> 16) & 31 != index {
            return None;
        }
        let selector = (csel >> 5) & 31;
        let mov_offset = csel_offset.checked_sub(4)?;
        let mov = word_at(&artifact.bytes, mov_offset)?;
        if mov & 0xffe0_001f != (0xd280_0000 | index) {
            return None;
        }
        let count = ((mov >> 5) & 65535) as usize + 1;
        let table_offset = offset + 16;
        if count < 2 || count > (artifact.bytes.len() - table_offset) / 4 {
            return None;
        }
        let compare = (0..mov_offset).step_by(4).rev().find(|position| {
            word_at(&artifact.bytes, *position).is_some_and(|word| {
                word & 0x7fc0_03ff == (0x7100_001f | (selector << 5))
                    && ((word >> 10) & 4095) as usize == count - 1
            })
        });
        compare.map(|compare| Table {
            offset: table_offset,
            count,
            compare,
        })
    })
}

pub(super) fn has_table(artifact: &NativeArtifact) -> bool {
    tables(artifact).next().is_some()
}

pub(super) fn negative_controls(
    artifact: &NativeArtifact,
    other_artifact: &NativeArtifact,
) -> Vec<(&'static str, Vec<u8>)> {
    let Some(table) = tables(artifact).next() else {
        return Vec::new();
    };
    let mut controls = Vec::new();
    let mut corrupt = artifact.bytes.clone();
    let entry = word_at(&corrupt, table.offset).unwrap().wrapping_add(4);
    corrupt[table.offset..table.offset + 4].copy_from_slice(&entry.to_le_bytes());
    controls.push(("corrupted-table-entry", corrupt));
    let mut clamp = artifact.bytes.clone();
    let compare = word_at(&clamp, table.compare).unwrap();
    let bound = (compare >> 10) & 4095;
    if bound < 4095 {
        let changed = (compare & !(4095 << 10)) | ((bound + 1) << 10);
        clamp[table.compare..table.compare + 4].copy_from_slice(&changed.to_le_bytes());
        controls.push(("off-by-one-clamp", clamp));
    }
    let own = &artifact.bytes[table.offset..table.offset + table.count * 4];
    if let Some(other) = tables(other_artifact).find(|other| {
        other.count >= table.count
            && other_artifact.bytes[other.offset..other.offset + table.count * 4] != *own
    }) {
        let mut swapped = artifact.bytes.clone();
        swapped[table.offset..table.offset + table.count * 4]
            .copy_from_slice(&other_artifact.bytes[other.offset..other.offset + table.count * 4]);
        controls.push(("swapped-case-table", swapped));
    }
    controls
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact(words: &[u32]) -> NativeArtifact {
        NativeArtifact {
            code_address: 4096,
            bytes: words.iter().flat_map(|word| word.to_le_bytes()).collect(),
            target: "aarch64-apple-darwin".into(),
            optimization: "speed".into(),
            compiler: "cranelift-codegen 0.137.0".into(),
            flags: String::new(),
            isa_flags: Vec::new(),
            call_convention: "apple_aarch64".into(),
        }
    }

    #[test]
    fn instruction_masks_do_not_confuse_ret_and_br_or_ldr_and_ldrsw() {
        assert_eq!(instruction_name(0xd61f_0000), Some("indirect-branch"));
        assert_eq!(instruction_name(0xd61f_03e0), Some("indirect-branch"));
        assert_eq!(instruction_name(0xd65f_03c0), None);
        assert_eq!(instruction_name(0xb8a2_5821), Some("ldrsw-uxtw"));
        assert_eq!(instruction_name(0xb862_5821), None);
        assert_eq!(instruction_name(0xb8a2_7821), None);
        assert_eq!(instruction_name(0xd503_229f), Some("csdb"));
    }

    #[test]
    fn named_reason_needs_exact_upstream_none_marker_and_decode_failure() {
        let artifact = artifact(&[0xb8a2_5821, 0xd61f_0020]);
        let marker = "COMPILER_LAB_JUMP_TABLE_DECODE:unsupported-decode:ldrsw-uxtw:0:b8a25821";
        assert_eq!(unsupported_decode(&artifact, marker), None);
        let output = format!(
            "{marker}\nLAB_UNSUPPORTED_DECODE:PURE_DECODE_CONV: decode (word 3097647137)\n"
        );
        assert_eq!(
            unsupported_decode(&artifact, &output).as_deref(),
            Some("unsupported-decode: ldrsw-uxtw at byte 0 (0xb8a25821).")
        );
        assert_eq!(
            unsupported_decode(&artifact, &output.replace("b8a25821", "b8a25820")),
            None
        );
        assert_eq!(
            unsupported_decode(&artifact, &output.replace(":0:", ":4:")),
            None
        );
        assert_eq!(
            unsupported_decode(&artifact, &output.replace("word 3097647137", "word 0")),
            None
        );
        assert!(!decode_probe(&artifact).contains("new_definition"));
        assert!(decode_probe(&artifact).contains("BITMATCH_SEQ_CONV) `decode (word 3097647137)`"));
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn native_switch_captures_have_table_control_sites_in_each_mode() {
        let dense: crate::case::Case =
            serde_json::from_str(include_str!("jump-table-dense.json")).unwrap();
        let sparse: crate::case::Case =
            serde_json::from_str(include_str!("jump-table-sparse.json")).unwrap();
        for mode in ["none", "speed", "speed_and_size"] {
            let (program, dense_artifact) =
                crate::engine::NativeProgram::compile_with_proof_artifact(&dense, mode).unwrap();
            assert_eq!(program.execute(&dense), dense.expected());
            let (program, sparse_artifact) =
                crate::engine::NativeProgram::compile_with_proof_artifact(&sparse, mode).unwrap();
            assert_eq!(program.execute(&sparse), sparse.expected());
            assert!(has_table(&dense_artifact), "{mode}");
            assert!(tables(&sparse_artifact).count() >= 2, "{mode}");
            let controls = negative_controls(&dense_artifact, &sparse_artifact);
            assert_eq!(controls.len(), 3, "{mode}");
            for (name, bytes) in controls {
                assert_eq!(bytes.len(), dense_artifact.bytes.len(), "{mode}: {name}");
                assert_ne!(bytes, dense_artifact.bytes, "{mode}: {name}");
            }
            assert!(candidates(&dense_artifact).any(|(_, _, name)| name == "ldrsw-uxtw"));
            assert!(candidates(&dense_artifact).any(|(_, _, name)| name == "indirect-branch"));
        }
    }
}
