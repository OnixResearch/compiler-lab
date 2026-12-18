//! Content-addressed silicon kernel & MIR-to-Lean qualification manifest
//! (`SiliconQualificationManifestV1`) for Derive-the-World Wave 14
//! (`derive-world-silicon-rsi-continuum`).
//!
//! Binds:
//! 1. `sm_121a` MXFP8 small-M CUDA-graph qualification (`extensions/mxfp8_small_m/qualify.py`,
//!    `M <= 8, N * K <= 8_388_608`).
//! 2. Exhaustive 65,536-pair FP8 E4M3FN x UE8M0 -> BF16 bit-exact Engram qualification
//!    (`extensions/engram_fast/qualify.py`, strictly requiring `verified_pairs == 65_536` and
//!    `bit_differences == 0`).
//! 3. `vein_equiv` / `vein_mir` local content-addressed proof-input reuse
//!    (`reuse-local-content-addressed-proof-inputs`) bound to the persistent Lean 4 server
//!    session (`add-cargo-crate-mir-and-persistent-lean-server`).
//!
//! Every verification entry point fails closed on missing or unqualified `sm_121a` kernels,
//! incomplete Engram pair coverage (`!= 65_536`), unapproved Lean axioms, forbidden tokens,
//! or tampered proof-input / manifest BLAKE3 digests.

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use crate::derivation_repro::{BLAKE3_HEX_LEN, is_canonical_blake3_hex};
use crate::validation::vein_equiv::ALLOWED_AXIOMS;
use crate::validation::vein_mir::MIR_BRIDGE_SCHEMA_VERSION;

/// Canonical schema version for Wave 14 silicon & MIR-to-Lean qualification manifests.
pub const SILICON_QUAL_MANIFEST_SCHEMA_V1: &str = "compiler-lab.silicon-qual-manifest.v1";

/// Domain separation tag for `Mxfp8SmallMQualification` receipts.
pub const MXFP8_RECEIPT_DOMAIN_V1: &str = "compiler-lab.silicon-qual.mxfp8-small-m.v1";
/// Domain separation tag for `EngramBitExactQualification` receipts.
pub const ENGRAM_RECEIPT_DOMAIN_V1: &str = "compiler-lab.silicon-qual.engram-fast.v1";
/// Domain separation tag for local content-addressed proof-input sets.
pub const PROOF_INPUT_SET_DOMAIN_V1: &str = "compiler-lab.silicon-qual.proof-inputs.v1";
/// Domain separation tag for `VeinMirLeanQualification` receipts.
pub const VEIN_MIR_LEAN_RECEIPT_DOMAIN_V1: &str = "compiler-lab.silicon-qual.vein-mir-lean.v1";
/// Domain separation tag for the top-level `SiliconQualificationManifestV1` digest.
pub const SILICON_QUAL_MANIFEST_DOMAIN_V1: &str = "compiler-lab.silicon-qual-manifest.v1";

/// Required CUDA compute architecture for Wave 14 MXFP8 small-M kernel qualification.
pub const REQUIRED_SM_ARCH: &str = "sm_121a";
/// Relative path to the MXFP8 small-M qualification driver in `compiler-lab`.
pub const MXFP8_SMALL_M_QUALIFY_PATH: &str = "extensions/mxfp8_small_m/qualify.py";
/// Expected MXFP8 small-M qualification profile identifier.
pub const MXFP8_SMALL_M_PROFILE: &str = "mxfp8-small-m-sm121a-v2-cudagraph-gated";
/// Maximum batch dimension `M` eligible for the narrow CUDA-graph small-M dispatch gate.
pub const MXFP8_MAX_M: u32 = 8;
/// Maximum weight matrix element count (`N * K`) eligible for the narrow CUDA-graph gate.
pub const MXFP8_MAX_WEIGHT_ELEMS: u64 = 8_388_608;

/// Relative path to the Engram fast-reader qualification driver in `compiler-lab`.
pub const ENGRAM_FAST_QUALIFY_PATH: &str = "extensions/engram_fast/qualify.py";
/// Expected Engram qualification profile identifier.
pub const ENGRAM_FAST_PROFILE: &str = "engram-fast-fp8-ue8m0-bf16-v1";
/// Exhaustive FP8 E4M3FN (256) x UE8M0 (256) domain cardinality strictly enforced by the gate.
pub const ENGRAM_EXHAUSTIVE_PAIRS: u32 = 65_536;

fn validate_hex64(value: &str, field: &str) -> Result<()> {
    ensure!(
        is_canonical_blake3_hex(value),
        "{field} must be a canonical {BLAKE3_HEX_LEN}-char lowercase hex digest, got '{value}'"
    );
    Ok(())
}

