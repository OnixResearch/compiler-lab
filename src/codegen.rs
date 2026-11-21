use crate::rust_backend::UnavailableTool;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodegenConfig {
    pub gcc: Option<GccConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GccConfig {
    pub backend: PathBuf,
    pub sysroot: PathBuf,
    pub library: PathBuf,
}

#[derive(Debug, Serialize)]
pub(crate) struct FileIdentity {
    pub path: PathBuf,
    pub blake3: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct CodegenSelection {
    pub backend: FileIdentity,
    pub rustc: FileIdentity,
    pub target: String,
    pub sysroot: PathBuf,
    pub sysroot_files: Vec<FileIdentity>,
    pub gcc_config: Option<GccConfig>,
    pub library: Option<FileIdentity>,
    pub library_directory: Option<PathBuf>,
}

impl CodegenSelection {
    pub fn cranelift(sysroot: &Path, rustc: &Path, target: &str) -> Result<Self> {
        let directory = sysroot
            .join("lib/rustlib")
            .join(target)
            .join("codegen-backends");
        let entries = fs::read_dir(&directory).map_err(|error| {
            unavailable(
                "cg-clif",
                format!(
                    "No preview backend directory at {}: {error}",
                    directory.display()
                ),
            )
        })?;
        let mut libraries = Vec::new();
        for entry in entries {
            let path = entry?.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if (name.starts_with("librustc_codegen_cranelift-")
                || name.starts_with("librustc_codegen_cranelift.")
                || name.starts_with("rustc_codegen_cranelift-")
                || name.starts_with("rustc_codegen_cranelift."))
                && matches!(
                    path.extension().and_then(|extension| extension.to_str()),
                    Some("so" | "dylib" | "dll")
                )
            {
                libraries.push(path);
            }
        }
        ensure!(
            libraries.len() <= 1,
            "The selected sysroot has multiple Cranelift backend libraries"
        );
        let backend = libraries.pop().ok_or_else(|| unavailable(
            "cg-clif", format!("Install rustc-codegen-cranelift-preview for the selected toolchain. No backend exists in {}", directory.display()),
        ))?;
        Self::resolve(&backend, sysroot, rustc, target, None)
    }

    pub fn gcc(config: Option<&GccConfig>, rustc: &Path, target: &str) -> Result<Self> {
        let config = config.ok_or_else(|| {
            unavailable(
                "cg-gcc",
                "Set the GCC backend, sysroot, and libgccjit library paths".to_owned(),
            )
        })?;
        Self::resolve(
            &config.backend,
            &config.sysroot,
            rustc,
            target,
            Some(config),
        )
    }

    fn resolve(
        backend: &Path,
        sysroot: &Path,
        rustc: &Path,
        target: &str,
        gcc: Option<&GccConfig>,
    ) -> Result<Self> {
        let tool = if gcc.is_some() { "cg-gcc" } else { "cg-clif" };
        let backend = required_file(backend, tool, "codegen backend")?;
        let sysroot = sysroot.canonicalize().map_err(|error| {
            unavailable(
                tool,
                format!("Cannot resolve sysroot {}: {error}", sysroot.display()),
            )
        })?;
        let directory = sysroot.join("lib/rustlib").join(target).join("lib");
        let entries = fs::read_dir(&directory).map_err(|error| {
            unavailable(
                tool,
                format!(
                    "No target sysroot libraries at {}: {error}",
                    directory.display()
                ),
            )
        })?;
        let mut files = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if path.is_file() {
                files.push(path);
            }
        }
        files.sort();
        for (unhashed, prefix) in [("libcore.rlib", "libcore-"), ("libstd.rlib", "libstd-")] {
            if !files.iter().any(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name == unhashed || (name.starts_with(prefix) && name.ends_with(".rlib"))
                    })
            }) {
                return Err(unavailable(
                    tool,
                    format!(
                        "The target sysroot has no {prefix}*.rlib at {}",
                        directory.display()
                    ),
                )
                .into());
            }
        }
        // Keep entry paths so later checks follow their current library targets.
        let sysroot_files = files
            .into_iter()
            .map(identity_at_path)
            .collect::<Result<Vec<_>>>()?;
        let library = gcc
            .map(|config| required_file(&config.library, tool, "GCC library"))
            .transpose()?;
        let library_directory = library
            .as_ref()
            .and_then(|file| file.path.parent())
            .map(Path::to_owned);
        Ok(Self {
            backend,
            rustc: file_identity(rustc)?,
            target: target.to_owned(),
            sysroot,
            sysroot_files,
            gcc_config: gcc.cloned(),
            library,
            library_directory,
        })
    }

    pub fn flags(&self, opt_level: u8) -> Result<Vec<String>> {
        let backend = flag_path(&self.backend.path)?;
        let sysroot = flag_path(&self.sysroot)?;
        Ok(vec![
            format!("-Copt-level={opt_level}"),
            "-Cpanic=abort".to_owned(),
            format!("-Zcodegen-backend={backend}"),
            "--sysroot".to_owned(),
            sysroot.to_owned(),
        ])
    }

    pub fn configure(&self, command: &mut Command, flags: &[String]) {
        command.env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"));
        command.env("CARGO_PROFILE_DEV_PANIC", "abort");
        command
            .env("CARGO_PROFILE_DEV_CODEGEN_BACKEND", &self.backend.path)
            .arg("-Zcodegen-backend");
        if let (Some(library), Some(directory)) = (&self.library, &self.library_directory) {
            command
                .env("CG_GCCJIT_LIBRARY_PATH", &library.path)
                .env("GCC_PATH", directory)
                .env("LIBRARY_PATH", directory)
                .env("LD_LIBRARY_PATH", directory)
                .env("DYLD_LIBRARY_PATH", directory);
        }
    }
}

