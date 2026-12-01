//! Trusted Linux teacher profiles. This module does not handle candidate submissions.
mod elf;
mod mnemonic;

use super::{Options, specification};
use crate::{case::Case, engine::NativeArtifact};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

const PREREQUISITES: &str = include_str!("linux-target-prerequisites.json");
const ASSEMBLER: &str = "/usr/bin/clang-19";
const DISASSEMBLER: &str = "/usr/bin/llvm-objdump-19";
const ENTRY: &str = "candidate";
const CALL_CONVENTION: &str = "system_v";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Profile {
    Aarch64,
    X86_64,
}

impl Profile {
    const ALL: [Self; 2] = [Self::Aarch64, Self::X86_64];

    pub(super) fn for_target(target: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.target() == target)
    }

    fn target(self) -> &'static str {
        match self {
            Self::Aarch64 => "aarch64-unknown-linux-gnu",
            Self::X86_64 => "x86_64-unknown-linux-gnu",
        }
    }

    fn abi(self) -> &'static str {
        match self {
            Self::Aarch64 => "linux-gnu-aapcs64-v1",
            Self::X86_64 => "linux-gnu-sysv-amd64-v1",
        }
    }

    fn arch(self) -> &'static str {
        match self {
            Self::Aarch64 => "aarch64",
            Self::X86_64 => "x86_64",
        }
    }

    fn machine(self) -> object::elf::Machine {
        match self {
            Self::Aarch64 => object::elf::EM_AARCH64,
            Self::X86_64 => object::elf::EM_X86_64,
        }
    }

    fn alignment(self) -> usize {
        match self {
            Self::Aarch64 => 4,
            Self::X86_64 => 1,
        }
    }

    fn matches_build(self) -> bool {
        cfg!(all(target_os = "linux", target_env = "gnu", target_endian = "little"))
            && std::env::consts::ARCH == self.arch()
    }

    fn dialect(self) -> &'static str {
        match self {
            Self::Aarch64 => "GNU AArch64",
            Self::X86_64 => "GNU x86-64 AT&T",
        }
    }

    fn source_start(self) -> String {
        let align = self.alignment().trailing_zeros();
        format!(".text\n.p2align {align}\n.globl {ENTRY}\n.type {ENTRY},%function\n{ENTRY}:\n")
    }

    fn source_end() -> &'static str {
        ".size candidate, .-candidate\n"
    }

    pub(super) fn byte_source(self, bytes: &[u8]) -> String {
        let mut source = self.source_start();
        // `.byte` marks `.text` with a `$d` mapping symbol, so the pinned
        // disassembler prints data words. `.inst` keeps the `$x` mapping and
        // the exact instruction bytes.
        if self == Self::Aarch64 && bytes.len().is_multiple_of(4) {
            for word in bytes.chunks_exact(4) {
                let value = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
                source.push_str(&format!(".inst 0x{value:08x}\n"));
            }
        } else {
            super::append_byte_directives(&mut source, bytes);
        }
        source.push_str(Self::source_end());
        source
    }

    pub(super) fn check_teacher(self, artifact: &NativeArtifact) -> Result<()> {
        ensure!(self.matches_build() && artifact.target == self.target(), "The teacher did not emit the selected host GNU/Linux target");
        ensure!(artifact.call_convention == CALL_CONVENTION, "The teacher did not emit the selected GNU/Linux call convention");
        ensure!(!artifact.bytes.is_empty() && artifact.code_address.is_multiple_of(self.alignment()), "The teacher entry does not meet its target bounds or alignment");
        Ok(())
    }

    pub(super) fn contract(self, buffered: bool) -> Value {
        let (scalar, pointers, result, preserved, stack) = match self {
            Self::Aarch64 => (["X0", "X1"], ["X2", "X3"], "X0",
                "X19-X29, low D8-D15, and the AAPCS64 preserved control state",
                "16-byte aligned stack at the public interface. Restore SP."),
            Self::X86_64 => (["RDI", "RSI"], ["RDX", "RCX"], "RAX",
                "RBX, RBP, R12-R15, x87 control word, and MXCSR control bits. DF clear on entry and return.",
                "RSP+8 is 16-byte aligned at entry. Restore RSP. The ABI has a 128-byte red zone."),
        };
        json!({"id": self.abi(), "target": self.target(), "entry": ENTRY, "return": result,
            "scalar_arguments": {"x": scalar[0], "y": scalar[1]},
            "buffer_arguments": buffered.then(|| json!({"input": pointers[0], "output": pointers[1]})),
            "preserved": preserved, "stack": stack})
    }

    pub(super) fn mnemonic(self, directory: &Path, artifact: &NativeArtifact, options: &Options, timeout: Duration) -> Value {
        mnemonic::run(self, directory, artifact, options, timeout)
    }

    pub(super) fn evidence(self, artifact: &NativeArtifact, mnemonic: &Value) -> Value {
        json!({"schema": 1, "host": host(), "guest": null,
            "artifact_target": artifact.target, "abi": self.abi(), "features": artifact.isa_flags,
            "teacher": {"status": "pass", "artifact": "artifact.json", "bytes": "final.bin",
                "assembly": "teacher.s", "bytes_sha256": super::digest(&artifact.bytes)},
            "mnemonic": {"status": mnemonic["status"], "evidence": "mnemonic_target"},
            "candidate_object_admission": {"status": "not_run"},
            "isolation": {"status": "not_run"}, "execution": {"status": "not_run"},
            "replay": {"status": "not_run"}, "prerequisites": "linux-target-prerequisites.json"})
    }
}

// r[impl linux_model.abi]
pub(super) fn linux_specification(case: &Case) -> Value {
    let mut spec = specification(case);
    if case.buffers.is_some() {
        spec["schema"] = json!(2);
        spec["buffers"]["arguments"] = json!("x, y, read-only input pointer, distinct writable output pointer, in that order");
    }
    spec
}

pub(super) fn build_profile() -> Option<Profile> {
    Profile::ALL.into_iter().find(|p| p.matches_build())
}

fn host() -> Value {
    json!({"os": std::env::consts::OS, "arch": std::env::consts::ARCH,
        "gnu_linux_build": cfg!(all(target_os = "linux", target_env = "gnu")),
        "little_endian": cfg!(target_endian = "little")})
}

// r[impl linux_model.matrix]
pub(super) fn prerequisites() -> Result<Value> {
    let mut manifest: Value = serde_json::from_str(PREREQUISITES)?;
    manifest["host"] = host();
    manifest["guest"] = Value::Null;
    for profile in Profile::ALL {
        manifest["targets"][profile.target()]["host_build_matches"] = json!(profile.matches_build());
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests;