fn validate_non_empty(value: &str, field: &str) -> Result<()> {
    ensure!(
        !value.trim().is_empty() && !value.bytes().any(|b| b.is_ascii_control()),
        "{field} must be non-empty printable text"
    );
    Ok(())
}

fn push_framed(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    hasher.update(&len.to_le_bytes());
    hasher.update(bytes);
}

fn push_bool(hasher: &mut blake3::Hasher, value: bool) {
    hasher.update(&[u8::from(value)]);
}

/// Qualification receipt from `extensions/mxfp8_small_m/qualify.py` on `sm_121a`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mxfp8SmallMQualification {
    pub qualify_script: String,
    pub profile: String,
    pub target_arch: String,
    pub cu_sha256: String,
    pub patch_sha256: String,
    pub summary_sha256: String,
    pub static_invariants_passed: bool,
    pub cuda_graph_verified: bool,
    pub negative_control_passed: bool,
    pub max_m: u32,
    pub max_weight_elems: u64,
    pub passed: bool,
    pub receipt_blake3: String,
}

impl Mxfp8SmallMQualification {
    /// Seal and verify an `sm_121a` MXFP8 small-M CUDA-graph qualification receipt.
    #[allow(clippy::too_many_arguments)]
    pub fn seal(
        target_arch: impl Into<String>,
        cu_sha256: impl Into<String>,
        patch_sha256: impl Into<String>,
        summary_sha256: impl Into<String>,
        static_invariants_passed: bool,
        cuda_graph_verified: bool,
        negative_control_passed: bool,
        max_m: u32,
        max_weight_elems: u64,
        passed: bool,
    ) -> Result<Self> {
        let mut receipt = Self {
            qualify_script: MXFP8_SMALL_M_QUALIFY_PATH.to_owned(),
            profile: MXFP8_SMALL_M_PROFILE.to_owned(),
            target_arch: target_arch.into(),
            cu_sha256: cu_sha256.into(),
            patch_sha256: patch_sha256.into(),
            summary_sha256: summary_sha256.into(),
            static_invariants_passed,
            cuda_graph_verified,
            negative_control_passed,
            max_m,
            max_weight_elems,
            passed,
            receipt_blake3: String::new(),
        };
        receipt.receipt_blake3 = receipt.compute_receipt_blake3();
        receipt.verify()?;
        Ok(receipt)
    }

    /// Recompute the domain-separated BLAKE3 digest over all MXFP8 qualification fields.
    #[must_use]
    pub fn compute_receipt_blake3(&self) -> String {
        let mut h = blake3::Hasher::new();
        push_framed(&mut h, MXFP8_RECEIPT_DOMAIN_V1.as_bytes());
        push_framed(&mut h, self.qualify_script.as_bytes());
        push_framed(&mut h, self.profile.as_bytes());
        push_framed(&mut h, self.target_arch.as_bytes());
        push_framed(&mut h, self.cu_sha256.as_bytes());
        push_framed(&mut h, self.patch_sha256.as_bytes());
        push_framed(&mut h, self.summary_sha256.as_bytes());
        push_bool(&mut h, self.static_invariants_passed);
        push_bool(&mut h, self.cuda_graph_verified);
        push_bool(&mut h, self.negative_control_passed);
        h.update(&self.max_m.to_le_bytes());
        h.update(&self.max_weight_elems.to_le_bytes());
        push_bool(&mut h, self.passed);
        h.finalize().to_hex().to_string()
    }

