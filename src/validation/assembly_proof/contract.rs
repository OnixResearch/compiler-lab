use super::{KernelControl, admission};

pub(super) fn source(
    contract: Option<&admission::Contract>,
    supplement: Option<&admission::Supplement>,
    control: KernelControl,
) -> String {
    let Some(contract) = contract else {
        return String::new();
    };
    let (precondition, predicate) = if matches!(control, KernelControl::FalseContract) {
        ("\\x y:int64. T", "\\x y r:int64. F")
    } else {
        (contract.precondition.as_str(), contract.predicate.as_str())
    };
    SOURCE
        .replace("@@PRE@@", precondition)
        .replace("@@PREDICATE@@", predicate)
        .replace("@@PROOF@@", &admission::sequence(&contract.proof))
        .replace("@@SUPPLEMENT@@", &admission::stage(supplement, "contract"))
}

pub(super) fn composition(has_contract: bool, control: KernelControl) -> String {
    if !has_contract {
        return String::new();
    }
    COMPOSITION.replace(
        "@@COMPOSE@@",
        if matches!(control, KernelControl::SkipComposition) {
            "lab_theorem"
        } else {
            "SPEC `@@ADDRESS@@:num` lab_contract_generic_theorem"
        },
    )
}

pub(super) fn audit(has_contract: bool) -> &'static str {
    if has_contract {
        r#"else if hyp lab_contract_source <> [] || hyp lab_contract_theorem <> []
  then failwith "Unexpected contract hypothesis"
  else if not (aconv (concl lab_contract_theorem) lab_contract_statement)
  then failwith "Contract composition mismatch"
  else if not (lab_same_axioms()) then failwith "Unexpected kernel axiom""#
    } else {
        ""
    }
}

const SOURCE: &str = r#"
let lab_pre = new_definition
  `lab_pre (x:int64) (y:int64) <=> (@@PRE@@) x y`;;
let lab_contract = new_definition
  `lab_contract (x:int64) (y:int64) (r:int64) <=> (@@PREDICATE@@) x y r`;;
let lab_contract_source_statement =
 `!x y:int64. lab_pre x y ==> lab_contract x y (lab_eval lab_case x y)`;;
let lab_val_bound = CONV_RULE NUM_REDUCE_CONV
  (GEN `w:int64` (REWRITE_RULE[DIMINDEX_64] (ISPEC `w:int64` VAL_BOUND)));;
let lab_contract_source =
  try prove (lab_contract_source_statement,
    REPEAT GEN_TAC THEN
    REWRITE_TAC[lab_pre;lab_contract] THEN SIMP_TAC[lab_val_bound] THEN
    REWRITE_TAC (lab_case :: lab_semantics_rules) THEN
    CONV_TAC NUM_REDUCE_CONV THEN
    SIMP_TAC[lab_val_bound] THEN
    TRY(@@PROOF@@) THEN
    lab_retain_goal "contract" THEN TRY(@@SUPPLEMENT@@) THEN
    lab_retain_goal "unclosed-contract")
  with Failure detail ->
    Printf.printf "\nCOMPILER_LAB_CONTRACT_REJECT:%s\n%!" detail;
    failwith "Contract source proof failed";;
let _ =
  if hyp lab_contract_source <> [] ||
     not (aconv (concl lab_contract_source) lab_contract_source_statement)
  then failwith "Changed contract source claim";;
"#;

const COMPOSITION: &str = r#"
let lab_replace_result tm =
  let original = `C_RETURN (s:armstate) = lab_eval lab_case (x:int64) (y:int64)`
  and replacement = `lab_contract (x:int64) (y:int64) (C_RETURN (s:armstate))` in
  let rec replace tm =
    if aconv tm original then replacement
    else if is_comb tm then let f,x = dest_comb tm in mk_comb(replace f,replace x)
    else if is_abs tm then let v,b = dest_abs tm in mk_abs(v,replace b)
    else tm in replace tm;;
let lab_contract_generic_statement =
  let variables,body = strip_forall lab_generic_statement in
  let call,execution = dest_imp body in
  list_mk_forall(variables,
    mk_imp(mk_conj(call,`lab_pre (x:int64) (y:int64)`),
      lab_replace_result execution));;
let lab_original_post =
  let _,body = strip_forall lab_generic_statement in
  let _,execution = dest_imp body in
  el 2 (snd(strip_comb execution));;
let lab_contract_generic_theorem = prove(lab_contract_generic_statement,
  REPEAT GEN_TAC THEN STRIP_TAC THEN
  MATCH_MP_TAC LAB_CONTRACT_COMPOSE THEN
  EXISTS_TAC lab_original_post THEN CONJ_TAC THENL
   [MATCH_MP_TAC lab_eval_generic_theorem THEN ASM_REWRITE_TAC[];
    REWRITE_TAC[] THEN REPEAT STRIP_TAC THEN
    ASM_REWRITE_TAC[] THEN ASM_MESON_TAC[lab_contract_source]]);;
let lab_contract_theorem = @@COMPOSE@@;;
let lab_contract_statement =
  let pc,statement = dest_forall lab_contract_generic_statement in
  vsubst [`@@ADDRESS@@:num`,pc] statement;;
let _ = print_thm lab_contract_source; print_thm lab_contract_theorem;;
"#;
