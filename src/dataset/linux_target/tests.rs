use super::{Profile, elf, linux_specification, mnemonic, prerequisites};
use crate::dataset::{Options, digest, read_case};
use crate::engine::NativeArtifact;
use crate::validation::CommonOptions;
use std::{path::Path, time::Duration};

const ARM: [u8; 12] = [2, 0, 0, 0x14, 0x1f, 0x20, 3, 0xd5, 0xc0, 3, 0x5f, 0xd6];
const X86: [u8; 3] = [0xeb, 0, 0xc3];
const ARM_SHA: &str = "5e39fccb1418a1718ccbcd535db1fbed32842e4d54a4b9bc59cf35080e42bbbc";
const ARM_LIST: &str = "  0: 14000002  b 0x8 <candidate+0x8>\n  4: d503201f  nop\n  8: d65f03c0  ret\n";
const X86_LIST: &str = "  0: eb 00  jmp 0x2 <candidate+0x2>\n  2: c3  retq\n";

// ELF64 header and five section entries. All offsets are literal and all
// contents are synthetic. No assembler, host ABI, or candidate runner is used.
const SH: usize = 208;
const TEXT: usize = 64;
const SYMBOL: usize = 104;
fn put<const N: usize>(bytes: &mut [u8], offset: usize, value: [u8; N]) {
    bytes[offset..offset + N].copy_from_slice(&value);
}

fn fixture(profile: Profile, text: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; SH + 6 * 64];
    put(&mut bytes, 0, *b"\x7fELF\x02\x01\x01");
    put(&mut bytes, 16, 1_u16.to_le_bytes());
    put(&mut bytes, 18, profile.machine().0.to_le_bytes());
    put(&mut bytes, 20, 1_u32.to_le_bytes());
    put(&mut bytes, 40, (SH as u64).to_le_bytes());
    put(&mut bytes, 52, 64_u16.to_le_bytes());
    put(&mut bytes, 58, 64_u16.to_le_bytes());
    put(&mut bytes, 60, 5_u16.to_le_bytes());
    put(&mut bytes, 62, 4_u16.to_le_bytes());
    bytes[TEXT..TEXT + text.len()].copy_from_slice(text);
    put(&mut bytes, SYMBOL, 1_u32.to_le_bytes());
    bytes[SYMBOL + 4] = 0x12;
    put(&mut bytes, SYMBOL + 6, 1_u16.to_le_bytes());
    put(&mut bytes, SYMBOL + 16, (text.len() as u64).to_le_bytes());
    let strings = b"\0candidate\0";
    bytes[152..152 + strings.len()].copy_from_slice(strings);
    let names = b"\0.text\0.symtab\0.strtab\0.shstrtab\0.extra\0";
    bytes[168..168 + names.len()].copy_from_slice(names);
    for (index, name, kind, flags, offset, size, alignment) in [
        (1, 1_u32, 1_u32, 6_u64, TEXT as u64, text.len() as u64, profile.alignment() as u64),
        (2, 7, 2, 0, 80, 48, 8),
        (3, 15, 3, 0, 152, strings.len() as u64, 1),
        (4, 23, 3, 0, 168, names.len() as u64, 1),
    ] {
        let s = SH + index * 64;
        put(&mut bytes, s, name.to_le_bytes());
        put(&mut bytes, s + 4, kind.to_le_bytes());
        put(&mut bytes, s + 8, flags.to_le_bytes());
        put(&mut bytes, s + 24, offset.to_le_bytes());
        put(&mut bytes, s + 32, size.to_le_bytes());
        put(&mut bytes, s + 48, alignment.to_le_bytes());
    }
    put(&mut bytes, SH + 2 * 64 + 40, 3_u32.to_le_bytes());
    put(&mut bytes, SH + 2 * 64 + 44, 1_u32.to_le_bytes());
    put(&mut bytes, SH + 2 * 64 + 56, 24_u64.to_le_bytes());
    bytes
}

fn other(profile: Profile) -> Profile {
    if profile == Profile::Aarch64 { Profile::X86_64 } else { Profile::Aarch64 }
}

