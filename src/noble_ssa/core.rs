//! Pure Functional Core for `noble-ssa/0` parsing, static SSA validation,
//! exact BV64 reference evaluation, alpha-normalization, deterministic BV64
//! test-vector generation, and static cost analysis.
//!
//! Zero filesystem, process, wall-clock, or compiler-backend effects live here.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;

/// Bounded maximum input size for a single `noble-ssa/0` function source (256 KiB).
pub const MAX_SSA_BYTES: usize = 256 * 1024;
/// Bounded maximum parameter count for a `noble-ssa/0` scalar `i64` function.
pub const MAX_SSA_PARAMS: usize = 16;
/// Bounded maximum instruction count for a `noble-ssa/0` function body.
pub const MAX_SSA_INSTRS: usize = 4096;
/// Bounded maximum BV64 test vectors evaluated per function.
pub const MAX_BV64_VECTORS: usize = 16_384;
/// Bounded maximum batch records in a single `noble-ssa-diff` sweep.
pub const MAX_BATCH_RECORDS: usize = 10_000;
/// Bounded maximum wall-clock JIT timing samples per function.
pub const MAX_JIT_BENCH_SAMPLES: u32 = 10_000;
/// Target minimum JIT invocations per wall-clock benchmark sample batch.
pub const DEFAULT_JIT_BENCH_TARGET_ITERS: usize = 10_000;

/// Default SplitMix64 seed matching `rsi-lab`'s `noble_ssa_verifier.py`.
pub const DEFAULT_BV64_SEED: u64 = 0x5531_7950_ED01_2026;
/// Default public vector count matching `rsi-lab`.
pub const DEFAULT_N_PUBLIC: usize = 3;
/// Default hidden vector count matching `rsi-lab`.
pub const DEFAULT_N_HIDDEN: usize = 125;

/// Exact fail-closed error codes for `noble-ssa/0` parsing, validation, and
/// differential scoring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SsaErrorCode {
    #[serde(rename = "E_NONE")]
    None,
    #[serde(rename = "E_SSA_PARSE")]
    Parse,
    #[serde(rename = "E_SSA_REDEF")]
    Redef,
    #[serde(rename = "E_SSA_UNDEF_VAR")]
    UndefVar,
    #[serde(rename = "E_SSA_BAD_OP")]
    BadOp,
    #[serde(rename = "E_SSA_MISSING_RET")]
    MissingRet,
    #[serde(rename = "E_SSA_ARITY_MISMATCH")]
    ArityMismatch,
    #[serde(rename = "E_SSA_BASELINE_MISMATCH")]
    BaselineMismatch,
    #[serde(rename = "E_SSA_FUZZ_DISCREPANCY")]
    FuzzDiscrepancy,
}

impl SsaErrorCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "E_NONE",
            Self::Parse => "E_SSA_PARSE",
            Self::Redef => "E_SSA_REDEF",
            Self::UndefVar => "E_SSA_UNDEF_VAR",
            Self::BadOp => "E_SSA_BAD_OP",
            Self::MissingRet => "E_SSA_MISSING_RET",
            Self::ArityMismatch => "E_SSA_ARITY_MISMATCH",
            Self::BaselineMismatch => "E_SSA_BASELINE_MISMATCH",
            Self::FuzzDiscrepancy => "E_SSA_FUZZ_DISCREPANCY",
        }
    }
}

impl fmt::Display for SsaErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Structured static or evaluation error carrying exact `E_SSA_*` error code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsaError {
    pub code: SsaErrorCode,
    pub detail: String,
    pub line_no: usize,
}

impl SsaError {
    #[must_use]
    pub fn new(code: SsaErrorCode, detail: impl Into<String>, line_no: usize) -> Self {
        Self {
            code,
            detail: detail.into(),
            line_no,
        }
    }
}

impl fmt::Display for SsaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line_no > 0 {
            write!(f, "{} (line {}): {}", self.code, self.line_no, self.detail)
        } else {
            write!(f, "{}: {}", self.code, self.detail)
        }
    }
}

impl std::error::Error for SsaError {}

/// Exhaustive set of supported `noble-ssa/0` scalar `i64` BitVec-64 opcodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SsaOp {
    #[serde(rename = "const")]
    Const,
    #[serde(rename = "i64.add")]
    Add,
    #[serde(rename = "i64.sub")]
    Sub,
    #[serde(rename = "i64.mul")]
    Mul,
    #[serde(rename = "i64.and")]
    And,
    #[serde(rename = "i64.or")]
    Or,
    #[serde(rename = "i64.xor")]
    Xor,
    #[serde(rename = "i64.shl")]
    Shl,
    #[serde(rename = "i64.shr")]
    Shr,
    #[serde(rename = "i64.lshr")]
    Lshr,
    #[serde(rename = "i64.ashr")]
    Ashr,
    #[serde(rename = "i64.eq")]
    Eq,
    #[serde(rename = "i64.ne")]
    Ne,
    #[serde(rename = "i64.lt")]
    Lt,
    #[serde(rename = "i64.gt")]
    Gt,
    #[serde(rename = "i64.ult")]
    Ult,
    #[serde(rename = "i64.ule")]
    Ule,
    #[serde(rename = "i64.ugt")]
    Ugt,
    #[serde(rename = "i64.uge")]
    Uge,
    #[serde(rename = "i64.neg")]
    Neg,
    #[serde(rename = "i64.not")]
    Not,
    #[serde(rename = "i64.select")]
    Select,
}

