import Vermilion.Prelude

namespace Vermilion

@[grind =]
theorem sclip_of_inSignedRange {bits : Nat} {x : Int}

    (hbits : 0 < bits) (hx : inSignedRange bits x) :
    sclip bits x = x := by

  have hp_nat := Nat.two_pow_pred_add_two_pow_pred hbits

  have hp : (2 : Int) ^ bits = 2 * (2 : Int) ^ (bits - 1) := by

    have hcast : (2 : Int) ^ (bits - 1) + 2 ^ (bits - 1) = 2 ^ bits := by
      exact_mod_cast hp_nat

    omega

  have hhalf : 0 < (2 : Int) ^ (bits - 1) := pow_pos (by decide) _

  simp only [inSignedRange] at hx

  push_cast at hx

  by_cases hnonneg : 0 ≤ x
  · have hmod : x % (2 ^ bits) = x := by

      apply Int.emod_eq_of_lt hnonneg
      omega

    have hsmall : ¬x ≥ (2 : Int) ^ (bits - 1) := by omega

    simp only [sclip, iteP, hmod, if_neg hsmall]

  · have hshift : (x + 2 ^ bits) % (2 ^ bits) = x + 2 ^ bits := by

      apply Int.emod_eq_of_lt
      · omega
      · omega

    have hmod : x % (2 ^ bits) = x + 2 ^ bits := by
      simpa only [Int.add_emod_right] using hshift

    have hlarge : x + 2 ^ bits ≥ (2 : Int) ^ (bits - 1) := by omega

    simp only [sclip, iteP, hmod, if_pos hlarge]

    omega

theorem inSignedRange_mono {small large : Nat} {x : Int}

    (hwidth : small ≤ large) (hx : inSignedRange small x) :
    inSignedRange large x := by

  have hp_nat := Nat.pow_le_pow_right (by decide : 0 < 2) (Nat.sub_le_sub_right hwidth 1)

  have hp : (2 : Int) ^ (small - 1) ≤ 2 ^ (large - 1) := by
    exact_mod_cast hp_nat

  simp only [inSignedRange] at hx ⊢

  push_cast at hx ⊢

  constructor
  · omega
  · omega

@[grind =]
theorem emod_ediv_emod_of_bounds (value modulus divisor : Int)

    (hvalue : 0 ≤ value ∧ value < modulus) (hdivisor : 0 < divisor) :
    ((value % modulus) / divisor) % modulus = value / divisor := by

  rw [Int.emod_eq_of_lt hvalue.1 hvalue.2]
  apply Int.emod_eq_of_lt (Int.ediv_nonneg hvalue.1 (by omega))

  have hle := Int.ediv_le_self divisor hvalue.1
  omega

end Vermilion
