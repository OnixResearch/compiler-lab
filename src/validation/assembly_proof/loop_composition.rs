use super::{Bundle, KernelControl};
use crate::evaluator::{Operand, Step};
use crate::integer::Op;
use std::fmt::Write;

struct Block {
    head: usize,
    body: usize,
    back: usize,
    counter: u32,
}

fn blocks(bundle: &Bundle, collect: bool) -> Option<(Vec<Block>, u64)> {
    if !bundle.artifact.target.starts_with("aarch64") || bundle.case.buffers.is_some() {
        return None;
    }
    let n = bundle.case.steps.len();
    if !(2..=256).contains(&n) || bundle.artifact.bytes.len() != n * 32 + 12 {
        return None;
    }
    let Step::Loop {
        limit,
        op: Op::Add,
        immediate: 0,
        operand: Operand::Mixed,
    } = bundle.case.steps[0]
    else {
        return None;
    };
    let modulus = u64::from(limit) + 1;
    if !modulus.is_power_of_two()
        || !(2..=32).contains(&modulus)
        || !bundle.case.steps.iter().all(|step| {
            matches!(step,
            Step::Loop { limit: other, op: Op::Add, immediate: 0, operand: Operand::Mixed } if *other == limit)
        })
    {
        return None;
    }
    let word = |offset: usize| {
        u32::from_le_bytes(
            bundle.artifact.bytes[offset..offset + 4]
                .try_into()
                .unwrap(),
        )
    };
    let rotation_word = word(n * 16);
    let rotation_register = rotation_word & 31;
    if !(1..=17).contains(&rotation_register)
        || rotation_word != (0x93c1_bc20 | rotation_register)
        || word(n * 16 + 4) != (0xca00_0000 | (rotation_register << 16))
        || word(n * 16 + 8) != 0xd65f_03c0
    {
        return None;
    }
    let mut result = if collect {
        Vec::with_capacity(n)
    } else {
        Vec::new()
    };
    for j in 0..n {
        let init = j * 16;
        let head = init + 4;
        let body = n * 16 + 12 + (n - 1 - j) * 16;
        let back = body + 12;
        let counter = word(init) & 31;
        let count = word(head) & 31;
        let temporary = word(body) & 31;
        if ![counter, count, temporary]
            .iter()
            .all(|r| (2..=17).contains(r))
            || counter == count
            || counter == temporary
            || word(init) != (0xd280_0000 | counter)
            || word(head) != (0x9240_0020 | ((modulus.trailing_zeros() - 1) << 10) | count)
            || word(head + 4) != (0xeb00_001f | (count << 16) | (counter << 5))
            || word(head + 8) != (0x5400_0003 | (((body - (head + 8)) as u32 / 4) << 5))
            || word(body) != (0xca00_0020 | (counter << 16) | temporary)
            || word(body + 4) != (0x8b00_0000 | (temporary << 16))
            || word(body + 8) != (0x9100_0400 | (counter << 5) | counter)
            || word(back)
                != (0x1400_0000 | (((head as i64 - back as i64) / 4) as u32 & 0x03ff_ffff))
        {
            return None;
        }
        if collect {
            result.push(Block {
                head,
                body,
                back,
                counter,
            });
        }
    }
    Some((result, modulus))
}

pub(super) fn supports(bundle: &Bundle) -> bool {
    blocks(bundle, false).is_some()
}

