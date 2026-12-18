#!/usr/bin/env python3
"""Derive a retained WasmCert theorem from a case and its exact module bytes."""

import argparse
import json
from pathlib import Path
import re
import subprocess

PRELUDE = r'''
From Stdlib Require Import Strings.Byte String ZArith List Lia Relations.Relation_Operators.
From Wasm Require Import binary_format_parser instantiation_func interpreter_ctx.
From mathcomp Require Import ssreflect ssrbool eqtype seq.
Import ListNotations.
Open Scope list_scope.
Section ExactModule.
Context {memory : BlockUpdateMemory}.
#[local] Instance empty_functions : host_function_class.
Proof.
  refine {| host_function := Empty_set |}.
  intros impossible. destruct impossible.
Defined.
#[local] Instance closed_host : host.
Proof.
  refine {| host_state := unit; host_application := fun _ _ _ _ _ _ _ => False |}.
  - intros. contradiction.
  - intros. contradiction.
  - intros. contradiction.
Defined.
Definition no_host_apply : host_state -> store_record -> function_type ->
  host_function -> list value -> host_state * option (store_record * result).
Proof. intros hs s ft hf. destruct hf. Defined.
Lemma no_host_correct : forall hs s ft hf vs hs' res,
  no_host_apply hs s ft hf vs = (hs', res) ->
  host_application hs s ft hf vs hs' res.
Proof. intros hs s ft hf. destruct hf. Qed.
Definition v64 (x : i64) := VAL_num (VAL_int64 x).
Definition callargs x y := v_to_e_list [v64 x; v64 y] ++ [AI_invoke 0%N].
Fixpoint upstream_run (fuel : nat) (hs : host_state) (cfg : cfg_tuple_ctx) (depth : N)
  : option (list value) :=
  match fuel with
  | O => None
  | S fuel' =>
    match run_one_step_ctx no_host_correct hs cfg depth with
    | RSC_normal hs' cfg' depth' _ _ =>
      match run_step_cfg_ctx_reform cfg' with
      | Some next => upstream_run fuel' hs' next depth'
      | None => None
      end
    | RSC_value _ _ values _ => Some values
    | _ => None
    end
  end.
Lemma upstream_run_step fuel hs cfg depth :
  upstream_run (S fuel) hs cfg depth =
    match run_one_step_ctx no_host_correct hs cfg depth with
    | RSC_normal hs' cfg' depth' _ _ =>
      match run_step_cfg_ctx_reform cfg' with
      | Some next => upstream_run fuel hs' next depth'
      | None => None
      end
    | RSC_value _ _ values _ => Some values
    | _ => None
    end.
Proof. reflexivity. Qed.
Lemma reform_projection cfg next :
  valid_ccs_cfg cfg -> run_step_cfg_ctx_reform cfg = Some next ->
  ctx_to_cfg cfg = ctx_to_cfg next.
Proof.
  destruct cfg as [[[s ccs] sc] oe].
  intros Hvalid Hreform.
  assert (valid_ccs ccs) as Hv.
  { destruct ccs. contradiction. reflexivity. }
  destruct (run_step_reform_valid s sc oe Hv) as [actual [Hactual [Hprojection Hcanonical]]].
  rewrite Hreform in Hactual. inversion Hactual. subst. exact Hprojection.
Qed.
Lemma upstream_run_sound fuel : forall hs cfg depth values s f es,
  ctx_to_cfg cfg = Some (s, (f, es)) ->
  upstream_run fuel hs cfg depth = Some values ->
  exists hs' s' f',
    reduce_trans (hs, s, f, es) (hs', s', f', v_to_e_list values).
Proof.
  induction fuel as [|fuel IH].
  - intros. discriminate.
  - intros hs cfg depth values s f es Hprojection Hrun.
    cbn [upstream_run] in Hrun.
    destruct (run_one_step_ctx no_host_correct hs cfg depth)
      as [hs1 cfg1 depth1 Hreduce Hvalid|s1 f1 vs Hvalue|s1 f1 Htrap|Hinvalid|Herror].
    + destruct (run_step_cfg_ctx_reform cfg1) as [next|] eqn:Hreform.
      2: discriminate.
      pose proof (reform_projection cfg1 next Hvalid Hreform) as Hsame.
      unfold reduce_ctx in Hreduce. rewrite Hprojection in Hreduce.
      destruct (ctx_to_cfg cfg1) as [[s1 [f1 es1]]|] eqn:Hcfg1.
      2: contradiction.
      destruct (IH hs1 next depth1 values s1 f1 es1 (Logic.eq_sym Hsame) Hrun)
        as [hs2 [s2 [f2 Htail]]].
      exists hs2, s2, f2.
      eapply rt_trans with (y := (hs1, s1, f1, es1)).
      * apply rt_step. exact Hreduce.
      * exact Htail.
    + inversion Hrun. subst vs.
      rewrite Hprojection in Hvalue. inversion Hvalue. subst.
      eexists. eexists. eexists. apply rt_refl.
    + discriminate.
    + discriminate.
    + discriminate.
Qed.
Definition upstream_raw fuel s f es :=
  upstream_run fuel tt (proj1_sig (interp_cfg_of_wasm (s, (f, es)))) 0%N.
Lemma upstream_raw_sound fuel s f es values :
  upstream_raw fuel s f es = Some values ->
  exists hs' s' f', reduce_trans (tt, s, f, es) (hs', s', f', v_to_e_list values).
Proof.
  unfold upstream_raw.
  apply upstream_run_sound.
  exact (proj1 (proj2_sig (interp_cfg_of_wasm (s, (f, es))))).
Qed.
Definition initial_store : store_record := Build_store_record [] [] [] [] [] [].
Definition generated_name : name :=
  [x67; x65; x6e; x65; x72; x61; x74; x65; x64].
Definition supported_block_type bt :=
  match bt with
  | BT_valtype None | BT_valtype (Some (T_num T_i64)) => true
  | _ => false
  end.
Fixpoint supported_instruction fuel instruction :=
  match fuel with
  | O => false
  | S rest =>
    match instruction with
    | BI_const_num (VAL_int64 _) => true
    | BI_local_get index | BI_local_set index => N.leb index 4
    | BI_br index | BI_br_if index => N.leb index 64
    | BI_binop T_i64 (Binop_i operation) =>
      match operation with
      | BOI_add | BOI_sub | BOI_mul | BOI_xor | BOI_and | BOI_or
      | BOI_shl | BOI_shr _ | BOI_rotl | BOI_rem SX_U => true
      | _ => false
      end
    | BI_relop T_i64 (Relop_i operation) =>
      match operation with
      | ROI_eq | ROI_lt _ | ROI_ge SX_U => true
      | _ => false
      end
    | BI_block bt body | BI_loop bt body =>
      supported_block_type bt && forallb (supported_instruction rest) body
    | BI_if bt yes no =>
      supported_block_type bt &&
      forallb (supported_instruction rest) yes &&
      forallb (supported_instruction rest) no
    | _ => false
    end
  end.
'''