/// Typed operand arity class for `SsaOp`, eliminating unchecked arity dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpArity {
    ConstImm,
    Unary,
    Binary,
    Ternary,
}

impl SsaOp {
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "const" | "i64.const" => Some(Self::Const),
            "i64.add" => Some(Self::Add),
            "i64.sub" => Some(Self::Sub),
            "i64.mul" => Some(Self::Mul),
            "i64.and" => Some(Self::And),
            "i64.or" => Some(Self::Or),
            "i64.xor" => Some(Self::Xor),
            "i64.shl" => Some(Self::Shl),
            "i64.shr" => Some(Self::Shr),
            "i64.lshr" => Some(Self::Lshr),
            "i64.ashr" => Some(Self::Ashr),
            "i64.eq" => Some(Self::Eq),
            "i64.ne" => Some(Self::Ne),
            "i64.lt" => Some(Self::Lt),
            "i64.gt" => Some(Self::Gt),
            "i64.ult" => Some(Self::Ult),
            "i64.ule" => Some(Self::Ule),
            "i64.ugt" => Some(Self::Ugt),
            "i64.uge" => Some(Self::Uge),
            "i64.neg" => Some(Self::Neg),
            "i64.not" => Some(Self::Not),
            "i64.select" => Some(Self::Select),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Const => "const",
            Self::Add => "i64.add",
            Self::Sub => "i64.sub",
            Self::Mul => "i64.mul",
            Self::And => "i64.and",
            Self::Or => "i64.or",
            Self::Xor => "i64.xor",
            Self::Shl => "i64.shl",
            Self::Shr => "i64.shr",
            Self::Lshr => "i64.lshr",
            Self::Ashr => "i64.ashr",
            Self::Eq => "i64.eq",
            Self::Ne => "i64.ne",
            Self::Lt => "i64.lt",
            Self::Gt => "i64.gt",
            Self::Ult => "i64.ult",
            Self::Ule => "i64.ule",
            Self::Ugt => "i64.ugt",
            Self::Uge => "i64.uge",
            Self::Neg => "i64.neg",
            Self::Not => "i64.not",
            Self::Select => "i64.select",
        }
    }

    #[must_use]
    pub const fn op_arity(self) -> OpArity {
        match self {
            Self::Const => OpArity::ConstImm,
            Self::Neg | Self::Not => OpArity::Unary,
            Self::Add
            | Self::Sub
            | Self::Mul
            | Self::And
            | Self::Or
            | Self::Xor
            | Self::Shl
            | Self::Shr
            | Self::Lshr
            | Self::Ashr
            | Self::Eq
            | Self::Ne
            | Self::Lt
            | Self::Gt
            | Self::Ult
            | Self::Ule
            | Self::Ugt
            | Self::Uge => OpArity::Binary,
            Self::Select => OpArity::Ternary,
        }
    }

    #[must_use]
    pub const fn arity(self) -> usize {
        match self.op_arity() {
            OpArity::ConstImm | OpArity::Unary => 1,
            OpArity::Binary => 2,
            OpArity::Ternary => 3,
        }
    }

    /// Deterministic relative ALU cost weight for static SSA scoring.
    #[must_use]
    pub const fn static_weight(self) -> u32 {
        match self {
            Self::Mul => 3,
            Self::Eq
            | Self::Ne
            | Self::Lt
            | Self::Gt
            | Self::Ult
            | Self::Ule
            | Self::Ugt
            | Self::Uge
            | Self::Select => 2,
            Self::Const
            | Self::Add
            | Self::Sub
            | Self::And
            | Self::Or
            | Self::Xor
            | Self::Shl
            | Self::Shr
            | Self::Lshr
            | Self::Ashr
            | Self::Neg
            | Self::Not => 1,
        }
    }
}

/// Resolved SSA operand referencing a validated parameter, prior instruction,
/// or 64-bit immediate constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResolvedOperand {
    Param(usize),
    Instr(usize),
    Imm(i64),
}

/// Typed operand list guaranteed to match `SsaOp::arity` at compile time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InstrArgs {
    Const(i64),
    Unary(ResolvedOperand),
    Binary(ResolvedOperand, ResolvedOperand),
    Ternary(ResolvedOperand, ResolvedOperand, ResolvedOperand),
}

impl InstrArgs {
    #[must_use]
    pub fn operands(self) -> Vec<ResolvedOperand> {
        match self {
            Self::Const(_) => Vec::new(),
            Self::Unary(a) => vec![a],
            Self::Binary(a, b) => vec![a, b],
            Self::Ternary(a, b, c) => vec![a, b, c],
        }
    }
}

/// Validated SSA assignment instruction `%dst = op args...`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsaInstr {
    pub dst: String,
    pub op: SsaOp,
    pub args: InstrArgs,
    pub line_no: usize,
}

/// Parsed and statically validated `noble-ssa/0` scalar `i64` function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsaFunction {
    pub name: String,
    pub params: Vec<String>,
    pub instrs: Vec<SsaInstr>,
    pub ret_operand: ResolvedOperand,
}