fn code(profile: Profile) -> &'static [u8] {
    match profile {
        Profile::Aarch64 => &ARM,
        Profile::X86_64 => &X86,
    }
}

// Append one section entry beyond the five declared entries.
fn extra_section(mut bytes: Vec<u8>, name: u32, kind: u32, flags: u64, size: u64) -> Vec<u8> {
    put(&mut bytes, 60, 6_u16.to_le_bytes());
    let section = SH + 5 * 64;
    put(&mut bytes, section, name.to_le_bytes());
    put(&mut bytes, section + 4, kind.to_le_bytes());
    put(&mut bytes, section + 8, flags.to_le_bytes());
    put(&mut bytes, section + 24, 160_u64.to_le_bytes());
    put(&mut bytes, section + 32, size.to_le_bytes());
    put(&mut bytes, section + 48, 1_u64.to_le_bytes());
    bytes
}

fn wrong_machine(profile: Profile) -> Vec<u8> {
    let mut bytes = fixture(profile, code(profile));
    put(&mut bytes, 18, other(profile).machine().0.to_le_bytes());
    bytes
}

fn ambiguous_entry(profile: Profile) -> Vec<u8> {
    let mut bytes = fixture(profile, code(profile));
    bytes.copy_within(SYMBOL..SYMBOL + 24, SYMBOL + 24);
    put(&mut bytes, SH + 2 * 64 + 32, 72_u64.to_le_bytes());
    bytes
}

fn relocation(profile: Profile) -> Vec<u8> {
    extra_section(fixture(profile, code(profile)), 33, 4, 0, 0)
}

fn extra_data(profile: Profile) -> Vec<u8> {
    extra_section(fixture(profile, code(profile)), 33, 1, 2, 1)
}

// r[verify linux_model.elf]
#[test]
fn elf_fixtures_keep_each_refusal_apart_and_admit_non_word_sized_x86_text() {
    assert_eq!(elf::text(Profile::X86_64, &fixture(Profile::X86_64, &X86)).unwrap(), X86.as_slice());
    assert_eq!(elf::exact(Profile::X86_64, &fixture(Profile::X86_64, &X86), &X86).unwrap(), digest(&X86));
    for profile in Profile::ALL {
        assert!(elf::text(profile, &wrong_machine(profile)).is_err());
        assert!(elf::text(profile, &ambiguous_entry(profile)).is_err());
        assert!(elf::text(profile, &relocation(profile)).is_err());
        assert!(elf::text(profile, &extra_data(profile)).is_err());
    }
    // AArch64 applies four-byte instruction alignment. x86-64 admits the same three bytes.
    let refusals = [
        elf::text(Profile::Aarch64, &wrong_machine(Profile::Aarch64)).unwrap_err().to_string(),
        elf::text(Profile::Aarch64, &ambiguous_entry(Profile::Aarch64)).unwrap_err().to_string(),
        elf::text(Profile::Aarch64, &relocation(Profile::Aarch64)).unwrap_err().to_string(),
        elf::text(Profile::Aarch64, &extra_data(Profile::Aarch64)).unwrap_err().to_string(),
        elf::text(Profile::Aarch64, &fixture(Profile::Aarch64, &X86)).unwrap_err().to_string(),
    ];
    assert!(refusals[0].contains("machine"), "{}", refusals[0]);
    assert!(refusals[1].contains("global function"), "{}", refusals[1]);
    assert!(refusals[2].contains("relocations"), "{}", refusals[2]);
    assert!(refusals[3].contains("runtime data"), "{}", refusals[3]);
    assert!(refusals[4].contains(".text extent"), "{}", refusals[4]);
    let mut unique = refusals.to_vec();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), refusals.len(), "Refusal messages repeat: {refusals:?}");
}