    /// Fail-closed verification of the `sm_121a` MXFP8 small-M CUDA-graph receipt.
    pub fn verify(&self) -> Result<()> {
        ensure!(
            self.qualify_script == MXFP8_SMALL_M_QUALIFY_PATH,
            "mxfp8 qualify_script must be '{MXFP8_SMALL_M_QUALIFY_PATH}', got '{}'",
            self.qualify_script
        );
        ensure!(
            self.profile == MXFP8_SMALL_M_PROFILE,
            "mxfp8 profile must be '{MXFP8_SMALL_M_PROFILE}', got '{}'",
            self.profile
        );
        ensure!(
            self.target_arch == REQUIRED_SM_ARCH,
            "unqualified MXFP8 target_arch '{}': Wave 14 requires '{REQUIRED_SM_ARCH}'",
            self.target_arch
        );
        validate_hex64(&self.cu_sha256, "mxfp8.cu_sha256")?;
        validate_hex64(&self.patch_sha256, "mxfp8.patch_sha256")?;
        validate_hex64(&self.summary_sha256, "mxfp8.summary_sha256")?;
        validate_hex64(&self.receipt_blake3, "mxfp8.receipt_blake3")?;
        ensure!(
            self.static_invariants_passed,
            "MXFP8 static kernel & vLLM invariants did not pass"
        );
        ensure!(
            self.cuda_graph_verified,
            "MXFP8 CUDA-graph capture/replay parity not verified"
        );
        ensure!(
            self.negative_control_passed,
            "MXFP8 1-bit adversarial negative control did not pass"
        );
        ensure!(
            self.max_m >= 1 && self.max_m <= MXFP8_MAX_M,
            "MXFP8 max_m={} violates narrow dispatch bound 1..={MXFP8_MAX_M}",
            self.max_m
        );
        ensure!(
            self.max_weight_elems >= 1 && self.max_weight_elems <= MXFP8_MAX_WEIGHT_ELEMS,
            "MXFP8 max_weight_elems={} violates narrow dispatch bound 1..={MXFP8_MAX_WEIGHT_ELEMS}",
            self.max_weight_elems
        );
        ensure!(
            self.passed,
            "MXFP8 sm_121a qualification receipt reported passed=false"
        );
        let expected = self.compute_receipt_blake3();
        ensure!(
            self.receipt_blake3 == expected,
            "mxfp8.receipt_blake3 mismatch (possible tamper): expected {expected}, got {}",
            self.receipt_blake3
        );
        Ok(())
    }
}

/// Qualification receipt from `extensions/engram_fast/qualify.py` enforcing exhaustive
/// 65,536-pair FP8 E4M3FN x UE8M0 -> BF16 bit-exact parity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngramBitExactQualification {
    pub qualify_script: String,
    pub profile: String,
    pub source_sha256: String,
    pub summary_sha256: String,
    pub verified_pairs: u32,
    pub bit_differences: u64,
    pub stage_batch_parity_passed: bool,
    pub negative_control_passed: bool,
    pub passed: bool,
    pub receipt_blake3: String,
}

impl EngramBitExactQualification {
    /// Seal and verify an exhaustive 65,536-pair Engram FP8+UE8M0->BF16 qualification receipt.
    #[allow(clippy::too_many_arguments)]
    pub fn seal(
        source_sha256: impl Into<String>,
        summary_sha256: impl Into<String>,
        verified_pairs: u32,
        bit_differences: u64,
        stage_batch_parity_passed: bool,
        negative_control_passed: bool,
        passed: bool,
    ) -> Result<Self> {
        let mut receipt = Self {
            qualify_script: ENGRAM_FAST_QUALIFY_PATH.to_owned(),
            profile: ENGRAM_FAST_PROFILE.to_owned(),
            source_sha256: source_sha256.into(),
            summary_sha256: summary_sha256.into(),
            verified_pairs,
            bit_differences,
            stage_batch_parity_passed,
            negative_control_passed,
            passed,
            receipt_blake3: String::new(),
        };
        receipt.receipt_blake3 = receipt.compute_receipt_blake3();
        receipt.verify()?;
        Ok(receipt)
    }

    /// Recompute the domain-separated BLAKE3 digest over all Engram qualification fields.
    #[must_use]
    pub fn compute_receipt_blake3(&self) -> String {
        let mut h = blake3::Hasher::new();
        push_framed(&mut h, ENGRAM_RECEIPT_DOMAIN_V1.as_bytes());
        push_framed(&mut h, self.qualify_script.as_bytes());
        push_framed(&mut h, self.profile.as_bytes());
        push_framed(&mut h, self.source_sha256.as_bytes());
        push_framed(&mut h, self.summary_sha256.as_bytes());
        h.update(&self.verified_pairs.to_le_bytes());
        h.update(&self.bit_differences.to_le_bytes());
        push_bool(&mut h, self.stage_batch_parity_passed);
        push_bool(&mut h, self.negative_control_passed);
        push_bool(&mut h, self.passed);
        h.finalize().to_hex().to_string()
    }