impl SsaFunction {
    /// Canonical alpha-normalized source matching `rsi-lab`'s
    /// `SsaFunction.alpha_normalized_source()` bit-for-bit.
    #[must_use]
    pub fn alpha_normalized_source(&self) -> String {
        let mut out = String::new();
        out.push_str("fn _(");
        for idx in 0..self.params.len() {
            if idx > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!("%p{idx}: i64"));
        }
        out.push_str(") -> i64 {\n");
        for (idx, ins) in self.instrs.iter().enumerate() {
            out.push_str(&format!("  %v{idx} = {} ", ins.op.as_str()));
            match ins.args {
                InstrArgs::Const(val) => {
                    out.push_str(&val.to_string());
                }
                InstrArgs::Unary(a) => {
                    format_canon_operand(&mut out, a);
                }
                InstrArgs::Binary(a, b) => {
                    format_canon_operand(&mut out, a);
                    out.push_str(", ");
                    format_canon_operand(&mut out, b);
                }
                InstrArgs::Ternary(a, b, c) => {
                    format_canon_operand(&mut out, a);
                    out.push_str(", ");
                    format_canon_operand(&mut out, b);
                    out.push_str(", ");
                    format_canon_operand(&mut out, c);
                }
            }
            out.push('\n');
        }
        out.push_str("  ret ");
        format_canon_operand(&mut out, self.ret_operand);
        out.push_str("\n}\n");
        out
    }

    /// Lowercase SHA-256 hex digest of `alpha_normalized_source()`.
    #[must_use]
    pub fn alpha_normalized_sha256(&self) -> String {
        sha256_hex(self.alpha_normalized_source().as_bytes())
    }
}

fn format_canon_operand(out: &mut String, operand: ResolvedOperand) {
    match operand {
        ResolvedOperand::Param(idx) => out.push_str(&format!("%p{idx}")),
        ResolvedOperand::Instr(idx) => out.push_str(&format!("%v{idx}")),
        ResolvedOperand::Imm(val) => out.push_str(&val.to_string()),
    }
}

/// Compute lowercase hexadecimal SHA-256 digest.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn strip_comment(line: &str) -> &str {
    let mut end = line.len();
    if let Some(idx) = line.find("//") {
        end = end.min(idx);
    }
    if let Some(idx) = line.find('#') {
        end = end.min(idx);
    }
    line[..end].trim()
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_valid_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) if is_ident_start(first) => chars.all(is_ident_continue),
        _ => false,
    }
}

fn is_valid_reg(s: &str) -> bool {
    match s.strip_prefix('%') {
        Some(rest) => is_valid_ident(rest),
        None => false,
    }
}

fn parse_i64_literal(tok: &str, line_no: usize) -> Result<i64, SsaError> {
    let trimmed = tok.trim();
    if trimmed.is_empty() {
        return Err(SsaError::new(
            SsaErrorCode::Parse,
            "empty integer literal",
            line_no,
        ));
    }
    let (negative, rest) = if let Some(r) = trimmed.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix('+') {
        (false, r)
    } else {
        (false, trimmed)
    };
    let (radix, digits) =
        if let Some(d) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
            (16, d)
        } else if let Some(d) = rest.strip_prefix("0b").or_else(|| rest.strip_prefix("0B")) {
            (2, d)
        } else if let Some(d) = rest.strip_prefix("0o").or_else(|| rest.strip_prefix("0O")) {
            (8, d)
        } else {
            (10, rest)
        };
    if digits.is_empty() || digits.starts_with('+') || digits.starts_with('-') {
        return Err(SsaError::new(
            SsaErrorCode::Parse,
            format!("invalid operand '{tok}' (expected %var or i64 int)"),
            line_no,
        ));
    }
    let cleaned_digits: String = digits.chars().filter(|&c| c != '_').collect();
    let mag = u128::from_str_radix(&cleaned_digits, radix).map_err(|_| {
        SsaError::new(
            SsaErrorCode::Parse,
            format!("invalid operand '{tok}' (expected %var or i64 int)"),
            line_no,
        )
    })?;
    if negative {
        let min_mag: u128 = 1u128 << 63;
        if mag > min_mag {
            return Err(SsaError::new(
                SsaErrorCode::Parse,
                format!("integer literal '{tok}' outside 64-bit range"),
                line_no,
            ));
        }
        if mag == min_mag {
            Ok(i64::MIN)
        } else {
            Ok(-(mag as i64))
        }
    } else {
        if mag > u128::from(u64::MAX) {
            return Err(SsaError::new(
                SsaErrorCode::Parse,
                format!("integer literal '{tok}' outside 64-bit range"),
                line_no,
            ));
        }
        Ok((mag as u64) as i64)
    }
}

fn parse_operand(
    tok: &str,
    defined: &BTreeMap<String, ResolvedOperand>,
    context: &str,
    line_no: usize,
) -> Result<ResolvedOperand, SsaError> {
    let trimmed = tok.trim();
    if trimmed.is_empty() {
        return Err(SsaError::new(SsaErrorCode::Parse, "empty operand", line_no));
    }
    if trimmed.starts_with('%') {
        if !is_valid_reg(trimmed) {
            return Err(SsaError::new(
                SsaErrorCode::Parse,
                format!("invalid SSA register '{trimmed}'"),
                line_no,
            ));
        }
        defined.get(trimmed).copied().ok_or_else(|| {
            SsaError::new(
                SsaErrorCode::UndefVar,
                format!("undefined register {trimmed} in {context}"),
                line_no,
            )
        })
    } else {
        Ok(ResolvedOperand::Imm(parse_i64_literal(trimmed, line_no)?))
    }
}

fn split_operands(raw_args: &str) -> Vec<&str> {
    let trimmed = raw_args.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.contains(',') {
        trimmed.split(',').map(str::trim).collect()
    } else {
        trimmed.split_whitespace().collect()
    }
}

