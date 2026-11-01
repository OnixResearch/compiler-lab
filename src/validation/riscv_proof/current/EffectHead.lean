import ModelState
import Lean
open Lean Meta Elab Tactic
elab "effect_head" : tactic => do
  let goal ← getMainGoal
  let target ← goal.getType
  let some (_, lhs, rhs) := target.eq? | throwError "expected equality"
  let args := lhs.getAppArgs
  if args.size < 2 then throwError "expected a model run"
  let index := args.size - 2
  let normal ← withTransparency .all (whnf args[index]!)
  let lhs' := mkAppN lhs.getAppFn (args.set! index normal)
  let goal ← withTransparency .all (goal.change (← mkEq lhs' rhs))
  replaceMainGoal [goal]