pub(super) fn proof(bundle: &Bundle, control: KernelControl) -> Option<String> {
    let (blocks, modulus) = blocks(bundle, true)?;
    let n = blocks.len();
    let mut text = COMMON.to_owned();
    writeln!(text, "let lab_composed_result_0 = new_definition `lab_composed_result_0 (x:int64) (y:int64) = x`;;").unwrap();
    writeln!(text, "let lab_composed_events_0 = new_definition `lab_composed_events_0 (pc:num) (y:int64) = ([]:armevent list)`;;").unwrap();
    writeln!(text, "let LAB_COMPOSED_EVENTS_0_SAFE = prove (`!pc y rr wr. memaccess_inbounds (lab_composed_events_0 pc y) rr wr`, REWRITE_TAC[lab_composed_events_0;memaccess_inbounds_def;ALL]);;").unwrap();
    for (j, b) in blocks.iter().enumerate() {
        let next = j + 1;
        writeln!(text, "let lab_composed_result_{next} = new_definition `lab_composed_result_{next} (x:int64) (y:int64) = lab_iter LabAdd 0 y (val y MOD {modulus}) (lab_composed_result_{j} x y)`;;").unwrap();
        writeln!(text, "let lab_composed_events_{next} = new_definition `lab_composed_events_{next} (pc:num) (y:int64) = CONS (EventJump (word(pc + {}),word(pc + {}))) (APPEND (lab_composed_jumps pc {} {} {} (val y MOD {modulus})) (lab_composed_events_{j} pc y))`;;",b.head+8,b.head+12,b.head,b.body,b.back).unwrap();
        writeln!(text, "let LAB_COMPOSED_EVENTS_{next}_SAFE = prove (`!pc y rr wr. memaccess_inbounds (lab_composed_events_{next} pc y) rr wr`, REWRITE_TAC[lab_composed_events_{next};memaccess_inbounds_def;ALL;ALL_APPEND;REWRITE_RULE[memaccess_inbounds_def] LAB_COMPOSED_JUMPS_SAFE;REWRITE_RULE[memaccess_inbounds_def] LAB_COMPOSED_EVENTS_{j}_SAFE]);;").unwrap();
    }
    let mut definitions = String::new();
    for j in 0..=n {
        if j != 0 {
            definitions.push(';');
        }
        write!(definitions, "lab_composed_result_{j}").unwrap();
    }
    writeln!(text, "let LAB_COMPOSED_CASE = prove (`!x y:int64. lab_eval lab_case x y = word_xor (lab_composed_result_{n} x y) (word_rol y 17)`, REWRITE_TAC[lab_case;lab_eval;lab_steps;LAB_LOOP_EXACT_PAIR;FST;SND;REPLICATE;{definitions}] THEN CONV_TAC NUM_REDUCE_CONV THEN REWRITE_TAC[]);;").unwrap();
    writeln!(text, "let lab_composed_final asl = let trace = lab_trace asl in ENSURES_FINAL_STATE_TAC THEN ASM_SIMP_TAC lab_word_rules THEN CONV_TAC NUM_REDUCE_CONV THEN ASM_SIMP_TAC lab_word_rules THEN REPEAT CONJ_TAC THEN TRY(EXISTS_TAC trace) THEN ASM_REWRITE_TAC[APPEND;memaccess_inbounds_def;ALL;REWRITE_RULE[memaccess_inbounds_def] LAB_COMPOSED_EVENTS_{n}_SAFE] THEN TRY(WORD_ARITH_TAC) THEN TRY(ASM_ARITH_TAC) THEN lab_retain_goal \"composed-final\";;").unwrap();
    text.push_str("let lab_eval_generic_theorem = try prove(lab_generic_statement, REPEAT GEN_TAC THEN STRIP_TAC THEN REWRITE_TAC[C_ARGUMENTS;C_RETURN;MAYCHANGE_REGS_AND_FLAGS_PERMITTED_BY_ABI;MODIFIABLE_GPRS;MODIFIABLE_SIMD_REGS;MODIFIABLE_UPPER_SIMD_REGS] THEN REWRITE_TAC(!simulation_precanon_thms) THEN REWRITE_TAC[LAB_COMPOSED_CASE] THEN ");
    writeln!(text,"SUBGOAL_THEN `val(y:int64) MOD {modulus} < {modulus}` ASSUME_TAC THENL [REWRITE_TAC[MOD_LT_EQ_LT] THEN ARITH_TAC;ALL_TAC] THEN").unwrap();
    for (j, b) in blocks.iter().enumerate() {
        let next = j + 1;
        writeln!(text, "ENSURES_SEQUENCE_TAC `pc + {}` `\\s. read X0 s = lab_composed_result_{next} x y /\\ read X1 s = y /\\ read X30 s = returnaddress /\\ read SP s = stackpointer /\\ read events s = APPEND (lab_composed_events_{next} pc y) e` THEN CONJ_TAC THENL [", next*16).unwrap();
        let initial = if j == 0 {
            "lab_composed_result_0;lab_composed_events_0"
        } else {
            ""
        };
        let close = format!(
            "lab_composed_close [lab_composed_result_{next};lab_composed_events_{next};{initial}]"
        );
        writeln!(text, "ASM_CASES_TAC `val(y:int64) MOD {modulus} = 0` THENL [ENSURES_INIT_TAC \"s0\" THEN lab_run_to @@FUEL@@ 1 `word(pc + {}):int64` ({close});",next*16).unwrap();
        let counter = if j == 0 && matches!(control, KernelControl::WrongInvariant) {
            "word (i + 1)"
        } else {
            "word i"
        };
        writeln!(text, "ENSURES_WHILE_UP_TAC `val(y:int64) MOD {modulus}` `pc + {h}` `pc + {h}` `\\i s. read X0 s = lab_iter LabAdd 0 y i (lab_composed_result_{j} x y) /\\ read X1 s = y /\\ read X{r} s = {counter} /\\ read X30 s = returnaddress /\\ read SP s = stackpointer /\\ read events s = APPEND (APPEND (lab_composed_jumps pc {h} {body} {back} i) (lab_composed_events_{j} pc y)) e` THEN REPEAT CONJ_TAC THENL [ASM_REWRITE_TAC[];",h=b.head,r=b.counter,body=b.body,back=b.back).unwrap();
        writeln!(text,"ENSURES_INIT_TAC \"s0\" THEN lab_run_to @@FUEL@@ 1 `word(pc + {}):int64` (lab_composed_close [{initial}]);",b.head).unwrap();
        writeln!(text,"X_GEN_TAC `i:num` THEN STRIP_TAC THEN SUBGOAL_THEN `i < 2 EXP 64` ASSUME_TAC THENL [ASM_ARITH_TAC;ALL_TAC] THEN VAL_INT64_TAC `i:num` THEN ENSURES_INIT_TAC \"s0\" THEN (if @@FUEL@@ = 0 then failwith \"Incomplete machine execution bound\" else ARM_SINGLE_STEP_TAC lab_exec \"s1\" THEN lab_run_to (@@FUEL@@ - 1) 2 `word(pc + {}):int64` (lab_composed_close []));",b.head).unwrap();
        text.push_str("X_GEN_TAC `i:num` THEN STRIP_TAC THEN ENSURES_INIT_TAC \"s0\" THEN ENSURES_FINAL_STATE_TAC THEN ASM_REWRITE_TAC[];\n");
        writeln!(text,"VAL_INT64_TAC `val(y:int64) MOD {modulus}` THEN ENSURES_INIT_TAC \"s0\" THEN lab_run_to @@FUEL@@ 1 `word(pc + {}):int64` ({close})]];",next*16).unwrap();
    }
    text.push_str("ENSURES_INIT_TAC \"s0\" THEN lab_run_to @@FUEL@@ 1 `returnaddress:int64` lab_composed_final");
    for _ in 0..n {
        text.push(']');
    }
    text.push_str(") with Failure detail -> if detail = \"Incomplete machine execution bound\" then failwith detail else failwith (\"Loop invariant proof failed: \" ^ detail);;\nlet lab_generic_theorem = REWRITE_RULE[GSYM lab_spec_equivalence] lab_eval_generic_theorem;;\nlet lab_theorem = SPEC `@@ADDRESS@@:num` lab_eval_generic_theorem;;\nlet _ = Printf.printf \"\\nCOMPILER_LAB_LOOP_INVARIANT_ACCEPT:@@IDENTITY@@\\n%!\";;\n");
    Some(text)
}

