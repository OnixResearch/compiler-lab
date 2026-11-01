pub const TEMPLATE: &str = r#"
let lab_initial_axioms = axioms();;
needs "arm/proofs/base.ml";;
@@JUMP_TABLE_DECODE@@
needs "arm/proofs/consttime.ml";;
loadt (Filename.concat
  (Filename.dirname (Sys.getenv "COMPILER_LAB_CERTIFICATE")) "lab_eval.ml");;

let lab_json_string text =
  let buffer = Buffer.create (String.length text + 2) in
  Buffer.add_char buffer '"';
  String.iter (function
    | '"' -> Buffer.add_string buffer "\\\""
    | '\\' -> Buffer.add_string buffer "\\\\"
    | '\n' -> Buffer.add_string buffer "\\n"
    | '\r' -> Buffer.add_string buffer "\\r"
    | '\t' -> Buffer.add_string buffer "\\t"
    | c when Char.code c < 32 ->
        Buffer.add_string buffer (Printf.sprintf "\\u%04x" (Char.code c))
    | c -> Buffer.add_char buffer c) text;
  Buffer.add_char buffer '"'; Buffer.contents buffer;;

let lab_retain_goal stage ((asl,w) as goal) =
  Printf.printf "\nCOMPILER_LAB_REMAINING_GOAL:%s\n%!" stage;
  Printf.printf
    "COMPILER_LAB_GOAL_JSON:{\"stage\":%s,\"case\":%s,\"artifact_sha256\":\"@@ARTIFACT_HASH@@\",\"proof_identity\":\"@@IDENTITY@@\",\"checker\":{\"hol\":\"@@HOL@@\",\"model\":\"@@MODEL@@\",\"semantics_sha256\":\"@@SEMANTICS_HASH@@\",\"runtime_identity_sha256\":\"@@CHECKER_HASH@@\"},\"assumptions\":[%s],\"goal\":%s}\n%!"
    (lab_json_string stage) (lab_json_string "@@CASE@@")
    (String.concat "," (map (fun (_,th) -> lab_json_string (string_of_term (concl th))) asl))
    (lab_json_string (string_of_term w));
  PRINT_GOAL_TAC goal;;

let lab_same_axioms () =
  let before = map concl lab_initial_axioms and after = map concl (axioms()) in
  length before = length after &&
  forall (fun t -> exists (aconv t) before) after;;

@@AXIOM_CONTROL@@
let _ = if not (lab_same_axioms()) then failwith "Unexpected kernel axiom";;

let lab_mc = new_definition `lab_mc:byte list = @@BYTES@@`;;
let lab_case = new_definition `lab_case:lab_program = @@CASE@@`;;
@@UNROLLED_DEFINITIONS@@
let lab_case_bounds = prove (`lab_well_formed lab_case`,
  REWRITE_TAC[lab_case;lab_well_formed;lab_step_bounds;LENGTH;ALL;PAIRWISE;FST;SND] THEN
  CONV_TAC NUM_REDUCE_CONV);;
let lab_spec = new_definition `lab_spec (x:int64) (y:int64) = @@SPEC@@`;;
let lab_recursive_spec = new_definition
  `lab_recursive_spec (x:int64) (y:int64) = @@RECURSIVE_SPEC@@`;;
let lab_case_conversion =
  let cs = Compute.bool_compset () in
  Compute.set_skip cs `COND:bool->A->A->A` (Some 1);
  num_compute_add_convs cs; int_compute_add_convs cs; word_compute_add_convs cs;
  Compute.add_thms (lab_case :: lab_semantics_rules) cs;
  Compute.CBV_CONV cs;;
let lab_sample_theorems =
  map (fun (index,input,expected) ->
    let th = lab_case_conversion input in
    let actual = rhs(concl th) in
    if not (aconv actual expected) then (
      Printf.printf "\nCOMPILER_LAB_SPEC_MISMATCH:%d:%s:expected=%s:actual=%s\n%!"
        index (string_of_term input)
        (string_of_term expected) (string_of_term actual);
      failwith "Case specification mismatch");
    if hyp th <> [] then failwith "Unexpected sample theorem hypothesis";
    Printf.printf "\nCOMPILER_LAB_SPEC_THEOREM:%d\n%!" index;
    print_thm th;
    th) @@CHECKS@@;;
let _ = Printf.printf "\nCOMPILER_LAB_SPEC_ACCEPT:@@IDENTITY@@:%d\n%!"
  (length lab_sample_theorems);;

