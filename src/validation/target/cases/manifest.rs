//! Schema 1 pins four separate trees. Each tree has an absolute canonical root,
//! a package revision, and a BLAKE3 digest. Keep the trees read-only during a run.
//!
//! The Rust tree is a toolchain sysroot with `bin/rustc` and the selected target libraries.
//! The linker tree includes a GNU compiler driver, its tools, and its build sysroot.
//! The guest tree uses the profile interpreter path and the guest loader's library layout.
//! The runner tree contains a static Linux user-mode QEMU binary.
//!
//! Use exact `rustc -vV` and `qemu --version` stdout, without the final newline.
//! The linker driver must use the specified build sysroot and the tools in `tool_dirs`.
//! Host OS libraries for the compiler and linker are part of the host platform.

use super::super::{FileIdentity, Mode, Options, hash_file};
use anyhow::{Context, Result, ensure};
use object::{elf, endian::Endianness, read::elf::{Dyn, FileHeader, ProgramHeader}};
use serde::{Deserialize, Serialize};
use std::{fs, path::{Component, Path, PathBuf}};

#[derive(Clone, Copy, Debug, Serialize)]
pub(super) struct Profile {
    pub target: &'static str,
    pub runner: &'static str,
    pub cpu: &'static str,
    pub machine: u16,
    pub endian: &'static str,
    pub interpreter: &'static str,
    pub witness: u32,
}

pub(super) const PROFILES: [Profile; 3] = [
    Profile { target: "aarch64-unknown-linux-gnu", runner: "qemu-aarch64", cpu: "cortex-a72", machine: elf::EM_AARCH64.0, endian: "little", interpreter: "/lib/ld-linux-aarch64.so.1", witness: 0x67452301 },
    Profile { target: "riscv64gc-unknown-linux-gnu", runner: "qemu-riscv64", cpu: "rv64", machine: elf::EM_RISCV.0, endian: "little", interpreter: "/lib/ld-linux-riscv64-lp64d.so.1", witness: 0x67452301 },
    Profile { target: "s390x-unknown-linux-gnu", runner: "qemu-s390x", cpu: "max", machine: elf::EM_S390.0, endian: "big", interpreter: "/lib/ld64.so.1", witness: 0x01234567 },
];

