def word : Nat := 4294967296

def pack (x y : Nat) : Nat := x % word * word + y % word

def high (p : Nat) : Nat := (p / word) % word

def low (p : Nat) : Nat := p % word

theorem pack_high (x y : Nat) : high (pack x y) = x % word := by
  unfold high pack
  rw [Nat.add_comm (x % word * word) (y % word)]
  rw [Nat.mul_comm (x % word) word]
  rw [Nat.add_mul_div_left (y % word) (x % word) (by unfold word; decide)]
  rw [Nat.div_eq_of_lt (Nat.mod_lt _ (by unfold word; decide))]
  rw [Nat.zero_add, Nat.mod_eq_of_lt (Nat.mod_lt _ (by unfold word; decide))]

theorem pack_low (x y : Nat) : low (pack x y) = y % word := by
  unfold low pack
  rw [Nat.add_comm (x % word * word) (y % word)]
  rw [Nat.add_mul_mod_self_right (y % word) (x % word) word]
  exact Nat.mod_eq_of_lt (Nat.mod_lt _ (by unfold word; decide))

theorem pack_bounded (x y : Nat) : pack x y < word * word := by
  unfold pack word
  have hx : x % 4294967296 < 4294967296 := Nat.mod_lt _ (by decide)
  have hy : y % 4294967296 < 4294967296 := Nat.mod_lt _ (by decide)
  omega