fn parse_fn_header(header: &str, line_no: usize) -> Result<(String, Vec<String>), SsaError> {
    let after_fn = header
        .strip_prefix("fn")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim_start)
        .ok_or_else(|| {
            SsaError::new(
                SsaErrorCode::Parse,
                format!("invalid function header: '{header}'"),
                line_no,
            )
        })?;
    let open_paren = after_fn.find('(').ok_or_else(|| {
        SsaError::new(
            SsaErrorCode::Parse,
            format!("invalid function header: '{header}'"),
            line_no,
        )
    })?;
    let fn_name = after_fn[..open_paren].trim();
    if !is_valid_ident(fn_name) {
        return Err(SsaError::new(
            SsaErrorCode::Parse,
            format!("invalid function header: '{header}'"),
            line_no,
        ));
    }
    let after_open = &after_fn[open_paren + 1..];
    let close_paren = after_open.find(')').ok_or_else(|| {
        SsaError::new(
            SsaErrorCode::Parse,
            format!("invalid function header: '{header}'"),
            line_no,
        )
    })?;
    let raw_params = after_open[..close_paren].trim();
    let suffix = after_open[close_paren + 1..].trim();
    let after_arrow = suffix
        .strip_prefix("->")
        .map(str::trim_start)
        .ok_or_else(|| {
            SsaError::new(
                SsaErrorCode::Parse,
                format!("invalid function header: '{header}'"),
                line_no,
            )
        })?;
    let after_ty = after_arrow
        .strip_prefix("i64")
        .map(str::trim_start)
        .ok_or_else(|| {
            SsaError::new(
                SsaErrorCode::Parse,
                format!("invalid function header: '{header}'"),
                line_no,
            )
        })?;
    if after_ty != "{" {
        return Err(SsaError::new(
            SsaErrorCode::Parse,
            format!("invalid function header: '{header}'"),
            line_no,
        ));
    }

    let mut params = Vec::new();
    if !raw_params.is_empty() {
        for raw_param in raw_params.split(',') {
            let trimmed = raw_param.trim();
            let (name_part, ty_part) = trimmed.split_once(':').ok_or_else(|| {
                SsaError::new(
                    SsaErrorCode::Parse,
                    format!("invalid parameter declaration '{trimmed}'"),
                    line_no,
                )
            })?;
            let pname = name_part.trim();
            let pty = ty_part.trim();
            if !is_valid_reg(pname) || pty != "i64" {
                return Err(SsaError::new(
                    SsaErrorCode::Parse,
                    format!("invalid parameter declaration '{trimmed}'"),
                    line_no,
                ));
            }
            if params.len() >= MAX_SSA_PARAMS {
                return Err(SsaError::new(
                    SsaErrorCode::Parse,
                    format!("parameter count exceeds maximum bound {MAX_SSA_PARAMS}"),
                    line_no,
                ));
            }
            params.push(pname.to_owned());
        }
    }
    Ok((fn_name.to_owned(), params))
}