// r[verify linux_model.elf]
#[test]
fn elf_admits_only_the_complete_target_image() {
    for (profile, code) in [(Profile::Aarch64, ARM.as_slice()), (Profile::X86_64, X86.as_slice())] {
        let good = fixture(profile, code);
        assert_eq!(elf::text(profile, &good).unwrap(), code);
        assert_eq!(elf::exact(profile, &good, code).unwrap(), digest(code));
        let other = if profile == Profile::Aarch64 { Profile::X86_64 } else { Profile::Aarch64 };
        assert!(elf::text(other, &good).is_err());
        for (offset, byte) in [(4, 1), (5, 2), (16, 2), (SH + 64 + 31, 0xff),
            (SH + 64 + 8, 7), (SYMBOL + 4, 0x11), (SYMBOL + 5, 2), (SYMBOL + 6, 0),
            (SYMBOL + 8, 1), (SYMBOL + 16, 1)] {
            let mut bad = good.clone();
            bad[offset] = byte;
            assert!(elf::text(profile, &bad).is_err(), "Unexpected admission after alteration at {offset}");
        }
        for (kind, flags) in [(4_u32, 0_u64), (9, 0), (19, 0), (1, 6), (8, 3)] {
            let mut bad = good.clone();
            bad[60] = 6;
            put(&mut bad, SH + 5 * 64, 33_u32.to_le_bytes());
            put(&mut bad, SH + 5 * 64 + 4, kind.to_le_bytes());
            put(&mut bad, SH + 5 * 64 + 8, flags.to_le_bytes());
            put(&mut bad, SH + 5 * 64 + 24, 160_u64.to_le_bytes());
            put(&mut bad, SH + 5 * 64 + 32, 1_u64.to_le_bytes());
            assert!(elf::text(profile, &bad).is_err(), "Unexpected admission of section kind {kind}, flags {flags}");
        }
        let mut duplicate = good.clone();
        duplicate.copy_within(SYMBOL..SYMBOL + 24, SYMBOL + 24);
        put(&mut duplicate, SH + 2 * 64 + 32, 72_u64.to_le_bytes());
        let error = elf::text(profile, &duplicate).unwrap_err().to_string();
        assert!(error.contains("global function"), "{error}");
    }
    assert_eq!(elf::exact(Profile::Aarch64, &fixture(Profile::Aarch64, &ARM), &ARM).unwrap(), ARM_SHA);
    assert!(elf::text(Profile::Aarch64, &fixture(Profile::Aarch64, &X86)).is_err());
}

// r[verify linux_model.mnemonic]
#[test]
fn linux_mnemonic_requires_complete_decode_and_exact_encoding() {
    let (arm, count) = mnemonic::render(Profile::Aarch64, ARM_LIST, &ARM).unwrap();
    assert_eq!(count, 3);
    assert!(arm.contains("b .L8\n"));
    assert!(arm.ends_with(".size candidate, .-candidate\n"));
    let (x86, count) = mnemonic::render(Profile::X86_64, X86_LIST, &X86).unwrap();
    assert_eq!(count, 2);
    assert!(x86.contains("jmp .L2\n"));
    for listing in [X86_LIST.replace("0x2", "0x1"), X86_LIST.replace("retq", ".byte 0xc3"),
        X86_LIST.replace("eb 00", "eb 01"), X86_LIST.replace("  2:", "  3:"),
        X86_LIST.lines().next().unwrap().into()] {
        assert!(mnemonic::render(Profile::X86_64, &listing, &X86).is_err(), "{listing}");
    }
    let equivalent_branch = fixture(Profile::X86_64, &[0xe9, 0, 0, 0, 0, 0xc3]);
    assert!(elf::exact(Profile::X86_64, &equivalent_branch, &X86).is_err());
    let changed = fixture(Profile::X86_64, &[0xeb, 0, 0x90]);
    assert!(elf::exact(Profile::X86_64, &changed, &X86).is_err());
    assert_eq!(mnemonic::features(Profile::X86_64, &["has_bmi2=1".into(), "has_bmi1=0".into()]).unwrap(), ["+bmi2", "-bmi"]);
    assert!(mnemonic::features(Profile::Aarch64, &["has_bmi1=1".into()]).is_err());
}

