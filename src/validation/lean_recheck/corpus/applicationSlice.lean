def cap : Nat := 18446744073709551615
def bound : Nat := 9223372036854775807

def boundedEnd (start len : Nat) : Nat :=
  if start + len ≥ cap + 1 then cap
  else if start + len > bound then cap - 1
  else start + len

theorem boundedEnd_fits (start len : Nat) (h : start + len ≤ bound) :
    boundedEnd start len = start + len := by
  simp only [bound] at h
  have hc : ¬ (start + len ≥ 18446744073709551615 + 1) := by omega
  have hd : ¬ (start + len > 9223372036854775807) := by omega
  simp [boundedEnd, cap, bound, hc, hd]

theorem boundedEnd_wraps (start len : Nat) (h : cap + 1 ≤ start + len) :
    boundedEnd start len = cap := by
  simp only [cap] at h
  have hc : start + len ≥ 18446744073709551615 + 1 := by omega
  simp [boundedEnd, cap, hc]

theorem boundedEnd_over (start len : Nat) (h1 : bound < start + len)
    (h2 : start + len < cap + 1) :
    boundedEnd start len = cap - 1 := by
  simp only [cap] at h2
  have hc : ¬ (start + len ≥ 18446744073709551615 + 1) := by omega
  have hd : start + len > 9223372036854775807 := by simp only [bound] at h1; omega
  simp [boundedEnd, cap, bound, hc, hd]
