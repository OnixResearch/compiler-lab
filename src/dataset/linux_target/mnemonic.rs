use super::{ASSEMBLER, DISASSEMBLER, Profile, elf};
use crate::dataset::{Options, digest, file_digest, tool_failure};
use crate::engine::NativeArtifact;
use crate::process::{ProcessOutput, ProcessStatus, run_command};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}, process::Command, time::Duration};

struct Tool {
    path: PathBuf,
    sha256: String,
}

impl Tool {
    fn identify(path: &str, directory: &Path, timeout: Duration, identity: &mut Value) -> Result<Self> {
        let resolved = fs::canonicalize(path).with_context(|| format!("Missing pinned tool {path}"))?;
        let tool = Self {sha256: file_digest(&resolved)?, path: resolved};
        let version = tool.invoke(directory, &["--version".into()], timeout)?;
        *identity = json!({"path": path, "resolved": tool.path, "sha256": tool.sha256,
            "version_arguments": ["--version"], "version": version.stdout});
        ensure!(version.status == ProcessStatus::Success, "{}", tool_failure("Tool identity probe failed", &version));
        ensure!(version.stdout.lines().any(|line| line.split_once("version ").is_some_and(|(_, tail)| tail.starts_with("19."))),
            "The pinned tool is not LLVM 19: {path}");
        Ok(tool)
    }

    fn invoke(&self, directory: &Path, args: &[String], timeout: Duration) -> Result<ProcessOutput> {
        ensure!(file_digest(&self.path)? == self.sha256, "The pinned tool identity changed");
        let output = run_command(Command::new(&self.path).current_dir(directory).env_clear().env("LC_ALL", "C").args(args), timeout)?;
        ensure!(file_digest(&self.path)? == self.sha256, "The pinned tool identity changed");
        Ok(output)
    }
}

// Translate Cranelift ISA settings, not an ambient CPU name. Unmapped ISA
// settings cause refusal instead of selection of an unrelated feature set.
pub(super) fn features(profile: Profile, settings: &[String]) -> Result<Vec<String>> {
    let mut features = Vec::new();
    for setting in settings {
        let (name, value) = setting.trim().split_once('=').context("Malformed teacher ISA setting")?;
        let feature = match (profile, name) {
            (Profile::Aarch64, "has_lse") => "lse",
            (Profile::Aarch64, "has_pauth") => "pauth",
            (Profile::Aarch64, "has_fp16") => "fullfp16",
            (Profile::Aarch64, "has_dotprod") => "dotprod",
            (Profile::Aarch64, "has_i8mm") => "i8mm",
            (Profile::Aarch64, "sign_return_address" | "sign_return_address_all" | "sign_return_address_with_bkey" | "use_bti" | "use_csdb") => continue,
            (Profile::X86_64, "has_cmpxchg16b") => "cx16",
            (Profile::X86_64, "has_sse41") => "sse4.1",
            (Profile::X86_64, "has_sse42") => "sse4.2",
            (Profile::X86_64, "has_bmi1") => "bmi",
            (Profile::X86_64, "has_avx_vnni") => "avxvnni",
            (Profile::X86_64, "has_apx") => "apxf",
            (Profile::X86_64, "has_sse3" | "has_ssse3" | "has_avx" | "has_avx2" | "has_fma" | "has_avx512bitalg" | "has_avx512dq" | "has_avx512vl" | "has_avx512vbmi" | "has_avx512f" | "has_avx512vnni" | "has_popcnt" | "has_bmi2" | "has_lzcnt") => &name[4..],
            _ => anyhow::bail!("Unmapped teacher ISA setting: {name}"),
        };
        match value {
            "1" => features.push(format!("+{feature}")),
            "0" => features.push(format!("-{feature}")),
            _ => anyhow::bail!("Malformed teacher ISA value: {setting}"),
        }
    }
    Ok(features)
}

struct Instruction<'a> {
    offset: usize,
    text: &'a str,
}

