import Lean

theorem helper : 1 = 1 := by rfl

/--
error: Tactic `rfl` failed: The left-hand side
  1 + 1
is not definitionally equal to the right-hand side
  3

x✝ : 1 = 1
⊢ 1 + 1 = 3
-/
#guard_msgs in
example : 1 + 1 = 3 := by
  have _ := helper
  rfl

def unusedAfter : Nat := 2
