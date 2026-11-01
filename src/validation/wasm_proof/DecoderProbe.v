(* This theorem checks the upstream binary decoder only. *)
(* It does not prove a compiler-lab case. *)
(* <!-- ste-disable-next-line dictionary-not-approved-word --> *)
From Stdlib Require Import Strings.Byte.
(* <!-- ste-disable-next-line dictionary-not-approved-word --> *)
From Wasm Require Import binary_format_parser datatypes.

Definition empty_bytes : list Byte.byte :=
  x00 :: x61 :: x73 :: x6d :: x01 :: x00 :: x00 :: x00 :: nil.

Theorem decoder_prerequisite :
  exists decoded, run_parse_module empty_bytes = Some decoded.
Proof. eexists. vm_compute. reflexivity. Qed.

Print Assumptions decoder_prerequisite.
