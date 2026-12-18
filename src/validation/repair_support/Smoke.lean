import Vermilion.Obligations

namespace Vermilion

-- This theorem has the recorded termination context and measure.
theorem compilerLabDropLastTermination (seq : Vermilion.Seq α)
    (_h_range : 0 ≤ seq.len) (_h : seq.len ≠ 0) :
    seq.dropLast.len.toNat < seq.len.toNat := by
  first
  | omega
  | simp_all

theorem compilerLabPrefixDrop (seq : Seq α) (index : Int)

    (h_range : inUnsignedRange 64 index) (h_guard : index < seq.len) :
    seq.subrange 0 index = (seq.subrange 0 (index + 1)).dropLast := by
  vrml []

theorem compilerLabPrefixLast [Inhabited α] (seq : Seq α) (index : Int)

    (h_range : inUnsignedRange 64 index) (h_guard : index < seq.len) :
    (seq.subrange 0 (index + 1)).last = seq.index index := by
  vrml []

theorem compilerLabPushLast [Inhabited α] (before after : Seq α) (value : α)

    (update : after = before.push value) : after.last = value := by

  vrml []

theorem compilerLabPrefixExit (seq : Seq α) (index : Int)

    (h_upper : index ≤ seq.len) (h_exit : ¬index < seq.len) :
    seq.subrange 0 index = seq := by
  vrml []

theorem compilerLabSignedWiden (value : Int) (h_range : inSignedRange 64 value) :
    sclip 128 value = value := by
  vrml []

theorem compilerLabIndexWrap (index : Int) (h_range : inUnsignedRange 64 (index + 1)) :
    (index + 1) % 18446744073709551616 = index + 1 := by
  vrml []

section BranchJoin

variable {α : Type} (f : α → Int) (before after : α)

variable (sum result test value : Int)

variable (h_before : f before = sum)

variable (h_step : f after = f before + iteP (test < 0) test 0)

variable (h_value : test < 0 → value = test)

variable (h_range : test < 0 → inSignedRange 64 value)

variable (h_add : test < 0 → inSignedRange 128 (sum + sclip 128 value))

variable (h_then : test < 0 → result = sclip 128 (sum + sclip 128 value))

variable (h_else : ¬test < 0 → result = sum)

include h_before h_step h_value h_range h_add h_then h_else

theorem compilerLabSignedBranchJoin : f after = result := by
  vrml []

end BranchJoin

section GuardedUpdate

variable (before middle after : Seq Int) (index value bound : Int)

variable (indexBits elementBits : Nat)

variable (h_low : 0 ≤ index) (h_high : index < before.len)

variable (h_next : inUnsignedRange indexBits (index + 1))

variable (h_prefix : ∀ k : Int, 0 ≤ k ∧ k < index → before.index k ≤ bound)

variable (h_value : value = before.index index)

variable (h_update : value > bound → middle = before.update index bound)

variable (h_then : value > bound → after = middle)

variable (h_else : ¬value > bound → after = before)

include h_update h_then h_else

theorem compilerLabGuardedUpdateLength

    (_h_before_range : ∀ k : Int,
      0 ≤ k ∧ k < before.len → inUnsignedRange elementBits (before.index k))

    (_h_middle_range : value > bound → ∀ k : Int,
      0 ≤ k ∧ k < middle.len → inUnsignedRange elementBits (middle.index k))

    (_h_after_range : ∀ k : Int,
      0 ≤ k ∧ k < after.len → inUnsignedRange elementBits (after.index k)) :

    after.len = before.len := by
  vrml []

include h_low h_high h_next h_prefix h_value

theorem compilerLabGuardedUpdatePrefix

    (_h_before_range : ∀ k : Int,
      0 ≤ k ∧ k < before.len → inUnsignedRange elementBits (before.index k))

    (_h_middle_range : value > bound → ∀ k : Int,
      0 ≤ k ∧ k < middle.len → inUnsignedRange elementBits (middle.index k))

    (_h_after_range : ∀ k : Int,
      0 ≤ k ∧ k < after.len → inUnsignedRange elementBits (after.index k)) :

    ∀ k : Int, 0 ≤ k ∧ k < (index + 1) % (2 : Int) ^ indexBits →

      after.index k ≤ bound := by
  vrml []

end GuardedUpdate

theorem compilerLabElementRangeAfterUpdate

    (before after : Seq Int) (index value : Int) (bits : Nat)

    (h_low : 0 ≤ index) (h_high : index < before.len)

    (h_range : ∀ k : Int,
      0 ≤ k ∧ k < before.len → inUnsignedRange bits (before.index k))

    (_h_update : after = before.update index value) :

    inUnsignedRange bits (before.index index) := by
  vrml []

theorem compilerLabWrittenValueExceedsBound :
    (Seq.update ([0] : Seq Int) 0 3).index 0 > 2 := by
  norm_num [Seq.update, Seq.index]

theorem compilerLabUpdateDoesNotExtendPrefix :
    (Seq.update ([0, 3] : Seq Int) 0 2).index 1 > 2 := by
  norm_num [Seq.update, Seq.index]

theorem compilerLabThreeRegionReflection [Inhabited α]
    (before after : Seq α) (n : Int) (bits : Nat)

    (h_range : inUnsignedRange bits before.len)
    (h_upper : n ≤ before.len / 2)

    (hleft : ∀ i : Int, 0 ≤ i ∧ i < n →
      after.index i = before.index (before.len - 1 - i))

    (hmiddle : ∀ i : Int, n ≤ i ∧ i < before.len - n →
      after.index i = before.index i)

    (hright : ∀ i : Int, before.len - n ≤ i ∧ i < before.len →
      after.index i = before.index (before.len - 1 - i))

    (h_exit : ¬ n < (before.len / 2) % (2 : Int) ^ bits) :
    ∀ i : Int, 0 ≤ i ∧ i < before.len →
      after.index i = before.index (before.len - i - 1) := by
  vrml []

example : inSignedRange 0 (-1) ∧ sclip 0 (-1) ≠ -1 := by
  norm_num [inSignedRange, sclip, iteP]

example : sclip 1 (-1) = -1 ∧ sclip 1 0 = 0 := by
  norm_num [sclip, iteP]

#print axioms Vermilion.Seq.len_pos_iff_ne_zero
#print axioms compilerLabDropLastTermination
#print axioms Vermilion.Seq.dropLast_subrange_zero_succ
#print axioms Vermilion.Seq.last_subrange_zero_succ
#print axioms Vermilion.Seq.last_push
#print axioms Vermilion.sclip_of_inSignedRange
#print axioms Vermilion.inSignedRange_mono
#print axioms compilerLabPrefixDrop
#print axioms compilerLabPrefixLast
#print axioms compilerLabPushLast
#print axioms compilerLabPrefixExit
#print axioms compilerLabSignedWiden
#print axioms compilerLabIndexWrap
#print axioms compilerLabSignedBranchJoin
#print axioms compilerLabGuardedUpdateLength
#print axioms compilerLabGuardedUpdatePrefix
#print axioms compilerLabElementRangeAfterUpdate
#print axioms compilerLabWrittenValueExceedsBound
#print axioms compilerLabUpdateDoesNotExtendPrefix
#print axioms Vermilion.Seq.reflection_of_three_regions
#print axioms compilerLabThreeRegionReflection
#print axioms Vermilion.Seq.forall_index_push
#print axioms Vermilion.emod_ediv_emod_of_bounds

end Vermilion