const COMMON: &str = r#"
let lab_composed_jumps = new_recursive_definition num_RECURSION
 `(lab_composed_jumps pc lab_h lab_b lab_t 0 = ([]:armevent list)) /\
  (lab_composed_jumps pc lab_h lab_b lab_t (SUC i) =
   CONS (EventJump (word(pc + lab_t),word(pc + lab_h)))
    (CONS (EventJump (word(pc + lab_h + 8),word(pc + lab_b)))
     (lab_composed_jumps pc lab_h lab_b lab_t i)))`;;
let LAB_COMPOSED_JUMPS_SAFE = prove
 (`!pc h b t i rr wr. memaccess_inbounds (lab_composed_jumps pc h b t i) rr wr`,
  REWRITE_TAC[memaccess_inbounds_def] THEN REPEAT GEN_TAC THEN
  SPEC_TAC(`i:num`,`i:num`) THEN INDUCT_TAC THEN
  ASM_REWRITE_TAC[lab_composed_jumps;ALL]);;
let lab_reject_refuted_invariant (_,w) =
  let refutation =
    try Some(prove(mk_neg w,CONV_TAC WORD_REDUCE_CONV))
    with Failure _ -> None in
  match refutation with
  | Some th ->
      if hyp th <> [] then failwith "Unexpected invariant refutation hypothesis"
      else if not(aconv (concl th) (mk_neg w))
      then failwith "Changed invariant refutation claim"
      else if not(lab_same_axioms()) then failwith "Unexpected kernel axiom"
      else (print_thm th;
        print_endline "COMPILER_LAB_INVARIANT_REFUTED:@@IDENTITY@@";
        failwith "Kernel-refuted loop invariant obligation")
  | None ->
      print_endline "COMPILER_LAB_INVARIANT_UNPROVED:@@IDENTITY@@";
      failwith "Unclosed loop invariant obligation";;
let _ =
  try
    ignore(lab_reject_refuted_invariant ([],`(x:int64) = word 0`));
    failwith "Unexpected non-refutable obligation result"
  with Failure detail ->
    if detail = "Unclosed loop invariant obligation"
    then print_endline "COMPILER_LAB_NONREFUTABLE_INVARIANT_CONTROL:@@IDENTITY@@"
    else failwith detail;;
let lab_composed_close rules asl =
  ENSURES_FINAL_STATE_TAC THEN
  ASM_REWRITE_TAC([GSYM ADD1;lab_iter;lab_operation;lab_composed_jumps;APPEND;APPEND_ASSOC;GSYM ADD_ASSOC] @ lab_word_rules @ rules) THEN
  REWRITE_TAC[ADD1;GSYM WORD_ADD] THEN TRY(WORD_ARITH_TAC) THEN TRY(ASM_ARITH_TAC) THEN
  lab_retain_goal "composed-loop-invariant" THEN lab_reject_refuted_invariant;;
"#;