fn decode<'a>(profile: Profile, listing: &'a str, bytes: &[u8]) -> Result<Vec<Instruction<'a>>> {
    let mut decoded = Vec::new();
    let mut next = 0;
    for line in listing.lines() {
        let Some((address, mut text)) = line.trim_start().split_once(':') else { continue };
        if address.is_empty() || !address.bytes().all(|b| b.is_ascii_hexdigit()) { continue; }
        let offset = usize::from_str_radix(address, 16)?;
        ensure!(offset == next, "The disassembly does not cover .text in order at 0x{next:x}");
        let mut width = 0;
        loop {
            text = text.trim_start();
            let end = text.find(char::is_whitespace).unwrap_or(text.len());
            let token = &text[..end];
            let packed = width == 0 && profile == Profile::Aarch64 && token.len() == 8;
            if !(packed || token.len() == 2) || !token.bytes().all(|b| b.is_ascii_hexdigit()) { break; }
            if packed {
                let word = u32::from_str_radix(token, 16)?.to_le_bytes();
                ensure!(bytes.get(next..next + 4) == Some(&word), "The disassembly differs from final.bin");
                next += 4;
                width += 4;
            } else {
                ensure!(bytes.get(next) == Some(&u8::from_str_radix(token, 16)?), "The disassembly differs from final.bin");
                next += 1;
                width += 1;
            }
            text = &text[end..];
        }
        ensure!(match profile {Profile::Aarch64 => width == 4, Profile::X86_64 => (1..=15).contains(&width)},
            "Invalid instruction width at 0x{offset:x}");
        if profile == Profile::X86_64 {
            text = text.split('#').next().unwrap_or_default().trim_end();
        }
        ensure!(text.starts_with(|c: char| c.is_ascii_alphabetic()) && !text.contains([';', '"', '\\']),
            "Unsupported instruction or data at 0x{offset:x}");
        decoded.push(Instruction {offset, text});
    }
    ensure!(!decoded.is_empty() && next == bytes.len(), "Incomplete disassembly of .text");
    Ok(decoded)
}

pub(super) fn render(profile: Profile, listing: &str, bytes: &[u8]) -> Result<(String, usize)> {
    use std::fmt::Write;
    let instructions = decode(profile, listing, bytes)?;
    let mut source = profile.source_start();
    for instruction in &instructions {
        let mut words = instruction.text.splitn(2, char::is_whitespace);
        let mnemonic = words.next().unwrap_or_default();
        let operands = words.next().unwrap_or_default().trim();
        let relative = match profile {
            Profile::Aarch64 => matches!(mnemonic, "b" | "bl" | "cbz" | "cbnz" | "tbz" | "tbnz" | "adr" | "adrp") || mnemonic.starts_with("b."),
            Profile::X86_64 => mnemonic.starts_with('j') || mnemonic.starts_with("call") || mnemonic.starts_with("loop"),
        };
        write!(source, ".L{:x}:\n\t{mnemonic}", instruction.offset)?;
        if relative && !operands.starts_with('*') {
            let (prefix, target) = operands.rsplit_once(',').map_or(("", operands), |(p, t)| (&operands[..p.len() + 1], t));
            let mut tokens = target.split_whitespace();
            let target = tokens.next().context("Missing branch or address operand")?.trim_start_matches('#');
            if let Some(annotation) = tokens.next() {
                ensure!(annotation.starts_with('<') && annotation.ends_with('>') && tokens.next().is_none(),
                    "Ambiguous branch or address operand: {operands}");
            }
            let offset = if let Some(hex) = target.strip_prefix("0x") { usize::from_str_radix(hex, 16)? } else { target.parse()? };
            ensure!(instructions.binary_search_by_key(&offset, |item| item.offset).is_ok(),
                "The branch or address at 0x{:x} does not name an instruction boundary", instruction.offset);
            write!(source, " {prefix}{space}.L{offset:x}", space = if prefix.is_empty() { "" } else { " " })?;
        } else if !operands.is_empty() {
            ensure!(!operands.contains(['<', '>']) && !operands.contains("%rip"), "Unsupported PC-relative operand: {operands}");
            write!(source, " {operands}")?;
        }
        source.push('\n');
    }
    source.push_str(Profile::source_end());
    Ok((source, instructions.len()))
}

