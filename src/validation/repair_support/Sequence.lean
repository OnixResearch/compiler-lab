import Vermilion.RepairInteger
import Vermilion.Vstd.SeqLib

namespace Vermilion.Seq

@[simp] theorem len_pos_iff_ne_zero (s : Seq α) : 0 < s.len ↔ s.len ≠ 0 := by
  have hnonneg := len_nonneg s
  omega

@[grind =]
theorem dropLast_subrange_zero_succ (s : Seq α) (i : Int)

    (low : 0 ≤ i) (high : i < s.len) :
    (s.subrange 0 (i + 1)).dropLast = s.subrange 0 i := by

  rw [dropLast, len_subrange s 0 (i + 1) (by omega) (by omega) (by omega)]

  simp only [Int.sub_zero]

  have hp : i + 1 - 1 = i := by omega

  rw [hp]

  simp only [subrange, Int.toNat_zero, List.drop_zero, Int.sub_zero, List.take_take]

  rw [Nat.min_eq_left (by omega)]

@[grind =]
theorem last_subrange_zero_succ [Inhabited α] (s : Seq α) (i : Int)

    (low : 0 ≤ i) (high : i < s.len) :
    (s.subrange 0 (i + 1)).last = s.index i := by

  rw [last, len_subrange s 0 (i + 1) (by omega) (by omega) (by omega)]

  simp only [Int.sub_zero]

  have hp : i + 1 - 1 = i := by omega

  rw [hp]

  simpa using index_subrange s 0 (i + 1) i (by omega) low (by omega)

attribute [grind =] subrange_all

end Vermilion.Seq
