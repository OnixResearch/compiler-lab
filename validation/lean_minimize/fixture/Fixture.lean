import Lean

def unusedBefore : Nat := 1

/--
error: Tactic `rfl` failed: The left-hand side
  1 + 1
is not definitionally equal to the right-hand side
  3

⊢ 1 + 1 = 3
-/
#guard_msgs in
example : 1 + 1 = 3 := by rfl

def unusedAfter : Nat := 2