    /// Fail-closed verification strictly enforcing `verified_pairs == 65_536` and
    /// `bit_differences == 0`.
    pub fn verify(&self) -> Result<()> {
        ensure!(
            self.qualify_script == ENGRAM_FAST_QUALIFY_PATH,
            "engram qualify_script must be '{ENGRAM_FAST_QUALIFY_PATH}', got '{}'",
            self.qualify_script
        );
        ensure!(
            self.profile == ENGRAM_FAST_PROFILE,
            "engram profile must be '{ENGRAM_FAST_PROFILE}', got '{}'",
            self.profile
        );
        validate_hex64(&self.source_sha256, "engram.source_sha256")?;
        validate_hex64(&self.summary_sha256, "engram.summary_sha256")?;
        validate_hex64(&self.receipt_blake3, "engram.receipt_blake3")?;
        ensure!(
            self.verified_pairs == ENGRAM_EXHAUSTIVE_PAIRS,
            "engram verified_pairs={} != required exhaustive {ENGRAM_EXHAUSTIVE_PAIRS}",
            self.verified_pairs
        );
        ensure!(
            self.bit_differences == 0,
            "engram FP8+UE8M0->BF16 bit_differences={} must be 0",
            self.bit_differences
        );
        ensure!(
            self.stage_batch_parity_passed,
            "engram_stage_batch parity did not pass"
        );
        ensure!(
            self.negative_control_passed,
            "engram 1-bit BF16 flip negative control did not pass"
        );
        ensure!(
            self.passed,
            "engram qualification receipt reported passed=false"
        );
        let expected = self.compute_receipt_blake3();
        ensure!(
            self.receipt_blake3 == expected,
            "engram.receipt_blake3 mismatch (possible tamper): expected {expected}, got {}",
            self.receipt_blake3
        );
        Ok(())
    }
}

/// Classification of one local content-addressed proof input reused across
/// `vein_mir` and `vein_equiv` verification runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofInputKind {
    VeinMirJson,
    VeinEquivCert,
    LeanAxiomAudit,
}

impl ProofInputKind {
    #[must_use]
    pub const fn as_tag(self) -> &'static str {
        match self {
            Self::VeinMirJson => "vein_mir_json",
            Self::VeinEquivCert => "vein_equiv_cert",
            Self::LeanAxiomAudit => "lean_axiom_audit",
        }
    }
}

/// One local content-addressed proof input (`reuse-local-content-addressed-proof-inputs`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProofInputReuseEntry {
    pub artifact_id: String,
    pub kind: ProofInputKind,
    pub content_blake3: String,
    pub reused_from_local_cache: bool,
}

/// Qualification receipt binding `vein_mir` + `vein_equiv` local content-addressed
/// proof-input reuse and the persistent Lean 4 server session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VeinMirLeanQualification {
    pub mir_bridge_schema_version: u32,
    pub mir_export_blake3: String,
    pub equiv_cert_blake3: String,
    pub lean_bin_blake3: String,
    pub persistent_lean_server_session_id: String,
    pub persistent_lean_server_protocol_blake3: String,
    pub local_proof_inputs_reused: bool,
    pub proof_inputs: Vec<ProofInputReuseEntry>,
    pub proof_input_set_blake3: String,
    pub observed_axioms: Vec<String>,
    pub forbidden_token_count: usize,
    pub theorem_count: usize,
    pub passed: bool,
    pub receipt_blake3: String,
}

impl VeinMirLeanQualification {
    /// Deterministically compute the BLAKE3 digest over the sorted local content-addressed
    /// proof inputs and the persistent Lean server session binding.
    #[must_use]
    pub fn compute_proof_input_set_blake3(
        persistent_lean_server_session_id: &str,
        persistent_lean_server_protocol_blake3: &str,
        proof_inputs: &[ProofInputReuseEntry],
    ) -> String {
        let mut h = blake3::Hasher::new();
        push_framed(&mut h, PROOF_INPUT_SET_DOMAIN_V1.as_bytes());
        push_framed(&mut h, persistent_lean_server_session_id.as_bytes());
        push_framed(&mut h, persistent_lean_server_protocol_blake3.as_bytes());
        let count = u64::try_from(proof_inputs.len()).unwrap_or(u64::MAX);
        h.update(&count.to_le_bytes());
        for entry in proof_inputs {
            push_framed(&mut h, entry.artifact_id.as_bytes());
            push_framed(&mut h, entry.kind.as_tag().as_bytes());
            push_framed(&mut h, entry.content_blake3.as_bytes());
            push_bool(&mut h, entry.reused_from_local_cache);
        }
        h.finalize().to_hex().to_string()
    }