/// Parse and statically validate a `noble-ssa/0` scalar `i64` function.
///
/// Enforces:
/// - Bounded source bytes, parameter count, and instruction count.
/// - Exact `fn <name>(%a: i64, ...) -> i64 { ... }` block syntax.
/// - Strict single-assignment SSA (`E_SSA_REDEF`).
/// - Strict define-before-use (`E_SSA_UNDEF_VAR`).
/// - Exhaustive typed opcodes & operand arity (`E_SSA_BAD_OP`).
/// - Explicit terminal `ret <operand>` (`E_SSA_MISSING_RET`).
pub fn parse_noble_ssa(src: &str) -> Result<SsaFunction, SsaError> {
    if src.len() > MAX_SSA_BYTES {
        return Err(SsaError::new(
            SsaErrorCode::Parse,
            format!(
                "noble-ssa/0 source length {} exceeds maximum bound {MAX_SSA_BYTES}",
                src.len()
            ),
            0,
        ));
    }
    if src.trim().is_empty() {
        return Err(SsaError::new(
            SsaErrorCode::Parse,
            "empty noble-ssa/0 source",
            0,
        ));
    }

    let mut cleaned: Vec<(usize, &str)> = Vec::new();
    for (idx, raw_line) in src.lines().enumerate() {
        let code = strip_comment(raw_line);
        if !code.is_empty() {
            cleaned.push((idx + 1, code));
        }
    }
    if cleaned.len() < 2 {
        return Err(SsaError::new(
            SsaErrorCode::Parse,
            "incomplete function block",
            1,
        ));
    }

    let (hdr_line_no, hdr) = cleaned[0];
    let (fn_name, raw_params) = parse_fn_header(hdr, hdr_line_no)?;

    let (close_line_no, close_tok) = cleaned[cleaned.len() - 1];
    if close_tok != "}" {
        return Err(SsaError::new(
            SsaErrorCode::Parse,
            format!("function must terminate with '}}', found '{close_tok}'"),
            close_line_no,
        ));
    }

    let mut defined: BTreeMap<String, ResolvedOperand> = BTreeMap::new();
    let mut params = Vec::with_capacity(raw_params.len());
    for (idx, pname) in raw_params.into_iter().enumerate() {
        if defined.contains_key(&pname) {
            return Err(SsaError::new(
                SsaErrorCode::Redef,
                format!("duplicate parameter register {pname}"),
                hdr_line_no,
            ));
        }
        defined.insert(pname.clone(), ResolvedOperand::Param(idx));
        params.push(pname);
    }

    let mut instrs: Vec<SsaInstr> = Vec::new();
    let mut ret_operand: Option<ResolvedOperand> = None;

    for &(line_no, stmt) in &cleaned[1..cleaned.len() - 1] {
        if ret_operand.is_some() {
            return Err(SsaError::new(
                SsaErrorCode::Parse,
                "unreachable statement after 'ret'",
                line_no,
            ));
        }
        if let Some(rest) = stmt.strip_prefix("ret")
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            let raw_ret = rest.trim();
            if raw_ret.is_empty() {
                return Err(SsaError::new(
                    SsaErrorCode::Parse,
                    format!("invalid SSA statement: '{stmt}'"),
                    line_no,
                ));
            }
            let opnd = parse_operand(raw_ret, &defined, "ret", line_no)?;
            ret_operand = Some(opnd);
            continue;
        }

        let (lhs, rhs) = stmt.split_once('=').ok_or_else(|| {
            SsaError::new(
                SsaErrorCode::Parse,
                format!("invalid SSA statement: '{stmt}'"),
                line_no,
            )
        })?;
        let dst = lhs.trim();
        if !is_valid_reg(dst) {
            return Err(SsaError::new(
                SsaErrorCode::Parse,
                format!("invalid SSA statement: '{stmt}'"),
                line_no,
            ));
        }
        if defined.contains_key(dst) {
            return Err(SsaError::new(
                SsaErrorCode::Redef,
                format!("SSA register {dst} redefined"),
                line_no,
            ));
        }

        let rhs_trimmed = rhs.trim();
        let (op_name, raw_args) = match rhs_trimmed.find(char::is_whitespace) {
            Some(ws) => (&rhs_trimmed[..ws], rhs_trimmed[ws..].trim()),
            None => (rhs_trimmed, ""),
        };
        let op = SsaOp::parse(op_name).ok_or_else(|| {
            SsaError::new(
                SsaErrorCode::BadOp,
                format!("unsupported noble-ssa/0 opcode '{op_name}'"),
                line_no,
            )
        })?;
        let arg_tokens = split_operands(raw_args);
        let args = match op.op_arity() {
            OpArity::ConstImm => {
                let raw_imm = match arg_tokens.as_slice() {
                    [imm] => *imm,
                    ["i64", imm] => *imm,
                    _ => {
                        return Err(SsaError::new(
                            SsaErrorCode::BadOp,
                            format!(
                                "opcode {} expects 1 immediate operand, got {}",
                                op.as_str(),
                                arg_tokens.len()
                            ),
                            line_no,
                        ));
                    }
                };
                InstrArgs::Const(parse_i64_literal(raw_imm, line_no)?)
            }
            OpArity::Unary => {
                if arg_tokens.len() != 1 {
                    return Err(SsaError::new(
                        SsaErrorCode::BadOp,
                        format!(
                            "opcode {} expects 1 operands, got {}",
                            op.as_str(),
                            arg_tokens.len()
                        ),
                        line_no,
                    ));
                }
                let a = parse_operand(arg_tokens[0], &defined, op.as_str(), line_no)?;
                InstrArgs::Unary(a)
            }
            OpArity::Binary => {
                if arg_tokens.len() != 2 {
                    return Err(SsaError::new(
                        SsaErrorCode::BadOp,
                        format!(
                            "opcode {} expects 2 operands, got {}",
                            op.as_str(),
                            arg_tokens.len()
                        ),
                        line_no,
                    ));
                }
                let a = parse_operand(arg_tokens[0], &defined, op.as_str(), line_no)?;
                let b = parse_operand(arg_tokens[1], &defined, op.as_str(), line_no)?;
                InstrArgs::Binary(a, b)
            }
            OpArity::Ternary => {
                if arg_tokens.len() != 3 {
                    return Err(SsaError::new(
                        SsaErrorCode::BadOp,
                        format!(
                            "opcode {} expects 3 operands, got {}",
                            op.as_str(),
                            arg_tokens.len()
                        ),
                        line_no,
                    ));
                }
                let a = parse_operand(arg_tokens[0], &defined, op.as_str(), line_no)?;
                let b = parse_operand(arg_tokens[1], &defined, op.as_str(), line_no)?;
                let c = parse_operand(arg_tokens[2], &defined, op.as_str(), line_no)?;
                InstrArgs::Ternary(a, b, c)
            }
        };

        if instrs.len() >= MAX_SSA_INSTRS {
            return Err(SsaError::new(
                SsaErrorCode::Parse,
                format!("instruction count exceeds maximum bound {MAX_SSA_INSTRS}"),
                line_no,
            ));
        }

        let instr_idx = instrs.len();
        defined.insert(dst.to_owned(), ResolvedOperand::Instr(instr_idx));
        instrs.push(SsaInstr {
            dst: dst.to_owned(),
            op,
            args,
            line_no,
        });
    }

    let ret_operand = ret_operand.ok_or_else(|| {
        SsaError::new(
            SsaErrorCode::MissingRet,
            "missing 'ret <operand>' statement",
            close_line_no,
        )
    })?;

    Ok(SsaFunction {
        name: fn_name,
        params,
        instrs,
        ret_operand,
    })
}

