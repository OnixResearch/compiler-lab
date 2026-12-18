(*
```ocaml
*)
let lab_counterexample_write = @@WRITE@@;;
let lab_counterexample_role = "@@ROLE@@";;

let LAB_ACCESS_OUTSIDE_RANGE = prove
 (`!n a l b k.
    0 < l /\ a < n /\ b + k <= n /\ (a < b \/ b + k <= a)
    ==> ~contained_modulo n (a,l) (b,k)`,
  REPEAT STRIP_TAC THEN
  FIRST_X_ASSUM(MP_TAC o SPEC `0:num` o REWRITE_RULE[contained_modulo]) THEN
  ASM_REWRITE_TAC[ADD_CLAUSES] THEN
  DISCH_THEN(X_CHOOSE_THEN `j:num` STRIP_ASSUME_TAC) THEN
  SUBGOAL_THEN `b + j < n` ASSUME_TAC THEN TRY ASM_ARITH_TAC THEN
  UNDISCH_TAC `(a:num == b + j) (mod n)` THEN
  ASM_SIMP_TAC[CONG; MOD_LT] THEN ASM_ARITH_TAC);;
let LAB_ACCESS_SPILL_OUTSIDE_RANGE = prove
 (`!n a l b k.
    0 < l /\ a + l <= n /\ b + k <= n /\ b < a /\ b + k < a + l
    ==> ~contained_modulo n (a,l) (b,k)`,
  REPEAT STRIP_TAC THEN
  FIRST_ASSUM(MP_TAC o SPEC `l - 1` o REWRITE_RULE[contained_modulo]) THEN
  SUBGOAL_THEN `l - 1 < l` ASSUME_TAC THEN TRY ASM_ARITH_TAC THEN
  ASM_REWRITE_TAC[] THEN
  DISCH_THEN(X_CHOOSE_THEN `j:num` STRIP_ASSUME_TAC) THEN
  SUBGOAL_THEN `a + (l - 1) < n /\ b + j < n` ASSUME_TAC THEN
  TRY ASM_ARITH_TAC THEN
  UNDISCH_TAC `(a + (l - 1) == b + j) (mod n)` THEN
  ASM_SIMP_TAC[CONG; MOD_LT] THEN ASM_ARITH_TAC);;
let lab_invalid_range_conv facts tm =
  let head,args = strip_comb tm in
  if is_const head && fst(dest_const head) = "contained_modulo" && length args = 3
  then (try
    let normalized = (REWRITE_CONV[DIMINDEX_64;VAL_WORD] THENC
      TOP_DEPTH_CONV(CHANGED_CONV WORD_REDUCE_CONV ORELSEC
                     CHANGED_CONV NUM_REDUCE_CONV)) tm in
    let reduced = rhs(concl normalized) in
    let _,parameters = strip_comb reduced in
    let modulus = hd parameters in
    let bound = mk_binop `(<):num->num->bool` `pc:num` modulus in
    let facts = filter (fun th ->
      let head,_ = strip_comb(concl th) in
      is_const head && mem (name_of head) ["<";"<="] &&
      vfree_in `pc:num` (concl th)) facts in
    let facts = map (CONV_RULE NUM_REDUCE_CONV) facts in
    let negative = TAC_PROOF((map (fun th -> "",th) facts,mk_neg reduced),
      SUBGOAL_THEN bound ASSUME_TAC THEN TRY ASM_ARITH_TAC THEN
      ASM_SIMP_TAC[MOD_LT] THEN
      (let spill = try
         let _,parameters = strip_comb reduced in
         let a,l = dest_pair(el 1 parameters)
         and b,k = dest_pair(el 2 parameters) in
         let a = dest_small_numeral a and l = dest_small_numeral l
         and b = dest_small_numeral b and k = dest_small_numeral k in
         b < a && b + k < a + l
       with Failure _ -> false in
       if spill
       then MATCH_MP_TAC LAB_ACCESS_SPILL_OUTSIDE_RANGE
       else MATCH_MP_TAC LAB_ACCESS_OUTSIDE_RANGE) THEN
      CONV_TAC NUM_REDUCE_CONV THEN ASM_ARITH_TAC) in
    TRANS normalized (EQF_INTRO negative)
  with Failure detail ->
    failwith detail)
  else failwith "Not a concrete invalid access range";;
let lab_counterexample_finish asl =
  lab_finish asl THEN
  REWRITE_TAC[memaccess_inbounds_def;DIMINDEX_64;ALL;EX;FST;SND] THEN
  CONV_TAC(TOP_DEPTH_CONV
    (CHANGED_CONV WORD_REDUCE_CONV ORELSEC
     CHANGED_CONV NUM_REDUCE_CONV ORELSEC lab_invalid_range_conv (map snd asl))) THEN
  REWRITE_TAC[] THEN lab_retain_goal "memory-counterexample-final";;
let rec lab_negate_memory_bound tm =
  let head,args = strip_comb tm in
  if is_const head && fst(dest_const head) = "memaccess_inbounds" && length args = 3
  then mk_neg tm
  else if is_abs tm then
    let v,b = dest_abs tm in mk_abs(v,lab_negate_memory_bound b)
  else if is_comb tm then
    let f,x = dest_comb tm in mk_comb(lab_negate_memory_bound f,lab_negate_memory_bound x)
  else tm;;

let lab_counterexample_statement =
  let variables,body = strip_forall lab_generic_statement in
  let replacements =
   [`word 4194304:int64`,`stackpointer:int64`;
    `word 20480:int64`,`returnaddress:int64`;
    `word 8192:int64`,`inputpointer:int64`;
    `word 12288:int64`,`outputpointer:int64`] in
  let pre,machine = dest_imp(vsubst replacements body) in
  let pre = if lab_counterexample_write then mk_conj
   (`nonoverlapping (word @@ACCESS_ADDRESS@@:int64,@@ACCESS_BYTES@@) (word pc,@@SIZE@@) /\
     nonoverlapping (word 12288:int64,16) (word pc,@@SIZE@@)`,pre)
   else pre in
  let pre = mk_conj(`8388608 <= pc /\ pc + @@SIZE@@ <= 2 EXP 64`,pre) in
  let operator,args = strip_comb machine in
  let step = el 0 args and initial = el 1 args in
  let final = lab_negate_memory_bound (el 2 args) and frame = el 3 args in
  list_mk_forall(filter (fun v -> not(mem v (map snd replacements))) variables,
    mk_imp(pre,list_mk_comb(operator,[step;initial;final;
      if lab_counterexample_write then subst [`16:num`,`8:num`] frame else frame])));;
let LAB_MEMORY_BOUND_COUNTEREXAMPLE_GENERAL = prove
 (lab_counterexample_statement,
  REPEAT GEN_TAC THEN STRIP_TAC THEN
  REWRITE_TAC[C_ARGUMENTS;C_RETURN;MAYCHANGE_REGS_AND_FLAGS_PERMITTED_BY_ABI;
    MODIFIABLE_GPRS;MODIFIABLE_SIMD_REGS;MODIFIABLE_UPPER_SIMD_REGS] THEN
  REWRITE_TAC(!simulation_precanon_thms) THEN ENSURES_INIT_TAC "s0" THEN
  lab_run_to 4096 1 `word 20480:int64` lab_counterexample_finish);;
let LAB_MEMORY_BOUND_COUNTEREXAMPLE_CONDITIONAL =
  SPEC `@@ADDRESS@@:num` LAB_MEMORY_BOUND_COUNTEREXAMPLE_GENERAL;;
let lab_counterexample_exact_statement =
  let pc,body = dest_forall lab_counterexample_statement in
  vsubst [`@@ADDRESS@@:num`,pc] body;;
let lab_counterexample_variables,lab_counterexample_body =
  strip_forall lab_counterexample_exact_statement;;
let LAB_COUNTEREXAMPLE_CALL_CONDITIONS = prove
 (fst(dest_imp lab_counterexample_body),
  REWRITE_TAC[ALIGNED_WORD;nonoverlapping;DIMINDEX_64;DIVIDES_MOD] THEN
  CONV_TAC(TOP_DEPTH_CONV(CHANGED_CONV WORD_REDUCE_CONV ORELSEC
                        CHANGED_CONV NUM_REDUCE_CONV)) THEN
  REWRITE_TAC[] THEN REPEAT CONJ_TAC THEN
  MATCH_MP_TAC NONOVERLAPPING_MODULO_SIMPLE THEN
  CONV_TAC NUM_REDUCE_CONV);;
let LAB_MEMORY_BOUND_COUNTEREXAMPLE =
  GENL lab_counterexample_variables
   (MP (SPECL lab_counterexample_variables
      LAB_MEMORY_BOUND_COUNTEREXAMPLE_CONDITIONAL)
     LAB_COUNTEREXAMPLE_CALL_CONDITIONS);;
let lab_counterexample_unconditional_statement =
  list_mk_forall(lab_counterexample_variables,snd(dest_imp lab_counterexample_body));;
let _ =
  if hyp LAB_MEMORY_BOUND_COUNTEREXAMPLE <> []
  then failwith "Unexpected memory counterexample hypothesis"
  else if not(aconv (concl LAB_MEMORY_BOUND_COUNTEREXAMPLE)
    lab_counterexample_unconditional_statement) then failwith "Changed memory counterexample claim"
  else if not(lab_same_axioms()) then failwith "Unexpected kernel axiom"
  else (print_thm LAB_MEMORY_BOUND_COUNTEREXAMPLE;
    Printf.printf "\nCOMPILER_LAB_MEMORY_BOUND_REJECT:%s\n%!"
      lab_counterexample_role);;
(*
```
*)
