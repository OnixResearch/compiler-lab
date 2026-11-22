use super::super::Outcome;
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Adapter {
    Mantle,
    Crane,
    Crate2nix,
    Naersk,
    Nixpkgs,
    Buck2,
    Bazel,
    BazelRulesRs,
}

impl Adapter {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mantle => "mantle",
            Self::Crane => "crane",
            Self::Crate2nix => "crate2nix",
            Self::Naersk => "naersk",
            Self::Nixpkgs => "nixpkgs",
            Self::Buck2 => "buck2",
            Self::Bazel => "bazel",
            Self::BazelRulesRs => "bazel-rules-rs",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setup {
    pub schema: u32,
    pub root: PathBuf,
    pub sources: BTreeMap<String, PathBuf>,
    pub tools: BTreeMap<String, PathBuf>,
    pub identities: BTreeMap<String, String>,
    pub cargo_home: PathBuf,
    pub toolchain: PathBuf,
    pub target: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildRequest {
    pub adapter: Adapter,
    pub source: PathBuf,
    pub state: PathBuf,
    pub evidence: PathBuf,
    pub project: String,
    pub revision: String,
    pub profile: String,
    pub features: Vec<String>,
    pub target: String,
    pub offline: bool,
    pub fresh: bool,
    pub control: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildResult {
    pub outcome: Outcome,
    pub products: Vec<PathBuf>,
    pub tests_passed: bool,
    pub native_report: serde_json::Value,
    pub reuse: serde_json::Value,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Product {
    pub path: PathBuf,
    pub blake3: String,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub checked: bool,
}

#[derive(Debug, Serialize)]
pub struct Stage {
    pub request: BuildRequest,
    pub upstream: Option<BuildResult>,
    pub products: Vec<Product>,
    pub outcome: Outcome,
    pub expected_negative: bool,
    pub detail: String,
}

pub fn control_outcome(control: Option<&str>, outcome: Outcome) -> bool {
    match control {
        Some("compile-failure" | "invalid-dependency" | "stale-generation") => {
            outcome == Outcome::Fail
        }
        Some("timeout") => outcome == Outcome::Timeout,
        Some(_) => false,
        None => outcome == Outcome::Pass,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_do_not_accept_missing_tools() {
        for control in [
            "compile-failure",
            "invalid-dependency",
            "stale-generation",
            "timeout",
        ] {
            assert!(!control_outcome(Some(control), Outcome::Unavailable));
            assert!(!control_outcome(Some(control), Outcome::Unsupported));
            assert!(!control_outcome(Some(control), Outcome::HarnessError));
            assert!(!control_outcome(Some(control), Outcome::Pass));
        }
    }

    #[test]
    fn timeout_is_not_compilation_failure() {
        assert!(!control_outcome(Some("compile-failure"), Outcome::Timeout));
        assert!(control_outcome(Some("timeout"), Outcome::Timeout));
        assert!(control_outcome(Some("compile-failure"), Outcome::Fail));
    }
}