/// Evaluate a parsed `noble-ssa/0` function under exact 64-bit two's-complement
/// BitVec semantics (`& 63` masked shifts, wrapping arithmetic).
pub fn eval_reference(func: &SsaFunction, args: &[i64]) -> Result<i64, SsaError> {
    if args.len() != func.params.len() {
        return Err(SsaError::new(
            SsaErrorCode::ArityMismatch,
            format!(
                "expected {} i64 arguments for {}, got {}",
                func.params.len(),
                func.name,
                args.len()
            ),
            0,
        ));
    }
    let mut values = Vec::with_capacity(func.instrs.len());
    let resolve = |opnd: ResolvedOperand, vals: &[i64]| -> Result<i64, SsaError> {
        match opnd {
            ResolvedOperand::Param(i) => args.get(i).copied().ok_or_else(|| {
                SsaError::new(
                    SsaErrorCode::ArityMismatch,
                    format!("parameter index {i} out of bounds"),
                    0,
                )
            }),
            ResolvedOperand::Instr(i) => vals.get(i).copied().ok_or_else(|| {
                SsaError::new(
                    SsaErrorCode::UndefVar,
                    format!("instruction index {i} out of bounds"),
                    0,
                )
            }),
            ResolvedOperand::Imm(v) => Ok(v),
        }
    };

    let arity_err = |ins: &SsaInstr| {
        SsaError::new(
            SsaErrorCode::BadOp,
            format!("internal arity mismatch for {}", ins.op.as_str()),
            ins.line_no,
        )
    };
    let expect_const = |ins: &SsaInstr| -> Result<i64, SsaError> {
        match ins.args {
            InstrArgs::Const(v) => Ok(v),
            InstrArgs::Unary(_) | InstrArgs::Binary(_, _) | InstrArgs::Ternary(_, _, _) => {
                Err(arity_err(ins))
            }
        }
    };
    let expect_unary = |ins: &SsaInstr| -> Result<ResolvedOperand, SsaError> {
        match ins.args {
            InstrArgs::Unary(a) => Ok(a),
            InstrArgs::Const(_) | InstrArgs::Binary(_, _) | InstrArgs::Ternary(_, _, _) => {
                Err(arity_err(ins))
            }
        }
    };
    let expect_binary = |ins: &SsaInstr| -> Result<(ResolvedOperand, ResolvedOperand), SsaError> {
        match ins.args {
            InstrArgs::Binary(a, b) => Ok((a, b)),
            InstrArgs::Const(_) | InstrArgs::Unary(_) | InstrArgs::Ternary(_, _, _) => {
                Err(arity_err(ins))
            }
        }
    };
    let expect_ternary =
        |ins: &SsaInstr| -> Result<(ResolvedOperand, ResolvedOperand, ResolvedOperand), SsaError> {
            match ins.args {
                InstrArgs::Ternary(a, b, c) => Ok((a, b, c)),
                InstrArgs::Const(_) | InstrArgs::Unary(_) | InstrArgs::Binary(_, _) => {
                    Err(arity_err(ins))
                }
            }
        };

    for ins in &func.instrs {
        let out = match ins.op {
            SsaOp::Const => expect_const(ins)?,
            SsaOp::Add => {
                let (a, b) = expect_binary(ins)?;
                resolve(a, &values)?.wrapping_add(resolve(b, &values)?)
            }
            SsaOp::Sub => {
                let (a, b) = expect_binary(ins)?;
                resolve(a, &values)?.wrapping_sub(resolve(b, &values)?)
            }
            SsaOp::Mul => {
                let (a, b) = expect_binary(ins)?;
                resolve(a, &values)?.wrapping_mul(resolve(b, &values)?)
            }
            SsaOp::And => {
                let (a, b) = expect_binary(ins)?;
                resolve(a, &values)? & resolve(b, &values)?
            }
            SsaOp::Or => {
                let (a, b) = expect_binary(ins)?;
                resolve(a, &values)? | resolve(b, &values)?
            }
            SsaOp::Xor => {
                let (a, b) = expect_binary(ins)?;
                resolve(a, &values)? ^ resolve(b, &values)?
            }
            SsaOp::Shl => {
                let (a, b) = expect_binary(ins)?;
                let lhs = resolve(a, &values)? as u64;
                let shift = (resolve(b, &values)? as u64 & 63) as u32;
                lhs.wrapping_shl(shift) as i64
            }
            SsaOp::Shr | SsaOp::Lshr => {
                let (a, b) = expect_binary(ins)?;
                let lhs = resolve(a, &values)? as u64;
                let shift = (resolve(b, &values)? as u64 & 63) as u32;
                lhs.wrapping_shr(shift) as i64
            }
            SsaOp::Ashr => {
                let (a, b) = expect_binary(ins)?;
                let lhs = resolve(a, &values)?;
                let shift = (resolve(b, &values)? as u64 & 63) as u32;
                lhs.wrapping_shr(shift)
            }
            SsaOp::Eq => {
                let (a, b) = expect_binary(ins)?;
                i64::from(resolve(a, &values)? == resolve(b, &values)?)
            }
            SsaOp::Ne => {
                let (a, b) = expect_binary(ins)?;
                i64::from(resolve(a, &values)? != resolve(b, &values)?)
            }
            SsaOp::Lt => {
                let (a, b) = expect_binary(ins)?;
                i64::from(resolve(a, &values)? < resolve(b, &values)?)
            }
            SsaOp::Gt => {
                let (a, b) = expect_binary(ins)?;
                i64::from(resolve(a, &values)? > resolve(b, &values)?)
            }
            SsaOp::Ult => {
                let (a, b) = expect_binary(ins)?;
                i64::from((resolve(a, &values)? as u64) < (resolve(b, &values)? as u64))
            }
            SsaOp::Ule => {
                let (a, b) = expect_binary(ins)?;
                i64::from((resolve(a, &values)? as u64) <= (resolve(b, &values)? as u64))
            }
            SsaOp::Ugt => {
                let (a, b) = expect_binary(ins)?;
                i64::from((resolve(a, &values)? as u64) > (resolve(b, &values)? as u64))
            }
            SsaOp::Uge => {
                let (a, b) = expect_binary(ins)?;
                i64::from((resolve(a, &values)? as u64) >= (resolve(b, &values)? as u64))
            }
            SsaOp::Neg => {
                let a = expect_unary(ins)?;
                resolve(a, &values)?.wrapping_neg()
            }
            SsaOp::Not => {
                let a = expect_unary(ins)?;
                !resolve(a, &values)?
            }
            SsaOp::Select => {
                let (cond, t, e) = expect_ternary(ins)?;
                if resolve(cond, &values)? != 0 {
                    resolve(t, &values)?
                } else {
                    resolve(e, &values)?
                }
            }
        };
        values.push(out);
    }

    resolve(func.ret_operand, &values)
}