fn artifact(target: &str, bytes: &[u8]) -> NativeArtifact {
    NativeArtifact {code_address: 4096, bytes: bytes.to_vec(), target: target.into(),
        optimization: "speed".into(), compiler: "fixture".into(), flags: String::new(),
        isa_flags: Vec::new(), call_convention: "system_v".into()}
}

// r[verify linux_model.matrix]
#[test]
fn prerequisites_do_not_turn_teacher_or_guest_evidence_into_a_runtime_pass() {
    let manifest = prerequisites().unwrap();
    assert!(manifest["guest"].is_null());
    assert!(manifest["excluded_evidence"].as_array().unwrap().iter().any(|item| item == "Apple-container guest receipts"));
    assert_eq!(manifest["targets"][Profile::X86_64.target()]["runtime"]["status"], "isolation_unavailable");
    for profile in Profile::ALL {
        assert_eq!(manifest["targets"][profile.target()]["host_build_matches"], profile.matches_build());
        let evidence = profile.evidence(&artifact(profile.target(), &X86), &serde_json::json!({"status": "unavailable"}));
        assert_eq!(evidence["mnemonic"]["status"], "unavailable");
        for stage in ["candidate_object_admission", "isolation", "execution", "replay"] {
            assert_eq!(evidence[stage]["status"], "not_run");
        }
    }
    assert!(Profile::for_target("x86_64-unknown-linux-musl").is_none());
    assert!(Profile::for_target("aarch64_be-unknown-linux-gnu").is_none());
    assert_eq!(Profile::X86_64.contract(true)["buffer_arguments"]["input"], "RDX");
    assert_eq!(Profile::Aarch64.contract(true)["buffer_arguments"]["input"], "X2");
}

// r[verify linux_model.matrix]
#[test]
fn teacher_and_guest_receipts_do_not_supply_native_boundary_status() {
    for profile in Profile::ALL {
        let artifact = artifact(profile.target(), code(profile));
        let admitted = serde_json::json!({"status": "admitted", "rebuilt_sha256": digest(code(profile))});
        let evidence = profile.evidence(&artifact, &admitted);
        assert!(evidence["guest"].is_null());
        assert_eq!(evidence["teacher"]["status"], "pass");
        assert_eq!(evidence["mnemonic"]["status"], "admitted");
        for stage in ["candidate_object_admission", "isolation", "execution", "replay"] {
            assert_eq!(evidence[stage]["status"], "not_run", "{profile:?} {stage}");
        }
    }
    let manifest = prerequisites().unwrap();
    assert!(manifest["guest"].is_null());
    let excluded = manifest["excluded_evidence"].as_array().unwrap();
    for item in ["Apple-container guest receipts", "teacher runs"] {
        assert!(excluded.iter().any(|entry| entry == item), "Missing excluded evidence: {item}");
    }
}

// r[verify linux_model.isolation]
#[test]
fn linux_refusal_matrix_keeps_each_row_apart_and_excludes_guest_evidence() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/native_candidate/fixtures/linux-refusals.json");
    let document: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let rows = document["rows"].as_array().unwrap();
    let ids: std::collections::BTreeSet<_> = rows.iter().map(|row| row["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), rows.len(), "Refusal row IDs repeat");
    let signatures: std::collections::BTreeSet<_> = rows.iter()
        .map(|row| (row["outcome"].as_str().unwrap(), row["class"].as_str().unwrap(), row["detail"].as_str().unwrap()))
        .collect();
    assert_eq!(signatures.len(), rows.len(), "Refusal rows share one signature");
    assert!(rows.iter().all(|row| row["native_evidence"] == false));
    for id in ["guest-receipt", "missing-bubblewrap", "missing-namespace",
        "denied-private-read", "missing-target-tool", "malformed-candidate-bytes"] {
        assert!(ids.iter().any(|entry| *entry == id), "Missing refusal row: {id}");
    }
    fn row<'a>(rows: &'a [serde_json::Value], id: &str) -> &'a serde_json::Value {
        rows.iter().find(|row| row["id"] == id).unwrap()
    }
    assert_eq!(row(rows, "guest-receipt")["class"], "guest_evidence_excluded");
    assert_eq!(row(rows, "missing-bubblewrap")["class"], "host_prerequisite");
    assert_eq!(row(rows, "missing-namespace")["class"], "host_prerequisite");
    assert_eq!(row(rows, "missing-target-tool")["class"], "host_prerequisite");
    assert_eq!(row(rows, "denied-private-read")["outcome"], "malformed_assembly");
    assert_eq!(row(rows, "malformed-candidate-bytes")["outcome"], "malformed_assembly");
    assert_ne!(row(rows, "denied-private-read")["class"], row(rows, "malformed-candidate-bytes")["class"]);
    assert_ne!(row(rows, "denied-private-read")["detail"], row(rows, "malformed-candidate-bytes")["detail"]);
}

