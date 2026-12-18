import Vermilion.RepairInteger
import Vermilion.Vstd.SeqLib

namespace Vermilion.Seq

@[simp] theorem len_pos_iff_ne_zero (s : Seq α) : 0 < s.len ↔ s.len ≠ 0 := by
  have hnonneg := len_nonneg s
  omega

@[simp, grind =]
theorem last_push [Inhabited α] (s : Seq α) (x : α) :
    (s.push x).last = x := by

  rw [last, len_push]

  have h : s.len + 1 - 1 = s.len := by omega

  rw [h]

  exact index_push_last s x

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

attribute [grind =] subrange_all subrange_push

theorem reflection_of_three_regions [Inhabited α]
    (before after : Seq α) (n : Int)

    (hleft : ∀ i : Int, 0 ≤ i ∧ i < n →
      after.index i = before.index (before.len - 1 - i))

    (hmiddle : ∀ i : Int, n ≤ i ∧ i < before.len - n →
      after.index i = before.index i)

    (hright : ∀ i : Int, before.len - n ≤ i ∧ i < before.len →
      after.index i = before.index (before.len - 1 - i))

    (hhalf : n = before.len / 2) :
    ∀ i : Int, 0 ≤ i ∧ i < before.len →
      after.index i = before.index (before.len - i - 1) := by
  intro i hi

  have hreflection : before.len - 1 - i = before.len - i - 1 := by omega

  by_cases hleftIndex : i < n
  · simpa only [hreflection] using hleft i ⟨hi.1, hleftIndex⟩

  · by_cases hrightIndex : before.len - n ≤ i
    · simpa only [hreflection] using hright i ⟨hrightIndex, hi.2⟩

    · have hcenter : i = before.len - i - 1 := by omega

      calc
        after.index i = before.index i := hmiddle i ⟨by omega, by omega⟩

        _ = before.index (before.len - i - 1) := congrArg before.index hcenter

theorem forall_index_push [Inhabited α] (s : Seq α) (x : α)
    (P : Int → α → Prop)

    (hprefix : ∀ i : Int, 0 ≤ i ∧ i < s.len → P i (s.index i))
    (final : P s.len x) :
    ∀ i : Int, 0 ≤ i ∧ i < s.len + 1 → P i ((s.push x).index i) := by

  intro i hi
  by_cases hold : i < s.len

  · simpa only [index_push_prefix s x i hi.1 hold] using hprefix i ⟨hi.1, hold⟩

  · have heq : i = s.len := by omega
    subst i

    simpa only [index_push_last] using final

end Vermilion.Seq