/// Static SSA cost metrics derived purely from the `noble-ssa/0` DAG.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaticCostMetrics {
    pub ssa_op_count: u32,
    pub ssa_live_op_count: u32,
    pub ssa_dead_op_count: u32,
    pub ssa_critical_path_depth: u32,
    pub ssa_weighted_cost: u32,
}

/// Compute deterministic SSA instruction count, live/dead op split, critical-path
/// depth, and weighted static cost.
#[must_use]
pub fn compute_static_cost(func: &SsaFunction) -> StaticCostMetrics {
    let n = func.instrs.len();
    let mut depths = vec![0u32; n];
    let mut weighted_cost: u32 = 0;

    let opnd_depth = |opnd: ResolvedOperand, ds: &[u32]| -> u32 {
        match opnd {
            ResolvedOperand::Param(_) | ResolvedOperand::Imm(_) => 0,
            ResolvedOperand::Instr(idx) => ds.get(idx).copied().unwrap_or(0),
        }
    };

    for (idx, ins) in func.instrs.iter().enumerate() {
        weighted_cost = weighted_cost.saturating_add(ins.op.static_weight());
        let max_in = match ins.args {
            InstrArgs::Const(_) => 0,
            InstrArgs::Unary(a) => opnd_depth(a, &depths),
            InstrArgs::Binary(a, b) => opnd_depth(a, &depths).max(opnd_depth(b, &depths)),
            InstrArgs::Ternary(a, b, c) => opnd_depth(a, &depths)
                .max(opnd_depth(b, &depths))
                .max(opnd_depth(c, &depths)),
        };
        depths[idx] = max_in.saturating_add(1);
    }

    let critical_path = opnd_depth(func.ret_operand, &depths);

    // Reverse liveness walk from ret_operand to identify dead instructions.
    let mut live = vec![false; n];
    let mut stack = Vec::new();
    if let ResolvedOperand::Instr(ret_idx) = func.ret_operand
        && ret_idx < n
    {
        live[ret_idx] = true;
        stack.push(ret_idx);
    }
    while let Some(idx) = stack.pop() {
        let Some(ins) = func.instrs.get(idx) else {
            continue;
        };
        for opnd in ins.args.operands() {
            if let ResolvedOperand::Instr(dep) = opnd
                && dep < n
                && !live[dep]
            {
                live[dep] = true;
                stack.push(dep);
            }
        }
    }

    let live_count = live.iter().filter(|&&is_live| is_live).count() as u32;
    let total_count = n as u32;

    StaticCostMetrics {
        ssa_op_count: total_count,
        ssa_live_op_count: live_count,
        ssa_dead_op_count: total_count.saturating_sub(live_count),
        ssa_critical_path_depth: critical_path,
        ssa_weighted_cost: weighted_cost,
    }
}

/// Deterministic SplitMix64 PRNG matching `rsi-lab`'s `_SplitMix64`.
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn next_i64(&mut self) -> i64 {
        self.next_u64() as i64
    }
}

/// Deterministic BV64 test vectors matching `rsi-lab`'s `generate_bv64_vectors`
/// bit-for-bit (`public` followed by `hidden`).
pub fn generate_bv64_vectors(
    num_params: usize,
    seed: u64,
    n_public: usize,
    n_hidden: usize,
) -> Result<Vec<Vec<i64>>, SsaError> {
    if num_params > MAX_SSA_PARAMS {
        return Err(SsaError::new(
            SsaErrorCode::ArityMismatch,
            format!("parameter count {num_params} exceeds maximum bound {MAX_SSA_PARAMS}"),
            0,
        ));
    }
    let total = n_public.saturating_add(n_hidden);
    if total > MAX_BV64_VECTORS {
        return Err(SsaError::new(
            SsaErrorCode::Parse,
            format!("vector count {total} exceeds maximum bound {MAX_BV64_VECTORS}"),
            0,
        ));
    }
    if num_params == 0 {
        return Ok(vec![Vec::new()]);
    }

    let mut rng = SplitMix64::new(seed);
    let public_seeds: [[i64; 4]; 5] = [
        [1, 2, 3, 4],
        [5, -3, 7, 2],
        [0, 11, -4, 9],
        [-7, 6, 2, -5],
        [13, 4, -9, 1],
    ];

    let mut vectors = Vec::with_capacity(total);
    for idx in 0..n_public {
        if let Some(base) = public_seeds.get(idx) {
            let mut row = Vec::with_capacity(num_params);
            for j in 0..num_params {
                row.push(base[j % base.len()]);
            }
            vectors.push(row);
        } else {
            let mut row = Vec::with_capacity(num_params);
            for _ in 0..num_params {
                row.push((rng.next_u64() % 31) as i64 - 15);
            }
            vectors.push(row);
        }
    }

    let edge_vals: [i64; 13] = [
        0,
        1,
        -1,
        2,
        -2,
        63,
        64,
        127,
        -128,
        i64::MAX,
        i64::MIN,
        0x5555_5555_5555_5555_i64,
        0xAAAA_AAAA_AAAA_AAAA_u64 as i64,
    ];
    for i in 0..n_hidden {
        if i < edge_vals.len() {
            let v0 = edge_vals[i];
            let mut row = Vec::with_capacity(num_params);
            for j in 0..num_params {
                if j == 0 {
                    row.push(v0);
                } else {
                    row.push(edge_vals[(i + j * 3) % edge_vals.len()]);
                }
            }
            vectors.push(row);
        } else {
            let mut row = Vec::with_capacity(num_params);
            for _ in 0..num_params {
                row.push(rng.next_i64());
            }
            vectors.push(row);
        }
    }
    Ok(vectors)
}