    /// Seal and verify a `vein_mir` + `vein_equiv` proof-input reuse and persistent Lean server receipt.
    ///
    /// Canonicalizes `proof_inputs` by `artifact_id` and `observed_axioms` lexicographically
    /// before hashing.
    #[allow(clippy::too_many_arguments)]
    pub fn seal(
        mir_export_blake3: impl Into<String>,
        equiv_cert_blake3: impl Into<String>,
        lean_bin_blake3: impl Into<String>,
        persistent_lean_server_session_id: impl Into<String>,
        persistent_lean_server_protocol_blake3: impl Into<String>,
        local_proof_inputs_reused: bool,
        mut proof_inputs: Vec<ProofInputReuseEntry>,
        mut observed_axioms: Vec<String>,
        forbidden_token_count: usize,
        theorem_count: usize,
        passed: bool,
    ) -> Result<Self> {
        proof_inputs.sort_by(|a, b| a.artifact_id.cmp(&b.artifact_id));
        observed_axioms.sort();
        observed_axioms.dedup();

        let session_id = persistent_lean_server_session_id.into();
        let protocol_blake3 = persistent_lean_server_protocol_blake3.into();
        let proof_input_set_blake3 =
            Self::compute_proof_input_set_blake3(&session_id, &protocol_blake3, &proof_inputs);

        let mut receipt = Self {
            mir_bridge_schema_version: MIR_BRIDGE_SCHEMA_VERSION,
            mir_export_blake3: mir_export_blake3.into(),
            equiv_cert_blake3: equiv_cert_blake3.into(),
            lean_bin_blake3: lean_bin_blake3.into(),
            persistent_lean_server_session_id: session_id,
            persistent_lean_server_protocol_blake3: protocol_blake3,
            local_proof_inputs_reused,
            proof_inputs,
            proof_input_set_blake3,
            observed_axioms,
            forbidden_token_count,
            theorem_count,
            passed,
            receipt_blake3: String::new(),
        };
        receipt.receipt_blake3 = receipt.compute_receipt_blake3();
        receipt.verify()?;
        Ok(receipt)
    }

    /// Recompute the domain-separated BLAKE3 digest over all `vein_mir` / `vein_equiv` fields.
    #[must_use]
    pub fn compute_receipt_blake3(&self) -> String {
        let mut h = blake3::Hasher::new();
        push_framed(&mut h, VEIN_MIR_LEAN_RECEIPT_DOMAIN_V1.as_bytes());
        h.update(&self.mir_bridge_schema_version.to_le_bytes());
        push_framed(&mut h, self.mir_export_blake3.as_bytes());
        push_framed(&mut h, self.equiv_cert_blake3.as_bytes());
        push_framed(&mut h, self.lean_bin_blake3.as_bytes());
        push_framed(&mut h, self.persistent_lean_server_session_id.as_bytes());
        push_framed(
            &mut h,
            self.persistent_lean_server_protocol_blake3.as_bytes(),
        );
        push_bool(&mut h, self.local_proof_inputs_reused);
        push_framed(&mut h, self.proof_input_set_blake3.as_bytes());
        let ax_count = u64::try_from(self.observed_axioms.len()).unwrap_or(u64::MAX);
        h.update(&ax_count.to_le_bytes());
        for axiom in &self.observed_axioms {
            push_framed(&mut h, axiom.as_bytes());
        }
        let forbidden = u64::try_from(self.forbidden_token_count).unwrap_or(u64::MAX);
        let theorems = u64::try_from(self.theorem_count).unwrap_or(u64::MAX);
        h.update(&forbidden.to_le_bytes());
        h.update(&theorems.to_le_bytes());
        push_bool(&mut h, self.passed);
        h.finalize().to_hex().to_string()
    }

