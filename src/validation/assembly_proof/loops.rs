use super::{Bundle, KernelControl};
use crate::evaluator::{Operand, Step};
use crate::integer::Op;

pub(super) fn supports(bundle: &Bundle) -> bool {
    if !bundle.artifact.target.starts_with("aarch64") || bundle.case.buffers.is_some() {
        return false;
    }
    let [
        Step::Loop {
            limit,
            op: Op::Add,
            immediate: 0,
            operand: Operand::Mixed,
        },
    ] = bundle.case.steps.as_slice()
    else {
        return false;
    };
    let modulus = u64::from(*limit) + 1;
    if !modulus.is_power_of_two() || !(2..=32).contains(&modulus) {
        return false;
    }
    let mask = 0x9240_002d_u32 | ((modulus.trailing_zeros() - 1) << 10);
    let words = [
        0xd280_0004,
        mask,
        0xeb0d_009f,
        0x5400_0083,
        0x93c1_bc2f,
        0xca0f_0000,
        0xd65f_03c0,
        0xca04_0022,
        0x8b02_0000,
        0x9100_0484,
        0x17ff_fff7,
    ];
    bundle.artifact.bytes.len() == words.len() * 4
        && bundle
            .artifact
            .bytes
            .as_chunks::<4>()
            .0
            .iter()
            .zip(words)
            .all(|(actual, expected)| *actual == expected.to_le_bytes())
}

pub(super) fn proof(bundle: &Bundle, control: KernelControl) -> Option<String> {
    if !supports(bundle) {
        return None;
    }
    let Step::Loop { limit, .. } = bundle.case.steps[0] else {
        unreachable!()
    };
    Some(
        TEMPLATE
            .replace("@@MODULUS@@", &(u64::from(limit) + 1).to_string())
            .replace(
                "@@COUNTER@@",
                if matches!(control, KernelControl::WrongInvariant) {
                    "word (i + 1)"
                } else {
                    "word i"
                },
            ),
    )
}

const TEMPLATE: &str = r#"
let lab_loop_jumps = new_recursive_definition num_RECURSION
 `(lab_loop_jumps pc 0 = ([]:armevent list)) /\
  (lab_loop_jumps pc (SUC i) =
    CONS (EventJump (word(pc + 40),word(pc + 4)))
      (CONS (EventJump (word(pc + 12),word(pc + 28))) (lab_loop_jumps pc i)))`;;
let LAB_LOOP_JUMPS_SAFE = prove
 (`!pc i rr wr. memaccess_inbounds (lab_loop_jumps pc i) rr wr`,
  REWRITE_TAC[memaccess_inbounds_def] THEN GEN_TAC THEN INDUCT_TAC THEN
  ASM_REWRITE_TAC[lab_loop_jumps;ALL]);;
let lab_loop_close asl =
  ENSURES_FINAL_STATE_TAC THEN
  ASM_REWRITE_TAC([GSYM ADD1;lab_iter;lab_operation;lab_loop_jumps;APPEND] @ lab_word_rules) THEN
  REWRITE_TAC[ADD1;GSYM WORD_ADD] THEN
  TRY(WORD_ARITH_TAC) THEN TRY(ASM_ARITH_TAC) THEN
  lab_retain_goal "loop-invariant";;
let lab_loop_final asl =
  let trace = lab_trace asl in
  ENSURES_FINAL_STATE_TAC THEN
  ASM_SIMP_TAC([lab_iter;lab_operation;LET_DEF;LET_END_DEF;
    word_jshl;word_jshr;word_jushr;DIMINDEX_64] @ lab_word_rules) THEN
  CONV_TAC NUM_REDUCE_CONV THEN ASM_SIMP_TAC lab_word_rules THEN
  REPEAT CONJ_TAC THEN TRY(EXISTS_TAC trace) THEN
  ASM_REWRITE_TAC[APPEND;memaccess_inbounds_def;ALL;
    REWRITE_RULE[memaccess_inbounds_def] LAB_LOOP_JUMPS_SAFE] THEN
  TRY(WORD_ARITH_TAC) THEN TRY(ASM_ARITH_TAC) THEN
  lab_retain_goal "loop-final";;