/// Compute deterministic composite cost combining static SSA metrics and
/// lowered Cranelift machine-code metrics. Always `>= 1.0`.
#[must_use]
pub fn compute_composite_cost(
    static_cost: StaticCostMetrics,
    machine_inst_count_opt: u32,
    machine_code_bytes_opt: u32,
) -> f64 {
    let raw = f64::from(static_cost.ssa_op_count)
        + 1.5 * f64::from(static_cost.ssa_critical_path_depth)
        + 0.5 * f64::from(static_cost.ssa_weighted_cost)
        + f64::from(machine_inst_count_opt)
        + 0.25 * f64::from(machine_code_bytes_opt);
    let clamped = if raw < 1.0 { 1.0 } else { raw };
    (clamped * 1000.0).round() / 1000.0
}

/// Wall-clock Cranelift JIT execution timing metrics for one `noble-ssa/0` function.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JitTimingMetrics {
    pub samples: u32,
    pub iters_per_sample: u64,
    pub raw_samples_ns: Vec<u64>,
    pub median_ns: f64,
    pub p95_ns: f64,
    pub ns_per_iter_median: f64,
}

/// Pure deterministic summary of raw wall-clock JIT batch timing samples.
#[must_use]
pub fn summarize_jit_timing(
    raw_samples_ns: Vec<u64>,
    iters_per_sample: u64,
) -> Option<JitTimingMetrics> {
    if raw_samples_ns.is_empty() || iters_per_sample == 0 {
        return None;
    }
    let mut sorted = raw_samples_ns.clone();
    sorted.sort_unstable();
    let len = sorted.len();
    let median_ns = if len % 2 == 1 {
        sorted[len / 2] as f64
    } else {
        (sorted[len / 2 - 1] as f64 + sorted[len / 2] as f64) / 2.0
    };
    let p95_idx = (len * 95).div_ceil(100).saturating_sub(1);
    let p95_ns = sorted[p95_idx] as f64;
    let median_rounded = round6(median_ns);
    let p95_rounded = round6(p95_ns);
    let ns_per_iter_median = round6(median_ns / (iters_per_sample as f64));
    Some(JitTimingMetrics {
        samples: len as u32,
        iters_per_sample,
        raw_samples_ns,
        median_ns: median_rounded,
        p95_ns: p95_rounded,
        ns_per_iter_median,
    })
}

/// Round floating-point ratios deterministically to 6 decimal places for
/// byte-identical cross-run receipts.
#[must_use]
pub fn round6(val: f64) -> f64 {
    if !val.is_finite() {
        return 0.0;
    }
    (val * 1_000_000.0).round() / 1_000_000.0
}

/// Validate that a receipt label does not embed host-local absolute paths.
pub fn validate_no_host_path(label: &str) -> Result<(), SsaError> {
    for forbidden in ["/home/", "/Users/", "/root/", "/nix/store/"] {
        if label.contains(forbidden) {
            return Err(SsaError::new(
                SsaErrorCode::Parse,
                format!("label contains forbidden host-local path marker '{forbidden}'"),
                0,
            ));
        }
    }
    Ok(())
}

/// Seal a JSON object string (ending in `}`) by appending `"receipt_sha256":"<sha256>"`
/// computed over the exact unsealed body JSON.
pub fn seal_json_object(body_json: &str) -> Result<(String, String), SsaError> {
    let prefix = body_json.strip_suffix('}').ok_or_else(|| {
        SsaError::new(
            SsaErrorCode::Parse,
            "cannot seal non-object JSON payload",
            0,
        )
    })?;
    let receipt_sha256 = sha256_hex(body_json.as_bytes());
    let sealed = format!("{prefix},\"receipt_sha256\":\"{receipt_sha256}\"}}\n");
    Ok((sealed, receipt_sha256))
}

/// Independently verify a sealed JSON receipt produced by `seal_json_object`.
#[must_use]
pub fn verify_sealed_json(raw: &str) -> bool {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw) else {
        return false;
    };
    let Some(expected_sha) = parsed.get("receipt_sha256").and_then(|v| v.as_str()) else {
        return false;
    };
    if expected_sha.len() != 64 || !expected_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let marker = format!(",\"receipt_sha256\":\"{expected_sha}\"}}");
    let stripped = raw.trim_end_matches('\n');
    let Some(prefix) = stripped.strip_suffix(&marker) else {
        return false;
    };
    let body = format!("{prefix}}}");
    sha256_hex(body.as_bytes()) == expected_sha
}
