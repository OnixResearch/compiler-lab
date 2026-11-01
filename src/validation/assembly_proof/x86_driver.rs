/// Reuse the common semantics, admission checks, and result audit without an ISA fork.
pub(super) fn template() -> String {
    let common = super::driver::TEMPLATE;
    let (prefix, machine) = common
        .split_once("let lab_generic_statement =")
        .expect("The common driver has a machine statement");
    let (_, suffix) = machine
        .split_once("let lab_statement =")
        .expect("The common driver has a concrete statement");
    format!("{prefix}{STATEMENT}\nlet lab_statement ={suffix}")
        .replace("arm/proofs/base.ml", "x86/proofs/base.ml")
        .replace("arm/proofs/consttime.ml", "x86/proofs/consttime.ml")
        .replace("ARM_MK_EXEC_RULE", "X86_MK_EXEC_RULE")
        .replace("ARM_SINGLE_STEP_TAC", "X86_SINGLE_STEP_TAC")
        .replace("lab_component_read \"PC\"", "lab_component_read \"RIP\"")
        .replace("let lab_normalize =", ADDRESS_NORMALIZATION)
        .replace(
            "ARITH; ADD_CLAUSES; WORD_MUL;",
            "ARITH; ADD_CLAUSES; WORD_ADD_AC; WORD_RULE `word_mul (word 1) (w:int64) = w`; WORD_MUL;",
        )
        .replace(
            "RULE_ASSUM_TAC(REWRITE_RULE lab_mask_rules) THEN",
            "RULE_ASSUM_TAC(REWRITE_RULE lab_mask_rules) THEN lab_x86_count_rewrite THEN",
        )
}

// SysV aligns RSP + 8, not RSP, at function entry. The return slot is read-only.
// The read interval includes that slot. The write interval stops below it.
const STATEMENT: &str = r#"let lab_generic_statement =
 `!pc x y stackpointer returnaddress@@EXTRA_PARAMETERS@@ e.
    aligned 16 (word_add stackpointer (word 8)) /\
    1048576 <= val stackpointer /\
    nonoverlapping (returnaddress,1) (word pc,@@SIZE@@) /\
    nonoverlapping (word pc,@@SIZE@@)
      (word_sub stackpointer (word 1048576),1048584)
    @@BUFFER_CALL_PRE@@
    ==> ensures x86
      (\s. bytes_loaded s (word pc) lab_mc /\
           read RIP s = word pc /\
           read RSP s = stackpointer /\
           read (memory :> bytes64 stackpointer) s = returnaddress /\
           C_ARGUMENTS [x;y@@BUFFER_ARGUMENTS@@] s /\ read events s = e
           @@BUFFER_STATE_PRE@@)
      (\s. read RIP s = returnaddress /\
           read RSP s = word_add stackpointer (word 8) /\
           C_RETURN s = lab_eval lab_case x y /\
           @@BUFFER_RESULT@@
           ?e2. read events s = APPEND e2 e /\
                memaccess_inbounds e2
                  [(word_sub stackpointer (word 1048576),1048584);
                   (word pc,@@SIZE@@)@@BUFFER_READ_RANGES@@]
                  [(word_sub stackpointer (word 1048576),1048576)@@BUFFER_WRITE_RANGES@@])
      (MAYCHANGE [RSP] ,, MAYCHANGE_REGS_AND_FLAGS_PERMITTED_BY_ABI ,,
       MAYCHANGE [memory :> bytes
         (word_sub stackpointer (word 1048576),1048576)]@@BUFFER_FRAME@@)`;;
"#;

// Simplify stack addresses before RET. The upstream step tactic must see the
// original return slot before it removes facts about the previous state.
const ADDRESS_NORMALIZATION: &str = r#"
let lab_x86_address_rules = map WORD_RULE
 [`word_add (word_sub (p:int64) a) b = word_add p (word_sub b a)`;
  `word_sub (word_add (p:int64) a) b = word_add p (word_sub a b)`;
  `word_add (word_add (p:int64) a) b = word_add p (word_add a b)`];;
let lab_x86_addresses = TOP_DEPTH_CONV
  (FIRST_CONV (map REWR_CONV lab_x86_address_rules) ORELSEC WORD_RED_CONV);;
let lab_x86_count_cases lab_exec =
  if not (Array.exists (function None -> false | Some th ->
    can (find_term (fun t -> is_const t && name_of t = "JUMP"))
      (concl th)) (snd lab_exec)) then ALL_TAC else
  let _,program_args = strip_comb(rhs(concl lab_case)) in
  let counts = setify(mapfilter (fun step ->
    let head,args = strip_comb step in
    if not (is_const head && name_of head = "LabLoop") then failwith "scalar"
    else 1 + dest_small_numeral(hd args))
    (dest_list(last program_args))) in
  MAP_EVERY (fun count ->
    let n = mk_small_numeral count in
    let value = mk_binop `(MOD):num->num->num` `val(y:int64)` n in
    let alternatives = map (fun k -> mk_eq(value,mk_small_numeral k))
      (0--(count - 1)) in
    STRIP_ASSUME_TAC(prove(list_mk_disj alternatives,
      MP_TAC(SPECL [`val(y:int64)`;n] MOD_LT) THEN
      CONV_TAC NUM_REDUCE_CONV THEN ARITH_TAC))) counts;;
let lab_x86_count_rewrite ((asl,w) as goal) =
  let rules = map snd (filter (fun (_,th) ->
    is_eq(concl th) && is_binary "MOD" (lhs(concl th))) asl) in
  (RULE_ASSUM_TAC(REWRITE_RULE rules) THEN
   MAP_EVERY ASSUME_TAC rules THEN ASM_REWRITE_TAC rules) goal;;
let lab_normalize =
  RULE_ASSUM_TAC(CONV_RULE lab_x86_addresses) THEN
"#;

pub(super) const STANDARD_PROOF: &str = r#"
let lab_generic_theorem = prove(lab_machine_statement,
  MAP_EVERY X_GEN_TAC [`pc:num`; `x:int64`; `y:int64`] THEN
  WORD_FORALL_OFFSET_TAC 1048576 THEN
  REPEAT GEN_TAC THEN STRIP_TAC THEN
  CONV_TAC lab_x86_addresses THEN
  RULE_ASSUM_TAC(CONV_RULE lab_x86_addresses) THEN
  REWRITE_TAC[C_ARGUMENTS; C_RETURN;
    MAYCHANGE_REGS_AND_FLAGS_PERMITTED_BY_ABI;
    MODIFIABLE_GPRS; MODIFIABLE_ZMMS; SOME_FLAGS] THEN
  lab_x86_count_cases lab_exec THEN
  MAP_EVERY (fun c ->
    ENSURES_PRESERVED_TAC ("lab_init_" ^ fst(dest_const c)) c)
    [`RBX`; `RBP`; `R12`; `R13`; `R14`; `R15`] THEN
  REWRITE_TAC(!simulation_precanon_thms) THEN
  ENSURES_INIT_TAC "s0" THEN
  lab_run @@FUEL@@ 1 THEN
  lab_retain_goal "unclosed-theorem");;
let lab_eval_generic_theorem =
  REWRITE_RULE[lab_spec_equivalence] lab_generic_theorem;;
let lab_theorem = SPEC `@@ADDRESS@@:num` lab_eval_generic_theorem;;
"#;