INTEGER = "Wasm_int.Int64."
FROZEN = " ".join(INTEGER + name for name in (
    "add", "sub", "mul", "xor", "and", "or", "shl", "shru", "shr", "rol",
    "modu", "eq", "lt", "ltu",
))
ARITHMETIC = " ".join(term for term in FROZEN.split() if term.rsplit(".", 1)[1] not in {"eq", "lt", "ltu"})


def word(value):
    signed = value if value < 2**63 else value - 2**64
    return f"({INTEGER}repr ({signed})%Z)"


def operation(op, left, right):
    names = {"add": "add", "sub": "sub", "mul": "mul", "xor": "xor",
             "and": "and", "or": "or", "shl": "ishl", "shr": "ishr_u",
             "signed_shr": "ishr_s", "rotate_left": "rol"}
    return f"({INTEGER}{names[op]} ({left}) ({right}))"


def switch_uses_equality_chain(step):
    """The emitter skips its branch table when the label span is 256 or more."""
    labels = [label for label, _, _ in step["cases"]]
    return not labels or max(labels) - min(labels) >= 256


def expression(case, finish=True):
    lines = ["let v0 := x in"]
    current = 0
    for step in case["steps"]:
        left = f"v{current}"
        right = (
            f"({INTEGER}xor y {word(step['immediate'])})"
            if step["kind"] != "switch"
            else None
        )
        if step["kind"] == "scalar":
            term = operation(step["op"], left, right)
            current += 1
            lines.append(f"let v{current} := {term} in")
        elif step["kind"] == "branch":
            compare = {"equal": "eq", "unsigned_less": "ltu", "signed_less": "lt"}[step["condition"]]
            pivot = f"({INTEGER}xor y {word(step['pivot'])})"
            yes = operation(step["then_op"], left, right)
            no = operation(step["else_op"], left, right)
            current += 1
            lines.append(f"let v{current} := if {INTEGER}{compare} {left} {pivot} then {yes} else {no} in")
        elif step["kind"] == "switch":
            if not switch_uses_equality_chain(step):
                raise ValueError("A switch with a short label span needs the branch table.")
            default_op, default_immediate = step["default"]
            chain = operation(
                default_op, left, f"({INTEGER}xor y {word(default_immediate)})"
            )
            for label, op, immediate in reversed(step["cases"]):
                arm = operation(op, left, f"({INTEGER}xor y {word(immediate)})")
                chain = f"if {INTEGER}eq {left} {word(label)} then {arm} else {chain}"
            current += 1
            lines.append(f"let v{current} := {chain} in")
        elif step["kind"] == "loop":
            for index in range(step["limit"]):
                rhs = f"({INTEGER}xor {right} {word(index)})"
                term = operation(step["op"], f"v{current}", rhs)
                count = f"({INTEGER}modu y {word(step['limit'] + 1)})"
                current += 1
                lines.append(
                    f"let v{current} := if {INTEGER}ltu {word(index)} {count} "
                    f"then {term} else v{current - 1} in"
                )
        else:
            raise ValueError("The case step is unsupported.")
    lines.append(f"{INTEGER}xor v{current} ({INTEGER}rol y {word(17)})" if finish else f"v{current}")
    return "\n".join(lines)


