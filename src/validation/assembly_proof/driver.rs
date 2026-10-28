pub const TEMPLATE: &str = r#"
let lab_initial_axioms = axioms();;
needs "arm/proofs/base.ml";;
needs "arm/proofs/consttime.ml";;

let lab_same_axioms () =
  let before = map concl lab_initial_axioms and after = map concl (axioms()) in
  length before = length after &&
  forall (fun t -> exists (aconv t) before) after;;

@@AXIOM_CONTROL@@
let _ = if not (lab_same_axioms()) then failwith "Unexpected kernel axiom";;

let lab_mc = new_definition `lab_mc:byte list = @@BYTES@@`;;
let lab_spec = new_definition `lab_spec (x:int64) (y:int64) = @@SPEC@@`;;
let lab_exec =
  try ARM_MK_EXEC_RULE lab_mc with Failure detail ->
    prerr_endline ("LAB_UNSUPPORTED_DECODE:" ^ detail); exit 3;;
let lab_generic_statement =
 `!pc x y stackpointer returnaddress e.
    aligned 16 stackpointer /\
    1048576 <= val stackpointer /\
    aligned 4 returnaddress /\
    nonoverlapping (returnaddress,4) (word pc,@@SIZE@@) /\
    nonoverlapping (word pc,@@SIZE@@)
      (word_sub stackpointer (word 1048576),1048576)
    ==> ensures arm
      (\s. aligned_bytes_loaded s (word pc) lab_mc /\
           read PC s = word pc /\
           read X30 s = returnaddress /\
           read SP s = stackpointer /\
           C_ARGUMENTS [x;y] s /\ read events s = e)
      (\s. read PC s = returnaddress /\
           C_RETURN s = lab_spec x y /\
           ?e2. read events s = APPEND e2 e /\
                memaccess_inbounds e2
                  [(word_sub stackpointer (word 1048576),1048576);
                   (word pc,@@SIZE@@)]
                  [(word_sub stackpointer (word 1048576),1048576)])
      (MAYCHANGE_REGS_AND_FLAGS_PERMITTED_BY_ABI ,,
       MAYCHANGE [memory :> bytes
         (word_sub stackpointer (word 1048576),1048576)])`;;

let lab_statement =
  let pc,statement = dest_forall lab_generic_statement in
  vsubst [`@@ADDRESS@@:num`,pc] statement;;

let lab_component_read name t =
  is_eq t && is_binary "read" (lhs t) &&
  let component,_ = dest_binary "read" (lhs t) in
  is_const component && name_of component = name;;

let lab_pc asl =
  rhs (concl (snd (find (fun (_,th) -> lab_component_read "PC" (concl th)) asl)));;

let lab_trace asl =
  let value = rhs (concl (snd
    (find (fun (_,th) -> lab_component_read "events" (concl th)) asl))) in
  let rec prefix value =
    if value = `e:uarch_event list` then []
    else let a,b = dest_cons value in a::prefix b in
  mk_list (prefix value,`:uarch_event`);;

let lab_mask_rules = map
  (fun k -> CONV_RULE NUM_REDUCE_CONV
    (ISPECL [`y:int64`; mk_small_numeral k] VAL_WORD_AND_MASK_WORD))
  (0--6);;

let lab_add_bounds ((asl,w) as goal) =
  let terms = itlist (fun (_,th) acc ->
      union (find_terms (fun t -> is_binary "MOD" t && is_numeral(rand t))
        (concl th)) acc) asl [] in
  let ranges = mapfilter (fun t ->
    let n = rand t in
    EQT_ELIM ((REWRITE_CONV[MOD_LT_EQ_LT] THENC NUM_REDUCE_CONV)
      (mk_binop `(<):num->num->bool` t n))) terms in
  MAP_EVERY ASSUME_TAC ranges goal;;

let lab_normalize =
  RULE_ASSUM_TAC(REWRITE_RULE lab_mask_rules) THEN
  ASM_REWRITE_TAC lab_mask_rules THEN
  lab_add_bounds THEN TRY(ASM_ARITH_TAC);;

let lab_rotation_rule =
  let w = `w:int64` and k = `k:int64` in
  let th = REWRITE_RULE[DIMINDEX_64] (ISPECL [w;k] WORD_JROL_JROR) in
  let premise = EQT_ELIM (NUM_DIVIDES_CONV (lhand(concl th))) in
  GENL [w;k] (SYM (MP th premise));;

