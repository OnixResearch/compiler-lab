use crate::engine::NativeArtifact;
use anyhow::{Result, ensure};

/// The pinned model does not decode the BMI2 shift and rotate instructions.
pub(super) fn validate(artifact: &NativeArtifact) -> Result<()> {
    ensure!(
        artifact.target.starts_with("x86_64-") && artifact.target.contains("-linux-"),
        "The x86 proof lane requires an x86-64 Linux target"
    );
    ensure!(
        artifact.call_convention == "system_v",
        "The x86 proof lane supports only the recorded system_v convention"
    );
    ensure!(
        artifact.isa_flags.iter().any(|flag| flag == "has_bmi2=0"),
        "The x86 proof lane needs the recorded has_bmi2=0 capture choice"
    );
    ensure!(
        !artifact.bytes.is_empty() && artifact.bytes.len() <= 1024 * 1024,
        "The x86 byte range is invalid"
    );
    Ok(())
}

pub(super) fn template() -> String {
    super::x86_driver::template()
}

pub(super) fn standard_proof() -> &'static str {
    super::x86_driver::STANDARD_PROOF
}

/// MOV EAX, imm32 clears the upper half of RAX. RET reads the caller stack slot.
pub(super) fn wrong_result(value: u32) -> Vec<u8> {
    let mut bytes = vec![0xb8];
    bytes.extend_from_slice(&value.to_le_bytes());
    bytes.push(0xc3);
    bytes
}

/// DIV RCX is absent from the decoder at the fixed s2n model revision.
pub(super) fn unsupported() -> Vec<u8> {
    vec![0x48, 0xf7, 0xf1, 0xc3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_length_code_needs_linux_sysv_and_a_recorded_bmi2_choice() {
        let mut artifact = NativeArtifact {
            code_address: 17,
            bytes: vec![0xc3],
            target: "x86_64-unknown-linux-gnu".into(),
            optimization: "none".into(),
            compiler: "cranelift-codegen 0.137.0".into(),
            flags: String::new(),
            isa_flags: vec!["has_bmi2=0".into()],
            call_convention: "system_v".into(),
        };
        assert!(validate(&artifact).is_ok());
        artifact.call_convention = "windows_fastcall".into();
        assert!(validate(&artifact).is_err());
        artifact.call_convention = "system_v".into();
        artifact.isa_flags[0] = "has_bmi2=1".into();
        assert!(validate(&artifact).is_err());
        artifact.isa_flags.clear();
        assert!(validate(&artifact).is_err());
        artifact.isa_flags.push("has_bmi2=0".into());
        artifact.target = "x86_64-apple-darwin".into();
        assert!(validate(&artifact).is_err());
    }
}
