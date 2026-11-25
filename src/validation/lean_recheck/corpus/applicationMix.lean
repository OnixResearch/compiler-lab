def mixSpec (x y : Nat) : Nat :=
  let z := (x + y) % 18446744073709551616
  let z := ((z ^^^ (z >>> 30)) * 13814493541630140593) % 18446744073709551616
  let z := ((z ^^^ (z >>> 27)) * 10703541377294490731) % 18446744073709551616
  z ^^^ (z >>> 31)

def mixWord (x y : UInt64) : UInt64 :=
  let z := x + y
  let z := (z ^^^ (z >>> 30)) * 13814493541630140593
  let z := (z ^^^ (z >>> 27)) * 10703541377294490731
  z ^^^ (z >>> 31)

theorem mix_matches_spec (x y : UInt64) :
    (mixWord x y).toNat = mixSpec x.toNat y.toNat := by
  simp only [mixWord, mixSpec, UInt64.toNat_add, UInt64.toNat_mul,
    UInt64.toNat_xor, UInt64.toNat_shiftRight]
  have h30 : UInt64.toNat 30 % 64 = 30 := by decide
  have h27 : UInt64.toNat 27 % 64 = 27 := by decide
  have h31 : UInt64.toNat 31 % 64 = 31 := by decide
  have hb : UInt64.toNat 13814493541630140593 = 13814493541630140593 := by decide
  have hm : UInt64.toNat 10703541377294490731 = 10703541377294490731 := by decide
  rw [h30, h27, h31, hb, hm]
