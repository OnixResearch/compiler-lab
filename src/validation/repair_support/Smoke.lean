import Vermilion.Obligations

open Vermilion

-- This theorem has the recorded termination context and measure.
theorem compilerLabDropLastTermination (seq : Vermilion.Seq α)
    (_h_range : 0 ≤ seq.len) (_h : seq.len ≠ 0) :
    seq.dropLast.len.toNat < seq.len.toNat := by
  first
  | omega
  | (simp_all
     all_goals omega)

#print axioms Vermilion.Seq.len_pos_iff_ne_zero
#print axioms compilerLabDropLastTermination