let lab_generic_statement =
 `!pc x y stackpointer returnaddress@@EXTRA_PARAMETERS@@ e.
    aligned 16 stackpointer /\
    1048576 <= val stackpointer /\
    aligned 4 returnaddress /\
    nonoverlapping (returnaddress,4) (word pc,@@SIZE@@) /\
    nonoverlapping (word pc,@@SIZE@@)
      (word_sub stackpointer (word 1048576),1048576)
    @@BUFFER_CALL_PRE@@
    ==> ensures arm
      (\s. aligned_bytes_loaded s (word pc) lab_mc /\
           read PC s = word pc /\
           read X30 s = returnaddress /\
           read SP s = stackpointer /\
           C_ARGUMENTS [x;y@@BUFFER_ARGUMENTS@@] s /\ read events s = e
           @@BUFFER_STATE_PRE@@)
      (\s. read PC s = returnaddress /\
           C_RETURN s = lab_eval lab_case x y /\
           @@BUFFER_RESULT@@
           ?e2. read events s = APPEND e2 e /\
                memaccess_inbounds e2
                  [(word_sub stackpointer (word 1048576),1048576);
                   (word pc,@@SIZE@@)@@BUFFER_READ_RANGES@@]
                  [(word_sub stackpointer (word 1048576),1048576)@@BUFFER_WRITE_RANGES@@])
      (MAYCHANGE_REGS_AND_FLAGS_PERMITTED_BY_ABI ,,
       MAYCHANGE [memory :> bytes
         (word_sub stackpointer (word 1048576),1048576)]@@BUFFER_FRAME@@)`;;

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
    if value = `e:uarch_event list` then `[]:uarch_event list`
    else if is_binary "APPEND" value &&
      rand value = `e:uarch_event list` then lhand value
    else let a,b = dest_cons value in mk_cons a (prefix b) in
  prefix value;;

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


let lab_spec_equivalence =
  try prove (`!x y:int64. lab_spec x y = lab_eval lab_case x y`,
    REWRITE_TAC ([lab_spec;lab_case] @ lab_equivalence_rules @ lab_loop_equivalence_rules) THEN
    CONV_TAC NUM_REDUCE_CONV THEN REWRITE_TAC[] THEN
    lab_retain_goal "specification" THEN TRY(@@TACTIC_SPEC@@) THEN
    lab_retain_goal "unclosed-specification")
  with Failure detail ->
    Printf.printf "\nCOMPILER_LAB_EQUIVALENCE_REJECT:%s\n%!" detail;
    failwith "Case specification equivalence failed";;

let lab_recursive_equivalence =
  try prove (`!x y:int64. lab_recursive_spec x y = lab_eval lab_case x y`,
    REWRITE_TAC ([lab_recursive_spec;lab_case] @ lab_recursive_rules) THEN
    CONV_TAC NUM_REDUCE_CONV THEN REWRITE_TAC[] THEN
    lab_retain_goal "recursive-specification" THEN TRY(@@TACTIC_RECURSIVE@@) THEN
    lab_retain_goal "unclosed-recursive-specification")
  with Failure detail ->
    Printf.printf "\nCOMPILER_LAB_RECURSIVE_REJECT:%s\n%!" detail;
    failwith "Recursive specification equivalence failed";;


let _ =
  if hyp lab_spec_equivalence <> [] || hyp lab_recursive_equivalence <> []
  then failwith "Unexpected specification hypothesis"
  else Printf.printf "\nCOMPILER_LAB_EQUIVALENCE_ACCEPT:@@IDENTITY@@\n%!";;
let lab_exec =
  try ARM_MK_EXEC_RULE lab_mc with Failure detail ->
    prerr_endline ("LAB_UNSUPPORTED_DECODE:" ^ detail); exit 3;;

let lab_machine_statement =
  rhs(concl(REWRITE_CONV[GSYM lab_spec_equivalence] lab_generic_statement));;



let lab_signed_comparison = prove
 (`!x y:int64.
      (ival (word_sub x y) < &0 <=>
       ~(ival x - ival y = ival (word_sub x y))) <=>
      ~(ival x < ival y)`,
  REPEAT GEN_TAC THEN TRY(WORD_ARITH_TAC) THEN
  lab_retain_goal "signed-comparison-equivalence");;

@@SUPPLEMENT_LEMMAS@@
@@CONTRACT_SOURCE@@

let lab_reject_constant_result asl =
  let arguments = [`x:int64`;`y:int64`] in
  let unconstrained = forall (fun (_,th) ->
    let t = concl th in
    not(exists (fun v -> vfree_in v t) arguments) ||
    (is_eq t && is_binary "read" (lhs t))) asl in
  if unconstrained then
    let component = rand(rhs(concl(SPEC_ALL C_RETURN))) in
    let returns = filter (fun (_,th) ->
      lab_component_read (name_of component) (concl th)) asl in
    match returns with
    | [] -> ()
    | (_,th)::_ ->
      let actual = rhs(concl th) in
      if is_comb actual && is_const(rator actual) &&
         name_of(rator actual) = "word" && is_numeral(rand actual) then
        let samples = filter (fun th ->
          type_of(rhs(concl th)) = type_of actual &&
          not(aconv (rhs(concl th)) actual)) lab_sample_theorems in
        match samples with
        | [] -> ()
        | sample::_ ->
          let different = EQT_ELIM(WORD_REDUCE_CONV
            (mk_neg(mk_eq(actual,rhs(concl sample))))) in
          if hyp different <> [] then failwith "Unexpected result control hypothesis";
          print_thm sample; print_thm different;
          failwith "Concrete result mismatch";;

