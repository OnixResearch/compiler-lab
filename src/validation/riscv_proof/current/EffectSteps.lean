import EffectHead
import InitialState
import ReturnLaws
open Lean Meta Elab Tactic
open CompilerLabCurrent
def compilerLabReduceClosedValues (input : Expr) : MetaM Expr :=
  Meta.transform input (pre := fun e => do
    if (← isProof e) || (← isType e) then return .done e
    if e.hasFVar || e.hasMVar then return .continue
    let type ← whnf (← inferType e)
    if type.getAppFn.isConstOf ``BitVec then
      let normal ← withTransparency .all (reduce e)
      let value ← mkAppM ``BitVec.toNat #[normal]
      let value ← withTransparency .all (whnf value)
      let width ← withTransparency .all (whnf type.getAppArgs[0]!)
      if let some value := value.rawNatLit? then
        if let some width := width.rawNatLit? then
          return .done (mkApp2 (mkConst ``BitVec.ofNat) (mkNatLit width) (mkNatLit value))
      return .continue
    if type.isConstOf ``Nat || type.isConstOf ``Int || type.isConstOf ``Bool then
      return .done (← withTransparency .all (reduce e))
    return .continue) (skipConstInApp := true)
elab "normalize_closed_equality" : tactic => do
  let goal ← getMainGoal
  let target ← whnf (← goal.getType)
  let some (_, lhs, rhs) := target.eq? | throwError "expected equality, got {target}"
  let lhs ← compilerLabReduceClosedValues lhs
  let rhs ← compilerLabReduceClosedValues rhs
  let goal ← withTransparency .all (goal.change (← mkEq lhs rhs))
  setGoals [goal]
