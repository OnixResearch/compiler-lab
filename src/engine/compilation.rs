//! Bound compilation settings and stage results to the exact native subject.

use super::pressure;
use crate::case::Case;
use anyhow::{Context, Result, ensure};
use cranelift_codegen::isa::TargetIsa;
use cranelift_codegen::settings;
use serde::{Deserialize, Serialize};

pub const COMPILER: &str = "cranelift-codegen 0.137.0";

/// Ordinary compilation omits allocation checks and evidence capture by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum CompilationProfile {
    #[default]
    Ordinary,
    Checked,
}

impl CompilationProfile {
    pub fn mode(self, optimization: &str) -> Result<&'static str> {
        match (self, optimization) {
            (Self::Ordinary, "none") => Ok("none"),
            (Self::Ordinary, "speed") => Ok("speed"),
            (Self::Ordinary, "speed_and_size") => Ok("speed_and_size"),
            (Self::Checked, "none") => Ok("checked-none"),
            (Self::Checked, "speed") => Ok("checked-speed"),
            (Self::Checked, "speed_and_size") => Ok("checked-speed_and_size"),
            _ => anyhow::bail!("Unknown native optimization mode {optimization:?}"),
        }
    }

    pub fn from_mode(mode: &str) -> Result<(Self, &'static str)> {
        match mode {
            "none" => Ok((Self::Ordinary, "none")),
            "speed" => Ok((Self::Ordinary, "speed")),
            "speed_and_size" => Ok((Self::Ordinary, "speed_and_size")),
            "checked-none" => Ok((Self::Checked, "none")),
            "checked-speed" => Ok((Self::Checked, "speed")),
            "checked-speed_and_size" => Ok((Self::Checked, "speed_and_size")),
            _ => anyhow::bail!("Unknown native compilation mode {mode:?}"),
        }
    }

    pub fn is_checked(self) -> bool {
        self == Self::Checked
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Pass,
    Fail,
    Disabled,
    NotReached,
    Unsupported,
    Exhausted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeSettings {
    pub optimization: String,
    pub enable_verifier: bool,
    pub regalloc_checker: bool,
}

/// A stack range comes from actual allocator debug locations, not frame size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StackValueRange {
    pub value_label: u32,
    pub start: u32,
    pub end: u32,
    pub offset: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValueLocationRange {
    pub value_label: u32,
    pub start: u32,
    pub end: u32,
    pub location: String,
    pub stack_offset: Option<i64>,
}

/// This record does not prove final machine code or complete compiler correctness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompilationEvidence {
    pub schema: u32,
    pub profile: CompilationProfile,
    pub optimization: String,
    pub subject_kind: String,
    pub case_blake3: Option<String>,
    pub compiler: String,
    pub compiler_binary_blake3: String,
    pub target: String,
    pub isa_flags: Vec<String>,
    pub flags: String,
    pub requested: NativeSettings,
    pub effective: Option<NativeSettings>,
    pub ir_verification: CheckStatus,
    pub allocation_checking: CheckStatus,
    pub compilation: CheckStatus,
    pub stage: String,
    pub detail: Option<String>,
    pub clif: String,
    pub clif_blake3: String,
    pub disassembly: Option<String>,
    pub machine_code_blake3: Option<String>,
    pub stack_value_ranges: Vec<StackValueRange>,
    pub value_locations: Vec<ValueLocationRange>,
}

impl CompilationEvidence {
    pub(super) fn new(case: Option<&Case>, mode: &str) -> Result<Self> {
        let (profile, optimization) = CompilationProfile::from_mode(mode)?;
        let executable =
            std::env::current_exe().context("Locate the native compiler executable")?;
        Ok(Self {
            schema: 1,
            profile,
            optimization: optimization.to_owned(),
            subject_kind: if case.is_some() {
                "case"
            } else {
                pressure::SUBJECT
            }
            .to_owned(),
            case_blake3: case.map(case_identity).transpose()?,
            compiler: COMPILER.to_owned(),
            compiler_binary_blake3: crate::validation::hash_file(&executable)?,
            target: String::new(),
            isa_flags: vec![],
            flags: String::new(),
            requested: NativeSettings {
                optimization: optimization.to_owned(),
                enable_verifier: true,
                regalloc_checker: profile.is_checked(),
            },
            effective: None,
            ir_verification: CheckStatus::NotReached,
            allocation_checking: if profile.is_checked() {
                CheckStatus::NotReached
            } else {
                CheckStatus::Disabled
            },
            compilation: CheckStatus::NotReached,
            stage: "configuration".to_owned(),
            detail: None,
            clif: String::new(),
            clif_blake3: blake3::hash(b"").to_hex().to_string(),
            disassembly: None,
            machine_code_blake3: None,
            stack_value_ranges: vec![],
            value_locations: vec![],
        })
    }