    /// Fail-closed verification of MIR-to-Lean proof-input digests, persistent Lean server
    /// session binding, axiom allowlist, and receipt integrity.
    pub fn verify(&self) -> Result<()> {
        ensure!(
            self.mir_bridge_schema_version == MIR_BRIDGE_SCHEMA_VERSION,
            "mir_bridge_schema_version={} != expected {MIR_BRIDGE_SCHEMA_VERSION}",
            self.mir_bridge_schema_version
        );
        validate_hex64(&self.mir_export_blake3, "vein_mir_lean.mir_export_blake3")?;
        validate_hex64(&self.equiv_cert_blake3, "vein_mir_lean.equiv_cert_blake3")?;
        validate_hex64(&self.lean_bin_blake3, "vein_mir_lean.lean_bin_blake3")?;
        validate_non_empty(
            &self.persistent_lean_server_session_id,
            "vein_mir_lean.persistent_lean_server_session_id",
        )?;
        validate_hex64(
            &self.persistent_lean_server_protocol_blake3,
            "vein_mir_lean.persistent_lean_server_protocol_blake3",
        )?;
        validate_hex64(
            &self.proof_input_set_blake3,
            "vein_mir_lean.proof_input_set_blake3",
        )?;
        validate_hex64(&self.receipt_blake3, "vein_mir_lean.receipt_blake3")?;
        ensure!(
            !self.proof_inputs.is_empty(),
            "vein_mir_lean.proof_inputs must contain at least one content-addressed proof input"
        );

        let mut seen_ids = BTreeSet::new();
        let mut prev_id: Option<&str> = None;
        for entry in &self.proof_inputs {
            validate_non_empty(&entry.artifact_id, "proof_input.artifact_id")?;
            validate_hex64(&entry.content_blake3, "proof_input.content_blake3")?;
            ensure!(
                seen_ids.insert(entry.artifact_id.as_str()),
                "duplicate proof_input artifact_id '{}'",
                entry.artifact_id
            );
            if let Some(prev) = prev_id {
                ensure!(
                    prev < entry.artifact_id.as_str(),
                    "proof_inputs must be canonically sorted by artifact_id"
                );
            }
            prev_id = Some(entry.artifact_id.as_str());
        }

        if self.local_proof_inputs_reused {
            ensure!(
                self.proof_inputs.iter().any(|e| e.reused_from_local_cache),
                "local_proof_inputs_reused=true requires at least one reused proof input entry"
            );
        }

        let expected_input_set = Self::compute_proof_input_set_blake3(
            &self.persistent_lean_server_session_id,
            &self.persistent_lean_server_protocol_blake3,
            &self.proof_inputs,
        );
        ensure!(
            self.proof_input_set_blake3 == expected_input_set,
            "proof_input_set_blake3 mismatch (possible tamper): expected {expected_input_set}, got {}",
            self.proof_input_set_blake3
        );

        for axiom in &self.observed_axioms {
            ensure!(
                ALLOWED_AXIOMS.contains(&axiom.as_str()),
                "unapproved Lean axiom '{axiom}'; allowed set is {ALLOWED_AXIOMS:?}"
            );
        }
        ensure!(
            self.forbidden_token_count == 0,
            "forbidden Lean soundness tokens detected: count={}",
            self.forbidden_token_count
        );
        ensure!(
            self.theorem_count >= 1,
            "vein_equiv verification must audit at least one theorem"
        );
        ensure!(
            self.passed,
            "vein_mir_lean qualification receipt reported passed=false"
        );

        let expected_receipt = self.compute_receipt_blake3();
        ensure!(
            self.receipt_blake3 == expected_receipt,
            "vein_mir_lean.receipt_blake3 mismatch (possible tamper): expected {expected_receipt}, got {}",
            self.receipt_blake3
        );
        Ok(())
    }
}

/// Top-level content-addressed Wave 14 silicon kernel & MIR-to-Lean qualification manifest
/// consumed by Lattice and Kiln model-promotion gates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiliconQualificationManifestV1 {
    pub schema_version: String,
    pub compiler_lab_rev: String,
    pub mxfp8_small_m: Option<Mxfp8SmallMQualification>,
    pub engram_fast: Option<EngramBitExactQualification>,
    pub vein_mir_lean: VeinMirLeanQualification,
    pub manifest_blake3: String,
}

impl SiliconQualificationManifestV1 {
    /// Seal and verify a complete Wave 14 silicon & MIR-to-Lean qualification manifest.
    pub fn seal(
        compiler_lab_rev: impl Into<String>,
        mxfp8_small_m: Mxfp8SmallMQualification,
        engram_fast: EngramBitExactQualification,
        vein_mir_lean: VeinMirLeanQualification,
    ) -> Result<Self> {
        let mut manifest = Self {
            schema_version: SILICON_QUAL_MANIFEST_SCHEMA_V1.to_owned(),
            compiler_lab_rev: compiler_lab_rev.into(),
            mxfp8_small_m: Some(mxfp8_small_m),
            engram_fast: Some(engram_fast),
            vein_mir_lean,
            manifest_blake3: String::new(),
        };
        manifest.manifest_blake3 = manifest.compute_manifest_blake3()?;
        manifest.verify()?;
        Ok(manifest)
    }

    /// Recompute the domain-separated BLAKE3 digest sealing the entire manifest.
    pub fn compute_manifest_blake3(&self) -> Result<String> {
        let mxfp8 = self
            .mxfp8_small_m
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing mandatory sm_121a MXFP8 small-M receipt"))?;
        let engram = self
            .engram_fast
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing mandatory 65,536-pair Engram receipt"))?;

        let mut h = blake3::Hasher::new();
        push_framed(&mut h, SILICON_QUAL_MANIFEST_DOMAIN_V1.as_bytes());
        push_framed(&mut h, self.schema_version.as_bytes());
        push_framed(&mut h, self.compiler_lab_rev.as_bytes());
        push_framed(&mut h, mxfp8.receipt_blake3.as_bytes());
        push_framed(&mut h, engram.receipt_blake3.as_bytes());
        push_framed(&mut h, self.vein_mir_lean.receipt_blake3.as_bytes());
        push_framed(&mut h, self.vein_mir_lean.proof_input_set_blake3.as_bytes());
        Ok(h.finalize().to_hex().to_string())
    }

