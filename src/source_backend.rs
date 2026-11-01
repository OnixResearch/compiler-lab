use crate::case::Case;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

pub fn executable_artifact(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() || metadata.len() == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn invalidate_artifact(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Swift,
    Kotlin,
    Go,
    Java,
    Zig,
    Ocaml,
    Haskell,
    Javascript,
}

impl Language {
    pub fn name(self) -> &'static str {
        match self {
            Self::Swift => "swift",
            Self::Kotlin => "kotlin",
            Self::Go => "go",
            Self::Java => "java",
            Self::Zig => "zig",
            Self::Ocaml => "ocaml",
            Self::Haskell => "haskell",
            Self::Javascript => "javascript",
        }
    }

    pub fn source_name(self) -> &'static str {
        match self {
            Self::Swift => "case.swift",
            Self::Kotlin => "Case.kt",
            Self::Go => "case.go",
            Self::Java => "Case.java",
            Self::Zig => "case.zig",
            Self::Ocaml => "case.ml",
            Self::Haskell => "case.hs",
            Self::Javascript => "case.js",
        }
    }

    pub fn artifact_name(self) -> &'static str {
        match self {
            Self::Java => "classes",
            Self::Kotlin => "program.jar",
            Self::Javascript => "case.js",
            _ => "program",
        }
    }

    pub fn artifact_is_eligible(self, artifact: &Path) -> bool {
        match self {
            Self::Java => std::fs::metadata(artifact.join("Case.class"))
                .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0),
            Self::Kotlin | Self::Javascript => std::fs::metadata(artifact)
                .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0),
            _ => executable_artifact(artifact),
        }
    }

    pub fn source(self, case: &Case) -> String {
        match self {
            Self::Swift => crate::swift::source(case),
            Self::Kotlin => crate::kotlin::source(case),
            Self::Go => crate::go::source(case),
            Self::Java => crate::java::source(case),
            Self::Zig => crate::zig::source(case),
            Self::Ocaml => crate::ocaml::source(case),
            Self::Haskell => crate::haskell::source(case),
            Self::Javascript => crate::javascript::source(case),
        }
    }

    pub fn backend(self, optimized: bool) -> &'static str {
        match (self, optimized) {
            (Self::Swift, false) => "swift-Onone",
            (Self::Swift, true) => "swift-O",
            (Self::Kotlin, false) => "kotlin-no-optimize",
            (Self::Kotlin, true) => "kotlin-default",
            (Self::Go, false) => "go-debug",
            (Self::Go, true) => "go-release",
            (Self::Java, false) => "java-interpreted",
            (Self::Java, true) => "java-default",
            (Self::Zig, false) => "zig-Debug",
            (Self::Zig, true) => "zig-ReleaseSafe",
            (Self::Ocaml, false) => "ocaml-classic",
            (Self::Ocaml, true) => "ocaml-O3",
            (Self::Haskell, false) => "haskell-O0",
            (Self::Haskell, true) => "haskell-O2",
            (Self::Javascript, _) => "javascript-node",
        }
    }

    pub fn has_optimized(self) -> bool {
        !matches!(self, Self::Javascript)
    }

    pub fn runtime_only(self) -> bool {
        matches!(self, Self::Javascript)
    }

    pub fn compile_command(
        self,
        compiler: &str,
        optimized: bool,
        source: &Path,
        artifact: &Path,
    ) -> Command {
        let mut command = Command::new(compiler);
        match self {
            Self::Swift => {
                command
                    .arg(if optimized { "-O" } else { "-Onone" })
                    .arg(source)
                    .arg("-o")
                    .arg(artifact);
            }
            Self::Kotlin => {
                command.arg(source);
                if !optimized {
                    command.arg("-Xno-optimize");
                }
                command.arg("-include-runtime").arg("-d").arg(artifact);
            }
            Self::Go => {
                command.arg("build");
                if !optimized {
                    command.arg("-gcflags=all=-N -l");
                }
                command.arg("-o").arg(artifact).arg(source);
            }
            Self::Java => {
                command.arg("-g").arg("-d").arg(artifact).arg(source);
            }
            Self::Zig => {
                command
                    .arg("build-exe")
                    .arg("-O")
                    .arg(if optimized { "ReleaseSafe" } else { "Debug" })
                    .arg(source)
                    .arg(format!("-femit-bin={}", artifact.display()));
            }
            Self::Ocaml => {
                if optimized {
                    command.arg("-O3");
                } else {
                    command.args(["-Oclassic", "-inline", "0"]);
                }
                command.arg(source).arg("-o").arg(artifact);
            }
            Self::Haskell => {
                command
                    .arg(if optimized { "-O2" } else { "-O0" })
                    .arg(source)
                    .arg("-o")
                    .arg(artifact);
            }
            Self::Javascript => {}
        }
        command
    }

    pub fn execution_command(self, runtime: &str, artifact: &Path, optimized: bool) -> Command {
        match self {
            Self::Swift | Self::Go | Self::Zig | Self::Ocaml | Self::Haskell => {
                Command::new(artifact)
            }
            Self::Kotlin => {
                let mut command = Command::new(runtime);
                command.arg("-Xint").arg("-jar").arg(artifact);
                command
            }
            Self::Java => {
                let mut command = Command::new(runtime);
                if !optimized {
                    command.arg("-Xint");
                }
                command.arg("-cp").arg(artifact).arg("Case");
                command
            }
            Self::Javascript => {
                let mut command = Command::new(runtime);
                command.arg(artifact);
                command
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CCompiler {
    pub name: String,
    pub program: String,
    pub arguments: Vec<String>,
}

impl CCompiler {
    pub fn selected(program: &str) -> Self {
        Self {
            name: "selected".to_owned(),
            program: program.to_owned(),
            arguments: Vec::new(),
        }
    }

    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.arguments);
        command
    }

    pub fn compile_command(
        &self,
        cpp: bool,
        optimization: u8,
        source: &Path,
        artifact: &Path,
    ) -> Command {
        let mut command = self.command();
        command
            .arg(if cpp { "-std=c++20" } else { "-std=c11" })
            .arg(format!("-O{optimization}"))
            .arg(source)
            .arg("-o")
            .arg(artifact);
        command
    }
}

pub fn c_compilers(program: &str, cpp: bool, matrix: bool, zig: &str) -> Vec<CCompiler> {
    let mut result = vec![CCompiler::selected(program)];
    if matrix {
        for name in if cpp {
            &["clang++", "g++"][..]
        } else {
            &["clang", "gcc", "tcc"][..]
        } {
            result.push(CCompiler {
                name: (*name).to_owned(),
                program: (*name).to_owned(),
                arguments: Vec::new(),
            });
        }
        result.push(CCompiler {
            name: if cpp { "zig-cpp" } else { "zig-cc" }.to_owned(),
            program: zig.to_owned(),
            arguments: vec![if cpp { "c++" } else { "cc" }.to_owned()],
        });
    }
    result
}

pub fn tool_identity(
    program: &str,
    arguments: &[&str],
    timeout: std::time::Duration,
) -> serde_json::Value {
    match crate::validation::find_tool(program) {
        Ok(path) => {
            let hash = crate::validation::hash_file(&path);
            let mut command = Command::new(&path);
            command.args(arguments);
            let version = crate::process::run_command(&mut command, timeout);
            serde_json::json!({
                "requested": program,
                "path": path,
                "resolved": std::fs::canonicalize(&path).ok(),
                "blake3": hash.as_ref().ok(),
                "identity_error": hash.err().map(|error| format!("{error:#}")),
                "version_command": format!("{command:?}"),
                "version": version.as_ref().ok(),
                "version_error": version.err().map(|error| format!("{error:#}")),
            })
        }
        Err(error) => serde_json::json!({
            "requested": program,
            "path": null,
            "outcome": "unavailable",
            "detail": format!("{error:#}"),
        }),
    }
}

pub fn parse_values(stdout: &str, input_count: usize) -> anyhow::Result<Vec<u64>> {
    use anyhow::{Context, ensure};
    let mut values = Vec::with_capacity(input_count);
    for (index, value) in stdout.lines().enumerate() {
        ensure!(index < input_count, "The executable returned extra results");
        ensure!(
            !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()),
            "Input index {index} has an invalid unsigned decimal result"
        );
        values.push(
            value
                .parse::<u64>()
                .with_context(|| format!("Input index {index} exceeds u64"))?,
        );
    }
    ensure!(
        values.len() == input_count,
        "The executable returned {} results for {input_count} inputs",
        values.len()
    );
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_preserves_unsigned_boundaries_and_rejects_invalid_values() {
        assert_eq!(
            parse_values("0\n18446744073709551615\n", 2).unwrap(),
            [0, u64::MAX]
        );
        for value in [
            "-1",
            "+1",
            "18446744073709551616",
            "1.0",
            "0x1",
            " 1",
            "1 2",
            "NaN",
            "",
        ] {
            assert!(parse_values(value, 1).is_err(), "{value:?}");
        }
    }

    #[test]
    fn every_input_requires_exactly_one_result() {
        assert!(parse_values("1\n", 2).is_err());
        assert!(parse_values("1\n2\n", 1).is_err());
        assert!(parse_values("1\n\n", 1).is_err());
        assert!(parse_values("", 1).is_err());
    }
}