// r[impl linux_model.mnemonic]
pub(super) fn run(profile: Profile, directory: &Path, artifact: &NativeArtifact, options: &Options, timeout: Duration) -> Value {
    let mut evidence = json!({"status": "unavailable", "target": profile.target(), "abi": profile.abi(),
        "dialect": profile.dialect(), "teacher_features": artifact.isa_flags, "tools": {}});
    let result = (|| -> Result<()> {
        ensure!(matches!(options.assembler.as_str(), "clang" | "clang-19" | ASSEMBLER)
            && matches!(options.disassembler.as_str(), "llvm-objdump" | "llvm-objdump-19" | DISASSEMBLER),
            "The GNU/Linux mnemonic profile uses only the pinned LLVM 19 system tools");
        profile.check_teacher(artifact)?;
        let assembler = Tool::identify(ASSEMBLER, directory, timeout, &mut evidence["tools"]["assembler"])?;
        let disassembler = Tool::identify(DISASSEMBLER, directory, timeout, &mut evidence["tools"]["disassembler"])?;
        let features = features(profile, &artifact.isa_flags)?;
        let cpu = match profile {Profile::Aarch64 => "generic", Profile::X86_64 => "x86-64"};
        evidence["llvm_features"] = json!(features);
        let assemble = |source: &str, object: &str, arguments: &mut Value| -> Result<ProcessOutput> {
            let mut args = vec!["-cc1as".into(), "-triple".into(), profile.target().into(), "-target-cpu".into(), cpu.into()];
            for feature in &features { args.extend(["-target-feature".into(), feature.clone()]); }
            args.extend(["-filetype".into(), "obj".into(), "-o".into(), object.into(), source.into()]);
            *arguments = json!(args);
            assembler.invoke(directory, &args, timeout)
        };
        let output = assemble("teacher.s", "teacher.o", &mut evidence["assemble_arguments"])?;
        ensure!(output.status == ProcessStatus::Success && output.stderr.is_empty(), "{}", tool_failure("The pinned assembler rejected teacher.s", &output));
        let initial = elf::read(&directory.join("teacher.o"))?;
        elf::exact(profile, &initial, &artifact.bytes)?;
        evidence["input_object_sha256"] = json!(digest(&initial));
        let mut args = vec!["--disassemble-all".into(), "--disassemble-zeroes".into(), "--section=.text".into(),
            format!("--triple={}", profile.target()), format!("--mcpu={cpu}"), format!("--mattr={}", features.join(","))];
        if profile == Profile::X86_64 { args.extend(["-M".into(), "att".into()]); }
        args.push("teacher.o".into());
        evidence["disassemble_arguments"] = json!(args);
        let listing = disassembler.invoke(directory, &args, timeout)?;
        ensure!(listing.status == ProcessStatus::Success && listing.stderr.is_empty(), "{}", tool_failure("The pinned disassembler failed", &listing));
        evidence["status"] = json!("non-round-tripping");
        let (source, count) = render(profile, &listing.stdout, &artifact.bytes)?;
        fs::write(directory.join("teacher.mnemonic.s"), &source)?;
        evidence["mnemonic_source"] = json!("teacher.mnemonic.s");
        evidence["mnemonic_sha256"] = json!(digest(source.as_bytes()));
        evidence["instructions"] = json!(count);
        let output = assemble("teacher.mnemonic.s", "teacher.mnemonic.o", &mut evidence["reassemble_arguments"])?;
        ensure!(output.status == ProcessStatus::Success && output.stderr.is_empty(), "{}", tool_failure("The mnemonic source did not assemble", &output));
        let rebuilt = elf::read(&directory.join("teacher.mnemonic.o"))?;
        evidence["rebuilt_object_sha256"] = json!(digest(&rebuilt));
        evidence["rebuilt_sha256"] = json!(elf::exact(profile, &rebuilt, &artifact.bytes)?);
        evidence["status"] = json!("admitted");
        evidence["reason"] = json!("Reassembly reproduces the entire finalized ELF text image.");
        Ok(())
    })();
    if let Err(error) = result { evidence["reason"] = json!(format!("{error:#}")); }
    evidence
}