    pub(super) fn configure(&mut self, isa: &dyn TargetIsa) {
        self.target = isa.triple().to_string();
        self.isa_flags = isa.isa_flags().iter().map(ToString::to_string).collect();
        self.flags = isa.flags().to_string();
        self.effective = Some(NativeSettings {
            optimization: match isa.flags().opt_level() {
                settings::OptLevel::None => "none",
                settings::OptLevel::Speed => "speed",
                settings::OptLevel::SpeedAndSize => "speed_and_size",
            }
            .to_owned(),
            enable_verifier: isa.flags().enable_verifier(),
            regalloc_checker: isa.flags().regalloc_checker(),
        });
    }

    fn validate(&self, mode: &str) -> Result<()> {
        let (profile, optimization) = CompilationProfile::from_mode(mode)?;
        ensure!(self.schema == 1, "The compilation evidence schema differs");
        ensure!(
            self.profile == profile && self.optimization == optimization,
            "The compilation profile or optimization differs"
        );
        ensure!(
            self.compiler == COMPILER && !self.compiler_binary_blake3.is_empty(),
            "The compilation evidence lacks compiler identity"
        );
        ensure!(
            self.clif_blake3 == blake3::hash(self.clif.as_bytes()).to_hex().as_str(),
            "The retained CLIF digest differs"
        );
        ensure!(
            self.requested
                == NativeSettings {
                    optimization: optimization.to_owned(),
                    enable_verifier: true,
                    regalloc_checker: profile.is_checked(),
                },
            "The requested native settings differ"
        );
        if let Some(effective) = &self.effective {
            ensure!(
                effective == &self.requested,
                "The effective native settings differ"
            );
            ensure!(
                !self.target.is_empty() && !self.flags.is_empty(),
                "The native target or flags are absent"
            );
        }
        ensure!(
            self.compilation != CheckStatus::NotReached,
            "The compilation never reached a result"
        );
        if self.compilation == CheckStatus::Pass {
            ensure!(
                self.effective.is_some() && !self.clif.is_empty(),
                "Successful compilation lacks effective settings or CLIF"
            );
            ensure!(
                self.ir_verification == CheckStatus::Pass,
                "The IR verifier did not pass"
            );
            ensure!(
                self.allocation_checking
                    == if profile.is_checked() {
                        CheckStatus::Pass
                    } else {
                        CheckStatus::Disabled
                    },
                "The allocation-checker result differs from the selected profile"
            );
            ensure!(
                self.machine_code_blake3.is_some() && self.disassembly.is_some(),
                "Successful compilation lacks native code evidence"
            );
        } else {
            ensure!(
                self.detail
                    .as_ref()
                    .is_some_and(|detail| !detail.is_empty()),
                "Failed compilation lacks its diagnostic"
            );
            ensure!(
                self.machine_code_blake3.is_none(),
                "Failed compilation cannot claim final code identity"
            );
        }
        Ok(())
    }

    /// Validate subject bindings for successful and failed compilations.
    pub fn validate_for_case(&self, case: &Case, mode: &str) -> Result<()> {
        case.validate()?;
        ensure!(
            self.subject_kind == "case"
                && self.case_blake3.as_deref() == Some(case_identity(case)?.as_str()),
            "The compilation evidence belongs to another Case"
        );
        self.validate(mode)
    }

    pub fn validate_for_pressure(&self, mode: &str) -> Result<()> {
        ensure!(
            self.subject_kind == pressure::SUBJECT && self.case_blake3.is_none(),
            "The compilation evidence belongs to another pressure fixture"
        );
        self.validate(mode)
    }

    /// Times and diagnostic paths do not identify the compiled subject.
    pub fn compatible_with(&self, previous: &Self) -> Result<()> {
        let mode = self.profile.mode(&self.optimization)?;
        self.validate(mode)?;
        previous.validate(mode)?;
        ensure!(
            self.subject_kind == previous.subject_kind && self.case_blake3 == previous.case_blake3,
            "The replay compilation subject differs"
        );
        ensure!(
            self.compiler == previous.compiler
                && self.compiler_binary_blake3 == previous.compiler_binary_blake3,
            "The replay compiler identity differs"
        );
        ensure!(
            self.clif_blake3 == previous.clif_blake3 && self.clif == previous.clif,
            "The replay generated CLIF differs"
        );
        ensure!(
            self.requested == previous.requested
                && self.effective == previous.effective
                && self.flags == previous.flags,
            "The replay native settings differ"
        );
        ensure!(
            self.target == previous.target && self.isa_flags == previous.isa_flags,
            "The replay target or ISA features differ"
        );
        ensure!(
            self.compilation == previous.compilation
                && self.ir_verification == previous.ir_verification
                && self.allocation_checking == previous.allocation_checking
                && self.stage == previous.stage,
            "The replay compilation stage results differ"
        );
        ensure!(
            self.machine_code_blake3 == previous.machine_code_blake3,
            "The replay final machine code differs"
        );
        Ok(())
    }
}

fn case_identity(case: &Case) -> Result<String> {
    Ok(blake3::hash(&serde_json::to_vec(case)?)
        .to_hex()
        .to_string())
}

#[derive(Debug)]
pub struct CompilationFailure {
    pub evidence: CompilationEvidence,
    pub(super) source: anyhow::Error,
}

impl std::fmt::Display for CompilationFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {:#}", self.evidence.stage, self.source)
    }
}

impl std::error::Error for CompilationFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}