let lab_word_rules =
  [ARITH; ADD_CLAUSES; WORD_MUL; WORD_VAL; MOD_MOD_REFL;
   WORD_XOR_0; WORD_AND_0; WORD_OR_0; WORD_ADD_0;
   WORD_SUB_0; WORD_SUB_LZERO; lab_rotation_rule; word_jrol;
   REWRITE_RULE[DIMINDEX_64] (ISPEC `y:int64` WORD_SUBWORD_JOIN_SELF);
   REWRITE_RULE[DIMINDEX_64] (ISPEC `y:int64` WORD_ROL_ROR_GEN)];;

let lab_retain_goal stage goal =
  Printf.printf "\nCOMPILER_LAB_REMAINING_GOAL:%s\n%!" stage;
  PRINT_GOAL_TAC goal;;

let lab_signed_comparison = prove
 (`!x y:int64.
      (ival (word_sub x y) < &0 <=>
       ~(ival x - ival y = ival (word_sub x y))) <=>
      ~(ival x < ival y)`,
  REPEAT GEN_TAC THEN TRY(WORD_ARITH_TAC) THEN
  lab_retain_goal "signed-comparison-equivalence");;

let lab_finish asl =
  let trace = lab_trace asl in
  RULE_ASSUM_TAC(REWRITE_RULE[VAL_WORD_SUB_EQ_0; VAL_EQ; lab_signed_comparison]) THEN
  ENSURES_FINAL_STATE_TAC THEN
  ASM_SIMP_TAC([lab_spec; LET_DEF; LET_END_DEF;
    word_jshl; word_jshr; word_jushr; DIMINDEX_64] @
    lab_mask_rules @ lab_word_rules) THEN
  CONV_TAC NUM_REDUCE_CONV THEN
  ASM_SIMP_TAC lab_word_rules THEN
  REPEAT CONJ_TAC THEN
  TRY(EXISTS_TAC trace) THEN
  ASM_REWRITE_TAC[APPEND] THEN
  TRY(DISCHARGE_CONCRETE_MEMACCESS_INBOUNDS_TAC) THEN
  lab_retain_goal "before-word-arithmetic" THEN
  TRY(W(fun (_,w) -> MATCH_ACCEPT_TAC (WORD_BITWISE_RULE w))) THEN
  TRY(WORD_ARITH_TAC) THEN
  TRY(ASM_ARITH_TAC);;

let rec lab_run fuel index goal =
  (lab_normalize THEN lab_step fuel index) goal
and lab_step fuel index ((asl,w) as goal) =
  if lab_pc asl = `returnaddress:int64` then lab_finish asl goal
  else if fuel = 0 then failwith "Incomplete machine execution bound"
  else
    match try Some(find_term is_cond (lab_pc asl)) with Failure _ -> None with
    | Some conditional ->
        let condition,_ = dest_cond conditional in
        (ASM_CASES_TAC condition THEN
         POP_ASSUM(fun th -> RULE_ASSUM_TAC(REWRITE_RULE[th]) THEN ASSUME_TAC th) THEN
         ASM_REWRITE_TAC[] THEN
         lab_run fuel index) goal
    | None ->
        (ARM_SINGLE_STEP_TAC lab_exec ("s" ^ string_of_int index) THEN
         lab_run (fuel - 1) (index + 1)) goal;;

let lab_generic_theorem = prove(lab_generic_statement,
  REPEAT GEN_TAC THEN STRIP_TAC THEN
  REWRITE_TAC[C_ARGUMENTS; C_RETURN;
    MAYCHANGE_REGS_AND_FLAGS_PERMITTED_BY_ABI;
    MODIFIABLE_GPRS; MODIFIABLE_SIMD_REGS; MODIFIABLE_UPPER_SIMD_REGS] THEN
  REWRITE_TAC(!simulation_precanon_thms) THEN
  ENSURES_INIT_TAC "s0" THEN
  lab_run @@FUEL@@ 1 THEN
  lab_retain_goal "unclosed-theorem");;

let lab_theorem = SPEC `@@ADDRESS@@:num` lab_generic_theorem;;

let _ =
  if hyp lab_theorem <> [] then failwith "Unexpected theorem hypothesis"
  else if not (aconv (concl lab_theorem) lab_statement) then
    failwith "Changed theorem claim"
  else if not (lab_same_axioms()) then failwith "Unexpected kernel axiom"
  else Printf.printf "\nCOMPILER_LAB_KERNEL_ACCEPT:@@IDENTITY@@\n%!";;
"#;