def nested_pattern(count):
    """Name every leaf of a right-nested disjunction, because `or` has two arms."""
    if count <= 1:
        return "H"
    return "[H|" + nested_pattern(count - 1) + "]"


def count_lemma(modulus):
    residue = f"({INTEGER}unsigned y mod {modulus})%Z"
    conclusions = " \\/ ".join(
        f"{INTEGER}modu y {word(modulus)} = {word(index)}"
        for index in range(modulus)
    )
    changed = " \\/ ".join(
        f"{INTEGER}repr {residue} = {word(index)}" for index in range(modulus)
    )
    branches = []
    for index in range(modulus - 1, -1, -1):
        path = ["rewrite H"] + ["right"] * index
        if index != modulus - 1:
            path.append("left")
        path.append("reflexivity")
        branches.append(
            f"  destruct (Z.eq_dec {residue} {index}) as [H|N{index}]; [{'; '.join(path)}|]."
        )
    return f"""
Lemma count_{modulus} : forall y, {conclusions}.
Proof.
  intro y. change ({changed}).
  assert (Hbound : (0 <= {residue} < {modulus})%Z).
  {{ apply Z.mod_pos_bound. lia. }}
{chr(10).join(branches)}
  exfalso. lia.
Qed.
"""


def proof_source(case, module, fuel):
    byte_terms = " :: ".join("x" + format(byte, "02x") for byte in module) + " :: nil"
    moduli = sorted({step["limit"] + 1 for step in case["steps"] if step["kind"] == "loop"})
    proof = []
    hypothesis_names = [f"Hcount{modulus}" for modulus in moduli]
    for index, step in enumerate(case["steps"]):
        before = expression({"steps": case["steps"][:index]}, finish=False)
        if step["kind"] == "branch":
            compare = {"equal": "eq", "unsigned_less": "ltu", "signed_less": "lt"}[step["condition"]]
            pivot = f"({INTEGER}xor y {word(step['pivot'])})"
            condition = f"({INTEGER}{compare} ({before}) {pivot})"
            name = f"Hbranch{index}"
            proof.append(f"all: destruct {condition} eqn:{name}.")
            hypothesis_names.append(name)
        elif step["kind"] == "switch":
            for arm, (label, _, _) in enumerate(step["cases"]):
                name = f"Hswitch{index}_{arm}"
                proof.append(
                    f"all: destruct ({INTEGER}eq ({before}) {word(label)}) eqn:{name}."
                )
                hypothesis_names.append(name)
    for modulus in moduli:
        proof.append(f"destruct (count_{modulus} y) as {nested_pattern(modulus)}.")
    rewrites = " ".join(f"try rewrite {name};" for name in hypothesis_names)
    counters = []
    for index in range(max(moduli, default=1)):
        if not moduli:
            break
        counters.append(
            f"Lemma counter_{index} : {INTEGER}add {word(index)} {word(1)} = {word(index + 1)}.\n"
            "Proof. vm_compute. reflexivity. Qed.\n"
        )
        rewrites += f" try rewrite counter_{index};"
    opaque = ARITHMETIC if moduli else FROZEN
    # Loop counts and counters use proved rewrites. Concrete remainder guards
    # must reduce before dependent interpreter proof branches expand.
    normalize = f"cbv -[{opaque} upstream_run]; {rewrites} cbv -[{opaque} upstream_run]"
    proof.append(f"all: {normalize}.")
    proof.append(f"all: repeat (rewrite upstream_run_step; {normalize}).")
    proof.append("all: reflexivity.")
    return PRELUDE + "\nDefinition module_bytes : list Byte.byte := " + byte_terms + ".\n" + r'''
Definition parsed := Eval vm_compute in run_parse_module module_bytes.
Definition instantiated := Eval vm_compute in
  match parsed with
  | Some m => interp_instantiate tt initial_store m []
  | None => (None, "")%string
  end.
Theorem feature_guard :
  match parsed with
  | Some m => forallb (fun code => forallb (supported_instruction 512) (modfunc_body code)) (mod_funcs m) = true
  | None => False
  end.
Proof. vm_compute. reflexivity. Qed.
''' + "\n".join(count_lemma(modulus) for modulus in moduli) + "\n".join(counters) + rf'''
Definition independent_spec (x y : i64) :=
{expression(case)}.
Definition execute x y :=
  match instantiated with
  | (Some (_, s, f, []), _) => upstream_raw {fuel} s f (callargs x y)
  | _ => None
  end.
Opaque {opaque}.
Theorem exact_computation : forall x y,
  execute x y = Some [v64 (independent_spec x y)].
Proof.
  intros x y.
  {chr(10).join(proof)}
Qed.
Theorem exact_module :
  exists m code s f,
    run_parse_module module_bytes = Some m /\
    mod_imports m = [] /\
    mod_types m = [Tf [T_num T_i64; T_num T_i64] [T_num T_i64]] /\
    mod_funcs m = [code] /\
    modfunc_type code = 0%N /\
    mod_exports m = [Build_module_export generated_name (MED_func 0%N)] /\
    mod_tables m = [] /\ mod_mems m = [] /\ mod_globals m = [] /\
    mod_elems m = [] /\ mod_datas m = [] /\ mod_start m = None /\
    forallb (supported_instruction 512) (modfunc_body code) = true /\
    interp_instantiate tt initial_store m [] = (Some (tt, s, f, []), "")%string /\
    forall x y, exists hs' s' f',
      reduce_trans (tt, s, f, callargs x y)
        (hs', s', f', v_to_e_list [v64 (independent_spec x y)]).
Proof.
  let decoded := eval cbv [parsed] in parsed in
  lazymatch decoded with
  | Some ?m =>
    let functions := eval cbv in (mod_funcs m) in
    lazymatch functions with
    | [?code] =>
      let instance := eval cbv [instantiated] in instantiated in
      lazymatch instance with
      | (Some (_, ?s, ?f, []), _) => exists m, code, s, f
      end
    end
  end.
  repeat apply conj.
  all: try match goal with | |- _ = _ => vm_compute; reflexivity end.
  intros x y.
  eapply upstream_raw_sound with (fuel := {fuel}).
  change (execute x y = Some [v64 (independent_spec x y)]).
  apply exact_computation.
Qed.
End ExactModule.
Print Assumptions exact_module.
'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--module", required=True, type=Path)
    parser.add_argument("--case", required=True, type=Path)
    parser.add_argument("--fuel", type=int, default=128)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--coqc", required=True, type=Path)
    parser.add_argument("--timeout-ms", type=int, default=120000)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    report = {"schema": 1, "outcome": "unverified", "statement": "Exact.exact_module"}
    try:
        if not 1 <= args.fuel <= 1000000 or not 1 <= args.timeout_ms <= 3600000:
            raise ValueError("The proof budget is unsupported.")
        source = args.out / "Exact.v"
        case = json.loads(args.case.read_text())
        source.write_text(proof_source(case, args.module.read_bytes(), args.fuel))
        result = subprocess.run(
            [str(args.coqc.resolve()), "-q", source.name], cwd=args.out,
            check=False, text=True, capture_output=True, timeout=args.timeout_ms / 1000,
        )
        (args.out / "kernel-compile.log").write_text(result.stdout + result.stderr)
        report["exit_code"] = result.returncode
        report["outcome"] = "kernel_compiled" if result.returncode == 0 else (
            "resource_stop" if result.returncode < 0 else "unproved"
        )
        report["assumptions"] = [
            name for name in re.findall(r"^([A-Za-z][A-Za-z0-9_.]*)\s*:", result.stdout, re.MULTILINE)
            if name != "Axioms"
        ]
    except subprocess.TimeoutExpired:
        report["outcome"] = "timeout"
    except (KeyError, ValueError) as error:
        report.update(outcome="unsupported", detail=str(error))
    except OSError as error:
        report.update(outcome="unavailable", detail=str(error))
    (args.out / "derive.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))
    return 0 if report["outcome"] == "kernel_compiled" else 1


if __name__ == "__main__":
    raise SystemExit(main())
