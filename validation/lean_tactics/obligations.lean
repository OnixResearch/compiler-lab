theorem add_comm (a b : Nat) : a + b = b + a := by omega
theorem add_assoc (a b c : Nat) : a + b + c = a + (b + c) := by omega
theorem succ_lt (a : Nat) : a < a + 1 := by omega
theorem zero_add (a : Nat) : 0 + a = a := by simp