#[test]
fn linux_buffer_specification_does_not_change_the_legacy_contract() {
    let case = serde_json::from_value(serde_json::json!({
        "schema": 1, "seed": 0, "inputs": [[1, 2]], "steps": [],
        "buffers": {"input": [1], "output_len": 1}
    })).unwrap();
    let legacy = super::specification(&case);
    let linux = linux_specification(&case);
    assert!(legacy["buffers"]["arguments"].as_str().unwrap().contains("X0"));
    assert_eq!(linux["schema"], 2);
    assert!(!linux["buffers"]["arguments"].as_str().unwrap().contains("X0"));
    assert_ne!(digest(&serde_json::to_vec(&linux).unwrap()), digest(&serde_json::to_vec(&legacy).unwrap()));
}

fn options(root: &Path) -> Options {
    Options {
        common: CommonOptions {out: root.join("out"), toolchain: crate::PINNED_RUST.into(),
            timeout_ms: 30_000, max_storage_mib: 2048, min_free_mib: 0, check_lifecycle: false},
        case: Vec::new(), optimization: "speed".into(), eval_modulus: 5, attempt_budget: 1,
        feedback_budget: 0, mnemonic_target: true, assembler: "clang".into(), disassembler: "llvm-objdump".into(),
    }
}

#[test]
fn linux_mnemonic_refuses_tool_overrides_without_replacing_the_byte_label() {
    let root = tempfile::tempdir().unwrap();
    let mut options = options(root.path());
    options.assembler = "/absent/clang".into();
    for (profile, code) in [(Profile::Aarch64, ARM.as_slice()), (Profile::X86_64, X86.as_slice())] {
        let artifact = artifact(profile.target(), code);
        let source = profile.byte_source(code);
        std::fs::write(root.path().join("teacher.s"), &source).unwrap();
        std::fs::write(root.path().join("final.bin"), code).unwrap();
        let result = profile.mnemonic(root.path(), &artifact, &options, Duration::from_secs(30));
        assert_eq!(result["status"], "unavailable", "{result}");
        assert!(result["reason"].as_str().unwrap().contains("pinned LLVM 19"));
        assert_eq!(std::fs::read_to_string(root.path().join("teacher.s")).unwrap(), source);
        assert_eq!(std::fs::read(root.path().join("final.bin")).unwrap(), code);
        assert!(!root.path().join("teacher.o").exists());
    }
}

#[test]
#[ignore = "Needs a matching GNU/Linux host with system LLVM 19 tools"]
fn linux_teacher_round_trips_with_pinned_tools() {
    let profile = super::build_profile().expect("Run only on a matching native GNU/Linux host");
    let root = tempfile::tempdir().unwrap();
    let case = read_case(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/validation/assembly_proof/scalar.json")).unwrap();
    let (program, artifact) = crate::engine::NativeProgram::compile_with_artifact(&case, "speed").unwrap();
    assert_eq!(program.execute(&case), case.expected());
    let options = options(root.path());
    std::fs::write(root.path().join("teacher.s"), profile.byte_source(&artifact.bytes)).unwrap();
    let timeout = Duration::from_secs(30);
    let result = profile.mnemonic(root.path(), &artifact, &options, timeout);
    assert_eq!(result["status"], "admitted", "{result}");
    assert_eq!(result["rebuilt_sha256"], digest(&artifact.bytes));
}