let lab_eval_generic_theorem =
 try prove(lab_generic_statement,
  REPEAT GEN_TAC THEN STRIP_TAC THEN
  REWRITE_TAC[C_ARGUMENTS; C_RETURN;
    MAYCHANGE_REGS_AND_FLAGS_PERMITTED_BY_ABI;
    MODIFIABLE_GPRS;MODIFIABLE_SIMD_REGS;MODIFIABLE_UPPER_SIMD_REGS] THEN
  REWRITE_TAC(!simulation_precanon_thms) THEN
  REWRITE_TAC[lab_case;lab_eval;lab_steps;LAB_LOOP_EXACT_PAIR;FST;SND;REPLICATE] THEN
  CONV_TAC NUM_REDUCE_CONV THEN
  SUBGOAL_THEN `val(y:int64) MOD @@MODULUS@@ < @@MODULUS@@` ASSUME_TAC THENL
   [REWRITE_TAC[MOD_LT_EQ_LT] THEN ARITH_TAC; ALL_TAC] THEN
  ASM_CASES_TAC `val(y:int64) MOD @@MODULUS@@ = 0` THENL
   [ENSURES_INIT_TAC "s0" THEN
    lab_run_to @@FUEL@@ 1 `returnaddress:int64` lab_loop_final;
    ENSURES_WHILE_UP_TAC `val(y:int64) MOD @@MODULUS@@` `pc + 4` `pc + 4`
     `\i s. read X0 s = lab_iter LabAdd 0 y i x /\
            read X1 s = y /\
            read X4 s = @@COUNTER@@ /\
            read X30 s = returnaddress /\
            read SP s = stackpointer /\
            read events s = APPEND (lab_loop_jumps pc i) e` THEN
    REPEAT CONJ_TAC THENL
     [ASM_REWRITE_TAC[];
      ENSURES_INIT_TAC "s0" THEN
      lab_run_to @@FUEL@@ 1 `word(pc + 4):int64` lab_loop_close;
      X_GEN_TAC `i:num` THEN STRIP_TAC THEN
      SUBGOAL_THEN `i < 2 EXP 64` ASSUME_TAC THENL [ASM_ARITH_TAC; ALL_TAC] THEN
      VAL_INT64_TAC `i:num` THEN ENSURES_INIT_TAC "s0" THEN
      (if @@FUEL@@ = 0 then failwith "Incomplete machine execution bound"
       else ARM_SINGLE_STEP_TAC lab_exec "s1" THEN
         lab_run_to (@@FUEL@@ - 1) 2 `word(pc + 4):int64` lab_loop_close);
      X_GEN_TAC `i:num` THEN STRIP_TAC THEN
      ENSURES_INIT_TAC "s0" THEN ENSURES_FINAL_STATE_TAC THEN ASM_REWRITE_TAC[];
      VAL_INT64_TAC `val(y:int64) MOD @@MODULUS@@` THEN ENSURES_INIT_TAC "s0" THEN
      lab_run_to @@FUEL@@ 1 `returnaddress:int64` lab_loop_final]])
 with Failure detail ->
   if detail = "Incomplete machine execution bound" then failwith detail
   else failwith ("Loop invariant proof failed: " ^ detail);;
let lab_generic_theorem = REWRITE_RULE[GSYM lab_spec_equivalence] lab_eval_generic_theorem;;
let lab_theorem = SPEC `@@ADDRESS@@:num` lab_eval_generic_theorem;;
let _ = Printf.printf "\nCOMPILER_LAB_LOOP_INVARIANT_ACCEPT:@@IDENTITY@@\n%!";;
"#;