elab "normalize_riscv_return" : tactic => do
  evalTactic (← `(tactic| simp only [*, CompilerLabCurrent.return_unchanged,
    CompilerLabCurrent.aligned_bit0, CompilerLabCurrent.aligned_bit1,
    CompilerLabCurrent.return_zero_extension,
    CompilerLabCurrent.jump_to_aligned,
    LeanRV64DExecutable.Functions.regval_from_reg,
    LeanRV64DExecutable.Functions.sign_extend, Sail.BitVec.signExtend,
    BitVec.add_zero, bind, pure, Sail.ArchSem.FreeM.bind,
    CompilerLabCurrent.early_lift_pure_core,
    CompilerLabCurrent.early_run_pure_core,
    CompilerLabCurrent.early_run_lift_bind_core]))
def compilerLabNextEffect : TacticM Bool := do
  let goal ← getMainGoal
  let target ← whnf (← goal.getType)
  let some (_, lhs, rhs) := target.eq? | throwError "expected equality, got {target}"
  let args := lhs.getAppArgs
  let mindex := args.size - 2
  let s ← match args.back!.consumeMData with
    | .proj ``Subtype 0 _ => withTransparency .all (whnf args.back!)
    | _ =>
      if args.back!.getAppFn.isConstOf ``Subtype.val then
        withTransparency .all (whnf args.back!)
      else
        pure args.back!
  let s ← withTransparency .reducible (reduce s)
  let m ← withTransparency .all (whnf args[mindex]!)
  let lhs := mkAppN lhs.getAppFn ((args.set! mindex m).set! (args.size - 1) s)
  let goal ← withTransparency .all (goal.change (← mkEq lhs rhs))
  setGoals [goal]
  if m.getAppFn.constName? == some ``Sail.ArchSem.FreeM.pure then
    evalTactic (← `(tactic| rfl))
    return false
  unless m.getAppFn.constName? == some ``Sail.ArchSem.FreeM.impure do
    let m ← compilerLabReduceClosedValues m
    let lhs := mkAppN lhs.getAppFn ((args.set! mindex m).set! (args.size - 1) s)
    let goal ← withTransparency .all (goal.change (← mkEq lhs rhs))
    setGoals [goal]
    evalTactic (← `(tactic| normalize_riscv_return))
    return true
  let ma := m.getAppArgs
  let k := ma.back!
  let eff := ma[ma.size - 2]!
  let inst := eff.getAppArgs.back!.getAppArgs.back!
  let name := inst.getAppFn.constName?
  let ia := inst.getAppArgs
  let lemma ← if name == some ``Sail.ArchSem.InstructionEffect.regRead then do
    let r := ia[ia.size - 2]!
    let v ← mkFreshExprMVar (mkApp (mkConst ``LeanRV64DExecutable.RegisterType) r)
    let regs := mkProj ``Sail.ArchSem.SequentialState 0 s
    let value ← mkAppM ``Std.ExtDHashMap.get? #[regs, r]
    let h ← mkFreshExprSyntheticOpaqueMVar (← mkEq value (← mkAppM ``Option.some #[v]))
    setGoals [h.mvarId!]
    evalTactic (← `(tactic| simp [CompilerLabCurrent.initialState,
      Std.ExtDHashMap.get?_insert]))
    unless (← getGoals).isEmpty do
      evalTactic (← `(tactic| try rfl))
    unless (← getGoals).isEmpty do
      throwError "unconstrained register {r}: {← (← getMainGoal).getType}"
    setGoals [goal]
    let v ← instantiateMVars v
    let v ← if v.hasFVar then pure v else withTransparency .all (reduce v)
    withTransparency .all (mkAppM ``CompilerLabCurrent.run_read_head #[s,r,v,k,h])
  else if name == some ``Sail.ArchSem.InstructionEffect.regWrite then do
    let r := ia[ia.size - 3]!
    let v := ia.back!
    mkAppM ``CompilerLabCurrent.run_write_head #[s,r,v,k]
  else do
    let v ← mkFreshExprMVar (← mkAppM ``Sail.ArchSem.InstructionEffect.ret #[inst])
    let rule ← mkAppM ``CompilerLabCurrent.run_effect_head #[s,s,inst,v,k]
    let .forallE _ hType _ _ ← whnf (← inferType rule)
      | throwError "invalid primitive rule"
    let h ← mkFreshExprSyntheticOpaqueMVar hType
    setGoals [h.mvarId!]
    evalTactic (← `(tactic| simp [Sail.ArchSem.interpretInstructionEffect,
      Sail.ArchSem.readBytes, Sail.ArchSem.readByte,
      CompilerLabCurrent.initialState, CompilerLabCurrent.codeMemory,
      Std.ExtDHashMap.get?_insert, Std.ExtHashMap.getElem?_insert,
      Std.ExtHashMap.getElem_insert,
      Sail.ArchSem.Mem_request.toArchSem,
      LeanRV64DExecutable.Functions.bits_of_physaddr,
      LeanRV64DExecutable.Functions.bits_of_virtaddr,
      LeanRV64DExecutable.Functions.zero_extend,
      Sail.BitVec.addInt, Sail.BitVec.zeroExtend,
      getThe, get, bind, pure, EStateM.run, EStateM.bind,
      EStateM.get, EStateM.pure, MonadStateOf.get]))
    unless (← getGoals).isEmpty do
      evalTactic (← `(tactic| repeat first | apply And.intro | rfl))
    unless (← getGoals).isEmpty do
      throwError "unresolved primitive {inst.getAppFn}: {← (← getMainGoal).getType}"
    setGoals [goal]
    let v ← instantiateMVars v
    let v ← withTransparency .all (reduce v)
    withTransparency .all (mkAppM ``CompilerLabCurrent.run_effect_head #[s,s,inst,v,k,h])
  let some (_, _, middle) := (← inferType lemma).eq? | throwError "invalid effect rule"
  let next ← mkFreshExprSyntheticOpaqueMVar (← mkEq middle rhs)
  goal.assign (← mkAppM ``Eq.trans #[lemma,next])
  setGoals [next.mvarId!]
  return true
elab "effect_steps " count:num : tactic => do
  for _ in [:count.getNat] do
    unless ← compilerLabNextEffect do return
  throwError "effect bound exhausted"
