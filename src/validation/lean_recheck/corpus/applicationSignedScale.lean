def twoComplement (x : Nat) : Int :=
  if x < 9223372036854775808 then (x : Int) else (x : Int) - 18446744073709551616

theorem shiftRight_fdiv (y : Int) (k : Nat) : (y >>> k) = y.fdiv (2 ^ k) := by
  have hb : (0 : Int) < 2 ^ k := by
    have h : (0 : Nat) < 2 ^ k := Nat.pow_pos (a := 2) (n := k) (by decide)
    exact Int.natCast_pos.mpr h
  have h2 : ((2 : Int) ^ k) = ((2 ^ k : Nat) : Int) := by
    rw [Int.natCast_pow]
    simp
  cases y with
  | ofNat n =>
    show Int.ofNat (n >>> k) = ((n : Int).fdiv (2 ^ k))
    rw [Int.fdiv_eq_ediv, if_pos (Or.inl (Int.le_of_lt hb))]
    rw [h2, ← Int.natCast_ediv, Nat.shiftRight_eq_div_pow, Int.ofNat_eq_natCast]
    simp
  | negSucc n =>
    show Int.negSucc (n >>> k) = (Int.negSucc n).fdiv (2 ^ k)
    rw [Int.fdiv_eq_ediv, if_pos (Or.inl (Int.le_of_lt hb))]
    rw [Int.negSucc_ediv n hb]
    have h3 : (↑n : Int).ediv ((2 ^ k : Nat) : Int) = ↑(n / 2 ^ k) :=
      Int.natCast_ediv n (2 ^ k)
    rw [h2]
    rw [h3]
    rw [Nat.shiftRight_eq_div_pow, Int.negSucc_eq]
    simp

def scaleWord (x k : Nat) : Int := twoComplement x >>> (k % 64)

theorem scaleWord_eq_fdiv (x k : Nat) :
    scaleWord x k = (twoComplement x).fdiv (2 ^ (k % 64)) := by
  unfold scaleWord
  rw [shiftRight_fdiv]
