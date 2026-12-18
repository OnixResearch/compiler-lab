import Step12
namespace CompilerLabCurrent
open LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem
set_option maxRecDepth 1000000
set_option maxHeartbeats 128000000
noncomputable def artifactRun : SailM Unit := do
  let _ ← try_step 0 false
  let _ ← try_step 1 false
  let _ ← try_step 2 false
  let _ ← try_step 3 false
  let _ ← try_step 4 false
  let _ ← try_step 5 false
  let _ ← try_step 6 false
  let _ ← try_step 7 false
  let _ ← try_step 8 false
  let _ ← try_step 9 false
  let _ ← try_step 10 false
  let _ ← try_step 11 false
  let _ ← try_step 12 false
  pure ()
def scalarSpec (x y : BitVec 64) : BitVec 64 :=
  let v0 := x
  let v1 := v0 + (y ^^^ 0#64)
  v1 ^^^ BitVec.rotateLeft y 17

def preserved (a b : MState) : Prop :=
  b.regs.get? Register.x2 = a.regs.get? Register.x2 ∧
  b.regs.get? Register.x3 = a.regs.get? Register.x3 ∧
  b.regs.get? Register.x4 = a.regs.get? Register.x4 ∧
  b.regs.get? Register.x8 = a.regs.get? Register.x8 ∧
  b.regs.get? Register.x9 = a.regs.get? Register.x9 ∧
  b.regs.get? Register.x18 = a.regs.get? Register.x18 ∧
  b.regs.get? Register.x19 = a.regs.get? Register.x19 ∧
  b.regs.get? Register.x20 = a.regs.get? Register.x20 ∧
  b.regs.get? Register.x21 = a.regs.get? Register.x21 ∧
  b.regs.get? Register.x22 = a.regs.get? Register.x22 ∧
  b.regs.get? Register.x23 = a.regs.get? Register.x23 ∧
  b.regs.get? Register.x24 = a.regs.get? Register.x24 ∧
  b.regs.get? Register.x25 = a.regs.get? Register.x25 ∧
  b.regs.get? Register.x26 = a.regs.get? Register.x26 ∧
  b.regs.get? Register.x27 = a.regs.get? Register.x27 ∧
  b.regs.get? Register.f8 = a.regs.get? Register.f8 ∧
  b.regs.get? Register.f9 = a.regs.get? Register.f9 ∧
  b.regs.get? Register.f18 = a.regs.get? Register.f18 ∧
  b.regs.get? Register.f19 = a.regs.get? Register.f19 ∧
  b.regs.get? Register.f20 = a.regs.get? Register.f20 ∧
  b.regs.get? Register.f21 = a.regs.get? Register.f21 ∧
  b.regs.get? Register.f22 = a.regs.get? Register.f22 ∧
  b.regs.get? Register.f23 = a.regs.get? Register.f23 ∧
  b.regs.get? Register.f24 = a.regs.get? Register.f24 ∧
  b.regs.get? Register.f25 = a.regs.get? Register.f25 ∧
  b.regs.get? Register.f26 = a.regs.get? Register.f26 ∧
  b.regs.get? Register.f27 = a.regs.get? Register.f27 ∧
  b.regs.get? Register.fcsr = a.regs.get? Register.fcsr ∧
  b.regs.get? Register.vstart = a.regs.get? Register.vstart
theorem artifact_execution (s : MState) (x y ra sp : BitVec 64)
    (hRa : ra &&& 3#64 = 0#64) :
    run artifactRun (initialState s x y ra sp) = .ok () (step12 s x y ra sp hRa).val := by
  simp only [artifactRun, run_bind, run_pure,
    (step00 s x y ra sp hRa).property,
    (step01 s x y ra sp hRa).property,
    (step02 s x y ra sp hRa).property,
    (step03 s x y ra sp hRa).property,
    (step04 s x y ra sp hRa).property,
    (step05 s x y ra sp hRa).property,
    (step06 s x y ra sp hRa).property,
    (step07 s x y ra sp hRa).property,
    (step08 s x y ra sp hRa).property,
    (step09 s x y ra sp hRa).property,
    (step10 s x y ra sp hRa).property,
    (step11 s x y ra sp hRa).property,
    (step12 s x y ra sp hRa).property]
theorem artifact_state (s : MState) (x y ra sp : BitVec 64)
    (hRa : ra &&& 3#64 = 0#64) :
    let out := (step12 s x y ra sp hRa).val
    out.regs.get? Register.x10 = some (scalarSpec x y) ∧
    out.regs.get? Register.PC = some ra ∧
    out.mem = (initialState s x y ra sp).mem ∧
    out.tags = s.tags ∧ out.sailOutput = s.sailOutput ∧
    preserved (initialState s x y ra sp) out := by
  simp [step12, initialState, preserved, Std.ExtDHashMap.get?_insert,
    regval_from_reg, regval_into_reg, scalarSpec, sign_extend, zero_extend,
    shift_bits_left, shift_bits_right, Sail.BitVec.extractLsb,
    Sail.BitVec.signExtend, Sail.BitVec.zeroExtend, BitVec.rotateLeft_def]
  all_goals
    normalize_closed_equality
    simp [BitVec.or_comm, BitVec.add_comm]
#print axioms artifact_execution
#print axioms artifact_state
end CompilerLabCurrent
