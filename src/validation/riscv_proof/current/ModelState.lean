import LeanRV64DExecutable.Step
import EffectLaws
namespace CompilerLabCurrent
open LeanRV64DExecutable Sail Sail.ArchSem
abbrev MState := SequentialState RegisterType
noncomputable section
def run (x : SailM α) (s : MState) := (interpretSailEffects x).run s
@[simp] theorem run_pure (a : α) (s : MState) :
    run (pure a) s = .ok a s := rfl
theorem run_read (s : MState) (r : Register) (v : RegisterType r)
    (h : s.regs.get? r = some v) :
    run (readReg r) s = .ok v s := by
  simp [run, readReg, PreSail.readReg, interpretSailEffects,
    FreeM.liftM, interpretInstructionEffect, h, bind, pure, EStateM.bind,
    EStateM.run, EStateM.pure, EStateM.get, getThe, get, MonadStateOf.get]
theorem run_write (s : MState) (r : Register) (v : RegisterType r) :
    run (writeReg r v) s = .ok () { s with regs := s.regs.insert r v } := by
  rfl
theorem run_bind (x : SailM α) (f : α → SailM β) (s : MState) :
    run (x >>= f) s =
      match run x s with
      | .ok a s' => run (f a) s'
      | .error e s' => .error e s' := by
  simp only [run, interpret_bind]
  simp only [EStateM.run, bind, EStateM.bind]
  cases h : interpretSailEffects x s
  all_goals simp only [h]
theorem run_read_head (s : MState) (r : Register) (v : RegisterType r)
    (k : RegisterType r → SailM α) (h : s.regs.get? r = some v) :
    run (FreeM.impure (.inl (.ok (.regRead r none))) k) s = run (k v) s := by
  simp [run, interpretSailEffects, FreeM.liftM, interpretInstructionEffect,
    getThe, get, bind, pure, EStateM.run, EStateM.bind, EStateM.get,
    EStateM.pure, MonadStateOf.get, h]

theorem run_write_head (s : MState) (r : Register) (v : RegisterType r)
    (k : Unit → SailM α) :
    run (FreeM.impure (.inl (.ok (.regWrite r none v))) k) s =
      run (k ()) { s with regs := s.regs.insert r v } := by
  rfl

theorem run_effect_head (s s' : MState) (eff : InstructionEffect)
    (v : eff.ret) (k : eff.ret → SailM α)
    (h : interpretInstructionEffect (ue := exception) eff s = .ok v s') :
    run (FreeM.impure (.inl (.ok eff)) k) s = run (k v) s' := by
  simp [run, interpretSailEffects, FreeM.liftM, bind, pure,
    EStateM.run, EStateM.bind, EStateM.pure, h]

end
end CompilerLabCurrent