    /// Fail-closed verification of every silicon kernel receipt, Engram 65,536-pair coverage,
    /// MIR-to-Lean proof-input reuse set, and top-level manifest BLAKE3 digest.
    pub fn verify(&self) -> Result<()> {
        ensure!(
            self.schema_version == SILICON_QUAL_MANIFEST_SCHEMA_V1,
            "invalid silicon manifest schema '{}'; expected '{SILICON_QUAL_MANIFEST_SCHEMA_V1}'",
            self.schema_version
        );
        validate_non_empty(&self.compiler_lab_rev, "compiler_lab_rev")?;
        validate_hex64(&self.manifest_blake3, "manifest_blake3")?;

        let mxfp8 = self.mxfp8_small_m.as_ref().ok_or_else(|| {
            anyhow::anyhow!("missing mandatory sm_121a MXFP8 small-M qualification receipt")
        })?;
        mxfp8.verify()?;

        let engram = self.engram_fast.as_ref().ok_or_else(|| {
            anyhow::anyhow!("missing mandatory 65,536-pair Engram qualification receipt")
        })?;
        engram.verify()?;

        self.vein_mir_lean.verify()?;

        let expected = self.compute_manifest_blake3()?;
        ensure!(
            self.manifest_blake3 == expected,
            "manifest_blake3 mismatch (possible tamper): expected {expected}, got {}",
            self.manifest_blake3
        );
        Ok(())
    }

    /// Lookup a local content-addressed proof input by `artifact_id`.
    #[must_use]
    pub fn lookup_reusable_proof_input(&self, artifact_id: &str) -> Option<&ProofInputReuseEntry> {
        self.vein_mir_lean
            .proof_inputs
            .iter()
            .find(|entry| entry.artifact_id == artifact_id)
    }