pub(super) fn profile(target: &str) -> Result<Profile> {
    PROFILES.into_iter().find(|p| p.target == target)
        .with_context(|| format!("No saved-case guest profile for {target}"))
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub schema: u32,
    target: String,
    toolchain: String,
    pub rustc_version: String,
    pub rust: Tree,
    pub linker: Linker,
    pub guest: Guest,
    pub runner: Runner,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Tree {
    pub root: PathBuf,
    revision: String,
    blake3: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Linker {
    pub tree: Tree,
    pub executable: PathBuf,
    pub sysroot: PathBuf,
    pub tool_dirs: Vec<PathBuf>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Guest {
    pub tree: Tree,
    pub libc: PathBuf,
    pub libgcc: PathBuf,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Runner {
    pub tree: Tree,
    pub executable: PathBuf,
    pub version: String,
    cpu: String,
}

impl Manifest {
    pub fn check(&self, options: &Options, profile: Profile) -> Result<()> {
        ensure!(self.schema == 1, "Unsupported target manifest schema");
        ensure!(self.target == profile.target, "Manifest target differs from request");
        ensure!(self.toolchain == options.common.toolchain, "Manifest toolchain differs from request");
        ensure!(!self.rustc_version.trim().is_empty(), "Missing rustc -vV pin");
        ensure!(self.runner.version.starts_with(&format!("{} version ", profile.runner)), "Missing QEMU --version pin for {}", profile.runner);
        ensure!(self.runner.cpu == profile.cpu, "Manifest CPU differs from profile");
        ensure!(self.runner.executable.file_name().and_then(|name| name.to_str()) == Some(profile.runner), "Manifest runner differs from profile");
        let trees = [&self.rust, &self.linker.tree, &self.guest.tree, &self.runner.tree];
        for (index, tree) in trees.iter().enumerate() {
            ensure!(tree.root.is_absolute(), "Closure roots must be absolute");
            ensure!(!tree.revision.trim().is_empty(), "Missing package revision");
            ensure!(blake3::Hash::from_hex(&tree.blake3).is_ok_and(|hash| hash.to_hex().as_str() == tree.blake3), "Invalid BLAKE3 tree pin");
            ensure!(trees[..index].iter().all(|other| !tree.root.starts_with(&other.root) && !other.root.starts_with(&tree.root)), "Closure roots must be separate");
        }
        for path in [&self.linker.executable, &self.linker.sysroot, &self.guest.libc, &self.guest.libgcc, &self.runner.executable]
            .into_iter().chain(&self.linker.tool_dirs)
        {
            ensure!(path.to_str().is_some() && !path.as_os_str().is_empty()
                && path.components().all(|part| matches!(part, Component::Normal(_))),
                "Expected a relative closure member: {}", path.display());
        }
        ensure!(!self.linker.tool_dirs.is_empty(), "Missing linker tool directories");
        ensure!(self.guest.libc.ends_with("libc.so.6"), "Expected guest libc.so.6");
        ensure!(self.guest.libgcc.ends_with("libgcc_s.so.1"), "Expected guest libgcc_s.so.1");
        ensure!(options.sysroot.as_ref() == Some(&self.rust.root), "--sysroot must be the manifest Rust root");
        ensure!(options.linker.as_ref() == Some(&self.linker.tree.root.join(&self.linker.executable)), "--linker must be the manifest linker entry point");
        if options.mode == Mode::Emulator {
            if let Some(runner) = &options.runner {
                ensure!(*runner == self.runner.tree.root.join(&self.runner.executable), "--runner must be the manifest QEMU entry point");
            }
            ensure!(options.runner_arg == self.runner_args(profile)?, "Runner arguments must be -cpu {} -L {} {{binary}}", profile.cpu, self.guest.tree.root.display());
        }
        Ok(())
    }

    pub fn runner_args(&self, profile: Profile) -> Result<[&str; 5]> {
        Ok(["-cpu", profile.cpu, "-L", self.guest.tree.root.to_str().context("Guest root must be UTF-8")?, "{binary}"])
    }
}

impl Tree {
    pub fn verify(&self) -> Result<()> {
        ensure!(self.root.canonicalize()? == self.root, "Closure root must be canonical: {}", self.root.display());
        let actual = tree_hash(&self.root)?;
        ensure!(actual == self.blake3, "Closure {} changed: expected {}, observed {actual}", self.root.display(), self.blake3);
        Ok(())
    }

    pub fn file(&self, member: &Path) -> Result<FileIdentity> {
        let path = self.root.join(member);
        let resolved = path.canonicalize().with_context(|| format!("Closure file {}", path.display()))?;
        ensure!(resolved.starts_with(&self.root) && resolved.is_file(), "Expected a file inside the closure: {}", path.display());
        FileIdentity::read(&resolved)
    }

    pub fn directory(&self, member: &Path) -> Result<PathBuf> {
        let path = self.root.join(member).canonicalize()?;
        ensure!(path.starts_with(&self.root) && path.is_dir(), "Expected a directory inside the closure: {}", path.display());
        Ok(path)
    }
}

/// Hash the tree in depth-first order. Sort each directory by UTF-8 name.
/// Start with `compiler-lab/target-closure/v1\0`. Omit the root node.
/// Each record has a kind byte and a length-prefixed UTF-8 relative path.
///
/// A `d` record has no payload. An `l` record has a length-prefixed link target.
/// An `f` record has a little-endian u32 mode (07777 mask) and the 32-byte file hash.
/// Each length is a little-endian u64. Use BLAKE3 for the tree and file hashes.
pub(super) fn tree_hash(root: &Path) -> Result<String> {
    fn field(hash: &mut blake3::Hasher, value: &str) {
        hash.update(&(value.len() as u64).to_le_bytes());
        hash.update(value.as_bytes());
    }
    fn walk(root: &Path, path: &Path, hash: &mut blake3::Hasher) -> Result<()> {
        let mut entries = fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_unstable_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let name = path.strip_prefix(root)?.to_str().context("Closure path must be UTF-8")?;
            let ty = entry.file_type()?;
            if ty.is_dir() {
                hash.update(b"d");
                field(hash, name);
                walk(root, &path, hash)?;
            } else if ty.is_symlink() {
                let target = fs::read_link(&path)?;
                ensure!(!target.is_absolute() && path.canonicalize()?.starts_with(root), "Closure symlink escapes root: {name}");
                hash.update(b"l");
                field(hash, name);
                field(hash, target.to_str().context("Closure link target must be UTF-8")?);
            } else {
                ensure!(ty.is_file(), "Unsupported closure entry: {name}");
                hash.update(b"f");
                field(hash, name);
                #[cfg(unix)]
                let mode = {
                    use std::os::unix::fs::PermissionsExt;
                    entry.metadata()?.permissions().mode() & 0o7777
                };
                #[cfg(not(unix))]
                let mode = 0u32;
                hash.update(&mode.to_le_bytes());
                hash.update(blake3::Hash::from_hex(hash_file(&path)?)?.as_bytes());
            }
        }
        Ok(())
    }
    let mut hash = blake3::Hasher::new();
    hash.update(b"compiler-lab/target-closure/v1\0");
    walk(root, root, &mut hash).with_context(|| format!("Read closure {}", root.display()))?;
    Ok(hash.finalize().to_hex().to_string())
}

#[derive(Debug, Serialize)]
pub(super) struct ElfIdentity {
    class_bits: u8,
    machine: u16,
    endian: &'static str,
    interpreter: String,
}

type Elf64 = elf::FileHeader64<Endianness>;

impl Profile {
    pub fn loader(self) -> &'static Path {
        Path::new(&self.interpreter[1..])
    }

    pub fn verify_elf(self, bytes: &[u8]) -> Result<ElfIdentity> {
        let header = Elf64::parse(bytes).context("Expected ELF64")?;
        let endian = header.endian()?;
        let order = if header.is_little_endian() { "little" } else { "big" };
        let machine = header.e_machine(endian).0;
        ensure!(machine == self.machine && order == self.endian,
            "Expected ELF machine {} and {} endian, found {machine} and {order}", self.machine, self.endian);
        ensure!(matches!(header.e_type(endian), elf::ET_EXEC | elf::ET_DYN), "Expected an ELF executable");
        let mut segments = header.program_headers(endian, bytes)?.iter().filter(|p| p.p_type(endian) == elf::PT_INTERP);
        let interpreter = segments.next().context("ELF interpreter is absent")?.data(endian, bytes).map_err(|()| anyhow::anyhow!("ELF interpreter is outside the file"))?;
        ensure!(segments.next().is_none(), "ELF has more than one interpreter");
        ensure!(interpreter.strip_suffix(b"\0") == Some(self.interpreter.as_bytes()),
            "Expected ELF interpreter {}, found {:?}", self.interpreter, String::from_utf8_lossy(interpreter));
        Ok(ElfIdentity { class_bits: 64, machine, endian: order, interpreter: self.interpreter.into() })
    }
}

pub(super) fn verify_static_runner(path: &Path) -> Result<()> {
    let bytes = fs::read(path)?;
    let header = Elf64::parse(bytes.as_slice()).context("Expected a static ELF64 QEMU")?;
    let endian = header.endian()?;
    ensure!(matches!(header.e_type(endian), elf::ET_EXEC | elf::ET_DYN), "Expected a QEMU executable");
    let programs = header.program_headers(endian, bytes.as_slice())?;
    ensure!(programs.iter().any(|p| p.p_type(endian) == elf::PT_LOAD), "QEMU has no loadable ELF segment");
    for program in programs {
        ensure!(program.p_type(endian) != elf::PT_INTERP, "QEMU must be statically linked");
        if let Some(dynamic) = program.dynamic(endian, bytes.as_slice())? {
            ensure!(!dynamic.iter().any(|entry| entry.d_tag(endian) == elf::DT_NEEDED), "QEMU must not need shared libraries");
        }
    }
    Ok(())
}
