import EffectSteps
import FetchRun
open Lean Meta Elab Tactic
open CompilerLabCurrent
private partial def unfoldProofHead (input : Expr) : MetaM Expr := do
  let input ← instantiateMVars input
  let input := input.consumeMData
  let .const name levels := input.getAppFn | return input
  if name == ``Eq.trans || name == ``Eq.refl || name == ``Eq.mp || name == ``Eq.mpr ||
      name == ``Eq.ndrec || name == ``Eq.rec then return input
  let info ← getConstInfo name
  if !info.hasValue then return input
  let value := info.instantiateValueLevelParams! levels
  unfoldProofHead (value.beta input.getAppArgs)

private def fetchNode (first : Expr) (goal : MVarId) : TacticM MVarId := do
  let target ← whnf (← goal.getType)
  let targetArgs := target.getAppArgs
  let a := targetArgs[targetArgs.size - 2]!
  let final := targetArgs.back!
  let type ← whnf (← inferType first)
  let some (_, lhs, middle) := type.eq? | throwError "expected primitive equation"
  let lhsArgs := lhs.getAppArgs
  let s := lhsArgs.back!
  let m := lhsArgs[lhsArgs.size - 2]!
  let ma := m.getAppArgs
  let call := ma[ma.size - 2]!
  let k := ma.back!
  let eff := call.getAppArgs.back!.getAppArgs.back!
  let s' := middle.getAppArgs.back!
  let args := first.getAppArgs
  let name := first.getAppFn.constName?
  let (v, interpretation) ← if name == some ``CompilerLabCurrent.run_read_head then do
    let v := args[args.size - 3]!
    let r := args[args.size - 4]!
    let h := args.back!
    let p ← withTransparency .all (mkAppM ``CompilerLabCurrent.interpret_read #[s,r,v,h])
    pure (v,p)
  else if name == some ``CompilerLabCurrent.run_write_head then do
    let v := args[args.size - 2]!
    let r := args[args.size - 3]!
    let p ← withTransparency .all (mkAppM ``CompilerLabCurrent.interpret_write #[s,r,v])
    pure (mkConst ``Unit.unit,p)
  else if name == some ``CompilerLabCurrent.run_effect_head then do
    pure (args[args.size - 3]!,args.back!)
  else
    throwError "unrecognized primitive equation {first.getAppFn}"
  let safety ← mkFreshExprSyntheticOpaqueMVar (← mkAppM ``CompilerLabCurrent.fetchEffect #[eff])
  setGoals [safety.mvarId!]
  evalTactic (← `(tactic| simp [CompilerLabCurrent.fetchEffect,
    Sail.ArchSem.Mem_request.toArchSem,
    LeanRV64DExecutable.Functions.bits_of_physaddr,
    LeanRV64DExecutable.Functions.bits_of_virtaddr,
    LeanRV64DExecutable.Functions.zero_extend,
    Sail.BitVec.zeroExtend, Sail.BitVec.addInt]))
  unless (← getGoals).isEmpty do
    evalTactic (← `(tactic| repeat first | apply And.intro | with_unfolding_all decide | rfl))
  unless (← getGoals).isEmpty do throwError "the actual memory effect is not bounded instruction fetch"
  let tailType ← mkAppM ``CompilerLabCurrent.FetchRun #[mkApp k v,s',a,final]
  let tail ← mkFreshExprSyntheticOpaqueMVar tailType
  let proof ← withTransparency .all (mkAppM ``CompilerLabCurrent.FetchRun.effect
    #[eff,k,s,s',final,v,a,safety,interpretation,tail])
  goal.assign proof
  setGoals [tail.mvarId!]
  return tail.mvarId!

private partial def directFetch (goal : MVarId) (remaining : Nat) : TacticM Unit := do
  if remaining == 0 then throwError "bounded fetch proof exhausted its effect budget"
  let target ← whnf (← goal.getType)
  let args := target.getAppArgs
  let m := args[args.size - 4]!
  let s := args[args.size - 3]!
  let a := args[args.size - 2]!
  let final := args.back!
  let normal ← withTransparency .all (whnf m)
  if normal.getAppFn.isConstOf ``Sail.ArchSem.FreeM.pure then
    setGoals [goal]
    evalTactic (← `(tactic| with_unfolding_all exact CompilerLabCurrent.FetchRun.pure _ _))
    return
  unless normal.getAppFn.isConstOf ``Sail.ArchSem.FreeM.impure do
    let normal ← compilerLabReduceClosedValues normal
    let type ← mkAppM ``CompilerLabCurrent.FetchRun #[normal,s,a,final]
    let goal ← withTransparency .all (goal.change type)
    setGoals [goal]
    evalTactic (← `(tactic| normalize_riscv_return))
    let next ← getMainGoal
    directFetch next (remaining - 1)
    return
  let lhs ← mkAppM ``CompilerLabCurrent.run #[m,s]
  let resultType ← whnf (← inferType lhs)
  let parameters := resultType.getAppArgs
  let rhs ← mkAppOptM ``EStateM.Result.ok
    #[some parameters[0]!, some parameters[1]!, some parameters[2]!, some a, some final]
  let equation ← mkFreshExprSyntheticOpaqueMVar (← mkEq lhs rhs)
  setGoals [equation.mvarId!]
  let _ ← compilerLabNextEffect
  let equation ← unfoldProofHead equation
  unless equation.getAppFn.isConstOf ``Eq.trans do
    throwError "expected one primitive equation"
  let ea := equation.getAppArgs
  let tail ← fetchNode ea[ea.size - 2]! goal
  directFetch tail (remaining - 1)

private partial def fetchFromEquation (equation : Expr) (goal : MVarId) : TacticM Unit := do
  let equation ← unfoldProofHead equation
  if equation.getAppFn.isConstOf ``Eq.trans then
    let args := equation.getAppArgs
    let tail ← fetchNode args[args.size - 2]! goal
    fetchFromEquation args.back! tail
  else if equation.getAppFn.isConstOf ``Eq.refl then
    setGoals [goal]
    evalTactic (← `(tactic| with_unfolding_all exact CompilerLabCurrent.FetchRun.pure _ _))
  else
    directFetch goal 1000

elab "fetch_from_step " source:term : tactic => do
  let step ← Term.elabTerm source none
  let .const name levels := step.getAppFn | throwError "expected a retained step witness"
  let info ← getConstInfo name
  let body := (info.instantiateValueLevelParams! levels).beta step.getAppArgs
  unless body.getAppFn.isConstOf ``Subtype.mk do throwError "expected the checked state witness"
  fetchFromEquation body.getAppArgs.back! (← getMainGoal)
