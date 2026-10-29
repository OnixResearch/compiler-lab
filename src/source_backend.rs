use crate::case::Case;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Swift,
    Kotlin,
}

impl Language {
    pub fn name(self) -> &'static str {
        match self {
            Self::Swift => "swift",
            Self::Kotlin => "kotlin",
        }
    }

    pub fn source_name(self) -> &'static str {
        match self {
            Self::Swift => "case.swift",
            Self::Kotlin => "Case.kt",
        }
    }

    pub fn artifact_name(self) -> &'static str {
        match self {
            Self::Swift => "program",
            Self::Kotlin => "program.jar",
        }
    }

    pub fn source(self, case: &Case) -> String {
        match self {
            Self::Swift => crate::swift::source(case),
            Self::Kotlin => crate::kotlin::source(case),
        }
    }

    pub fn backend(self, optimized: bool) -> &'static str {
        match (self, optimized) {
            (Self::Swift, false) => "swift-Onone",
            (Self::Swift, true) => "swift-O",
            (Self::Kotlin, false) => "kotlin-no-optimize",
            (Self::Kotlin, true) => "kotlin-default",
        }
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
        }
        command
    }

    pub fn execution_command(self, java: &str, artifact: &Path) -> Command {
        match self {
            Self::Swift => Command::new(artifact),
            Self::Kotlin => {
                let mut command = Command::new(java);
                command.arg("-Xint").arg("-jar").arg(artifact);
                command
            }
        }
    }
}