    /// Serialize a verified manifest to canonical JSON.
    pub fn to_json_verified(&self) -> Result<String> {
        self.verify()?;
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Deserialize and fail-closed verify a JSON manifest payload.
    pub fn from_json_verified(json: &str) -> Result<Self> {
        let manifest: Self = serde_json::from_str(json)?;
        manifest.verify()?;
        Ok(manifest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex64(ch: char) -> String {
        std::iter::repeat_n(ch, 64).collect()
    }

    fn valid_mxfp8() -> Mxfp8SmallMQualification {
        Mxfp8SmallMQualification::seal(
            REQUIRED_SM_ARCH,
            hex64('1'),
            hex64('2'),
            hex64('3'),
            true,
            true,
            true,
            8,
            8_388_608,
            true,
        )
        .expect("valid sm_121a MXFP8 receipt")
    }

    fn valid_engram() -> EngramBitExactQualification {
        EngramBitExactQualification::seal(
            hex64('4'),
            hex64('5'),
            ENGRAM_EXHAUSTIVE_PAIRS,
            0,
            true,
            true,
            true,
        )
        .expect("valid 65,536-pair Engram receipt")
    }

    fn valid_vein_mir_lean() -> VeinMirLeanQualification {
        VeinMirLeanQualification::seal(
            hex64('6'),
            hex64('7'),
            hex64('8'),
            "lean-server-session-wave14-01",
            hex64('9'),
            true,
            vec![
                ProofInputReuseEntry {
                    artifact_id: "vein-equiv/EquivCerts.lean".to_owned(),
                    kind: ProofInputKind::VeinEquivCert,
                    content_blake3: hex64('a'),
                    reused_from_local_cache: true,
                },
                ProofInputReuseEntry {
                    artifact_id: "vein-mir/kernel_mir.json".to_owned(),
                    kind: ProofInputKind::VeinMirJson,
                    content_blake3: hex64('b'),
                    reused_from_local_cache: true,
                },
            ],
            vec!["propext".to_owned(), "Quot.sound".to_owned()],
            0,
            12,
            true,
        )
        .expect("valid vein_mir_lean receipt")
    }

    fn valid_manifest() -> SiliconQualificationManifestV1 {
        SiliconQualificationManifestV1::seal(
            "0e2f1180",
            valid_mxfp8(),
            valid_engram(),
            valid_vein_mir_lean(),
        )
        .expect("valid Wave 14 silicon manifest")
    }

    #[test]
    fn valid_manifest_seals_verifies_and_roundtrips_json() {
        let manifest = valid_manifest();
        manifest.verify().expect("manifest must verify cleanly");
        assert_eq!(manifest.schema_version, SILICON_QUAL_MANIFEST_SCHEMA_V1);

        let json = manifest.to_json_verified().expect("serialize");
        let parsed = SiliconQualificationManifestV1::from_json_verified(&json).expect("roundtrip");
        assert_eq!(parsed, manifest);
        assert!(
            parsed
                .lookup_reusable_proof_input("vein-mir/kernel_mir.json")
                .is_some_and(|e| e.reused_from_local_cache)
        );
    }

    #[test]
    fn fails_closed_on_missing_or_unqualified_sm121a_kernel() {
        let mut missing = valid_manifest();
        missing.mxfp8_small_m = None;
        assert!(missing.verify().is_err());

        let wrong_arch = Mxfp8SmallMQualification::seal(
            "sm_90",
            hex64('1'),
            hex64('2'),
            hex64('3'),
            true,
            true,
            true,
            8,
            8_388_608,
            true,
        );
        assert!(wrong_arch.is_err());

        let no_cuda_graph = Mxfp8SmallMQualification::seal(
            REQUIRED_SM_ARCH,
            hex64('1'),
            hex64('2'),
            hex64('3'),
            true,
            false,
            true,
            8,
            8_388_608,
            true,
        );
        assert!(no_cuda_graph.is_err());

        let wide_m = Mxfp8SmallMQualification::seal(
            REQUIRED_SM_ARCH,
            hex64('1'),
            hex64('2'),
            hex64('3'),
            true,
            true,
            true,
            16,
            8_388_608,
            true,
        );
        assert!(wide_m.is_err());
    }

    #[test]
    fn fails_closed_on_engram_pair_coverage_below_65536_or_bit_diff() {
        let short_pairs = EngramBitExactQualification::seal(
            hex64('4'),
            hex64('5'),
            65_535,
            0,
            true,
            true,
            true,
        );
        assert!(short_pairs.is_err());

        let bit_diff = EngramBitExactQualification::seal(
            hex64('4'),
            hex64('5'),
            ENGRAM_EXHAUSTIVE_PAIRS,
            1,
            true,
            true,
            true,
        );
        assert!(bit_diff.is_err());

        let mut missing_engram = valid_manifest();
        missing_engram.engram_fast = None;
        assert!(missing_engram.verify().is_err());
    }

    #[test]
    fn fails_closed_on_tampered_proof_input_or_manifest_blake3() {
        let mut tampered_proof = valid_manifest();
        tampered_proof.vein_mir_lean.proof_inputs[0].content_blake3 = hex64('f');
        assert!(tampered_proof.verify().is_err());

        let mut tampered_manifest = valid_manifest();
        tampered_manifest.manifest_blake3 = hex64('0');
        assert!(tampered_manifest.verify().is_err());

        let mut tampered_uppercase = valid_manifest();
        tampered_uppercase.manifest_blake3 = tampered_uppercase.manifest_blake3.to_uppercase();
        assert!(tampered_uppercase.verify().is_err());
    }

    #[test]
    fn fails_closed_on_unapproved_lean_axiom_or_forbidden_token() {
        let bad_axiom = VeinMirLeanQualification::seal(
            hex64('6'),
            hex64('7'),
            hex64('8'),
            "lean-server-session-wave14-01",
            hex64('9'),
            true,
            vec![ProofInputReuseEntry {
                artifact_id: "vein-equiv/EquivCerts.lean".to_owned(),
                kind: ProofInputKind::VeinEquivCert,
                content_blake3: hex64('a'),
                reused_from_local_cache: true,
            }],
            vec!["sorryAx".to_owned()],
            0,
            4,
            true,
        );
        assert!(bad_axiom.is_err());

        let forbidden_tok = VeinMirLeanQualification::seal(
            hex64('6'),
            hex64('7'),
            hex64('8'),
            "lean-server-session-wave14-01",
            hex64('9'),
            true,
            vec![ProofInputReuseEntry {
                artifact_id: "vein-equiv/EquivCerts.lean".to_owned(),
                kind: ProofInputKind::VeinEquivCert,
                content_blake3: hex64('a'),
                reused_from_local_cache: true,
            }],
            vec!["propext".to_owned()],
            1,
            4,
            true,
        );
        assert!(forbidden_tok.is_err());
    }
}