fn flag_path(path: &Path) -> Result<&str> {
    let value = path.to_str().context("A codegen path is not valid UTF-8")?;
    ensure!(
        !value.contains('\x1f'),
        "A codegen path contains the Rust flag separator"
    );
    Ok(value)
}

fn required_file(path: &Path, tool: &str, role: &str) -> Result<FileIdentity> {
    if !path.is_file() {
        return Err(unavailable(
            tool,
            format!("No {role} file exists at {}", path.display()),
        )
        .into());
    }
    file_identity(path)
}

fn unavailable(tool: &str, detail: String) -> UnavailableTool {
    UnavailableTool {
        tool: tool.to_owned(),
        detail,
    }
}

fn file_identity(path: &Path) -> Result<FileIdentity> {
    let path = path
        .canonicalize()
        .with_context(|| format!("Resolve file {}", path.display()))?;
    identity_at_path(path)
}

fn identity_at_path(path: PathBuf) -> Result<FileIdentity> {
    let mut file = File::open(&path)
        .with_context(|| format!("Cannot open the file identity input {}", path.display()))?;
    let mut hash = blake3::Hasher::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(FileIdentity {
        path,
        blake3: hash.finalize().to_hex().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gcc_requires_complete_files_and_target_sysroot() {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            CodegenSelection::gcc(None, directory.path(), "host")
                .unwrap_err()
                .downcast_ref::<UnavailableTool>()
                .is_some()
        );
        let config = GccConfig {
            backend: directory.path().join("backend.so"),
            sysroot: directory.path().join("sysroot"),
            library: directory.path().join("libgccjit.so"),
        };
        fs::write(&config.backend, b"backend identity").unwrap();
        fs::create_dir_all(config.sysroot.join("lib/rustlib/host/lib")).unwrap();
        assert!(
            CodegenSelection::gcc(Some(&config), &config.backend, "host")
                .unwrap_err()
                .downcast_ref::<UnavailableTool>()
                .is_some()
        );
        let libraries = config.sysroot.join("lib/rustlib/host/lib");
        for name in ["libcore-test.rlib", "libstd-test.rlib"] {
            fs::write(libraries.join(name), b"sysroot identity").unwrap();
        }
        assert!(
            CodegenSelection::gcc(Some(&config), &config.backend, "host")
                .unwrap_err()
                .downcast_ref::<UnavailableTool>()
                .is_some()
        );
        assert!(serde_json::from_str::<GccConfig>(r#"{"backend":"b","sysroot":"s"}"#).is_err());
    }

    #[test]
    fn absent_preview_does_not_select_another_backend() {
        let directory = tempfile::tempdir().unwrap();
        let backends = directory.path().join("lib/rustlib/host/codegen-backends");
        fs::create_dir_all(&backends).unwrap();
        fs::write(backends.join("librustc_codegen_llvm.so"), b"not Cranelift").unwrap();
        assert!(
            CodegenSelection::cranelift(directory.path(), directory.path(), "host")
                .unwrap_err()
                .downcast_ref::<UnavailableTool>()
                .is_some()
        );
    }
}
