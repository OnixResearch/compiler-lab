def maxWord : Nat := 18446744073709551615

def satAdd (x y : UInt64) : UInt64 :=
  if x.toNat + y.toNat > maxWord then UInt64.ofNat maxWord
  else UInt64.ofNat (x.toNat + y.toNat)

def Capped (x y : UInt64) : Prop :=
  (satAdd x y).toNat = min (x.toNat + y.toNat) maxWord

theorem satAdd_capped (x y : UInt64) : Capped x y := by
  -- Unfold the model and the bound.
  unfold Capped satAdd maxWord
  split
  · -- The cap branch returns the maximum word.
    rename_i h
    simp only [UInt64.toNat_ofNat']
    rw [Nat.mod_eq_of_lt (by omega), Nat.min_eq_right (by omega)]
  · -- The exact branch stays below the bound.
    rename_i h
    simp only [UInt64.toNat_ofNat']
    rw [Nat.mod_eq_of_lt (by omega), Nat.min_eq_left (by omega)]
