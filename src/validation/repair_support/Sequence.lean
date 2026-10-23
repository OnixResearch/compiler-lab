import Vermilion.Vstd.SeqLib

namespace Vermilion.Seq

@[simp] theorem len_pos_iff_ne_zero (s : Seq α) : 0 < s.len ↔ s.len ≠ 0 := by
  have hnonneg := len_nonneg s
  omega

end Vermilion.Seq