let lab_finish asl =
  let trace = lab_trace asl in
  let _ = lab_reject_constant_result asl in
  RULE_ASSUM_TAC(REWRITE_RULE[VAL_WORD_SUB_EQ_0; VAL_EQ; lab_signed_comparison]) THEN
  ENSURES_FINAL_STATE_TAC THEN
  ASM_SIMP_TAC([lab_spec;lab_case; LET_DEF; LET_END_DEF;
    word_jshl; word_jshr; word_jushr; DIMINDEX_64] @
    lab_mask_rules @ lab_word_rules @ lab_loop_equivalence_rules @ lab_semantics_rules) THEN
  CONV_TAC NUM_REDUCE_CONV THEN
  ASM_SIMP_TAC lab_word_rules THEN
  REPEAT CONJ_TAC THEN
  TRY(EXISTS_TAC trace) THEN
  ASM_REWRITE_TAC[APPEND] THEN
  TRY(DISCHARGE_CONCRETE_MEMACCESS_INBOUNDS_TAC) THEN
  lab_retain_goal "before-word-arithmetic" THEN
  TRY(W(fun (_,w) -> MATCH_ACCEPT_TAC (WORD_BITWISE_RULE w))) THEN
  TRY(WORD_ARITH_TAC) THEN
  TRY(ASM_ARITH_TAC) THEN
  lab_retain_goal "machine-final" THEN TRY(@@TACTIC_MACHINE@@) THEN
  lab_retain_goal "unclosed-machine-final";;

let rec lab_run_to fuel index target finish goal =
  (lab_normalize THEN lab_step_to fuel index target finish) goal
and lab_step_to fuel index target finish ((asl,w) as goal) =
  if lab_pc asl = target then finish asl goal
  else if fuel = 0 then failwith "Incomplete machine execution bound"
  else
    match try Some(find_term is_cond (lab_pc asl)) with Failure _ -> None with
    | Some conditional ->
        let condition,_ = dest_cond conditional in
        (ASM_CASES_TAC condition THEN
         POP_ASSUM(fun th -> RULE_ASSUM_TAC(REWRITE_RULE[th]) THEN ASSUME_TAC th) THEN
         ASM_REWRITE_TAC[] THEN
         lab_run_to fuel index target finish) goal
    | None ->
        (ARM_SINGLE_STEP_TAC lab_exec ("s" ^ string_of_int index) THEN
         lab_run_to (fuel - 1) (index + 1) target finish) goal;;

let lab_run fuel index =
  lab_run_to fuel index `returnaddress:int64` lab_finish;;

@@ARTIFACT_PROOF@@

@@CONTRACT_COMPOSITION@@

let _ =
  if hyp lab_theorem <> [] then failwith "Unexpected theorem hypothesis"
  else if not (aconv (concl lab_theorem) lab_statement) then
    failwith "Changed theorem claim"
  else if not (lab_same_axioms()) then failwith "Unexpected kernel axiom"
  else if hyp lab_spec_equivalence <> [] || hyp lab_recursive_equivalence <> []
  then failwith "Unexpected specification hypothesis"
  @@CONTRACT_AUDIT@@
  else (@@CONTRACT_ACCEPT@@
    Printf.printf "\nCOMPILER_LAB_KERNEL_ACCEPT:@@IDENTITY@@\n%!");;
"#;

pub const STANDARD_PROOF: &str = r#"
let lab_generic_theorem = prove(lab_machine_statement,
  REPEAT GEN_TAC THEN STRIP_TAC THEN
  REWRITE_TAC[C_ARGUMENTS; C_RETURN;
    MAYCHANGE_REGS_AND_FLAGS_PERMITTED_BY_ABI;
    MODIFIABLE_GPRS; MODIFIABLE_SIMD_REGS; MODIFIABLE_UPPER_SIMD_REGS] THEN
  REWRITE_TAC(!simulation_precanon_thms) THEN
  ENSURES_INIT_TAC "s0" THEN
  lab_run @@FUEL@@ 1 THEN
  lab_retain_goal "unclosed-theorem");;
let lab_eval_generic_theorem =
  REWRITE_RULE[lab_spec_equivalence] lab_generic_theorem;;
let lab_theorem = SPEC `@@ADDRESS@@:num` lab_eval_generic_theorem;;
"#;
