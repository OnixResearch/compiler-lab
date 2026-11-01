import ModelState
namespace CompilerLabCurrent
open LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem
variable {α β : Type}
def fetchEffect (eff : InstructionEffect) : Prop :=
  match eff with
  | .memRead req =>
    req.accessKind = access_kind.AK_Read (read_kind.Read_plain, MemoryAccessType.InstructionFetch ()) ∧
    req.numTag = 0 ∧ 2147483648 ≤ req.address.toNat ∧
    req.address.toNat + req.size ≤ 2147483700
  | .memWrite _ _ _ => False
  | .memWriteAnnounce _ => False
  | _ => True
inductive FetchRun : SailM α → MState → α → MState → Prop
  | pure (a : α) (s : MState) : FetchRun (FreeM.pure a) s a s
  | effect (eff : InstructionEffect) (k : eff.ret → SailM α)
      (s s' final : MState) (v : eff.ret) (a : α)
      (safe : fetchEffect eff)
      (step : interpretInstructionEffect (ue := exception) eff s = .ok v s')
      (next : FetchRun (k v) s' a final) :
      FetchRun (FreeM.impure (.inl (.ok eff)) k) s a final

theorem FetchRun.sound {m : SailM α} {s final : MState} {a : α}
    (h : FetchRun m s a final) : run m s = .ok a final := by
  induction h with
  | pure a s => rfl
  | effect eff k s s' final v a safe step next ih =>
    exact (run_effect_head s s' eff v k step).trans ih

theorem FetchRun.bind {m : SailM α} {s middle : MState} {a : α}
    (h : FetchRun m s a middle) :
    ∀ (f : α → SailM β) {b : β} {final : MState},
      FetchRun (f a) middle b final → FetchRun (m >>= f) s b final := by
  induction h with
  | pure a s =>
    intro f b final next
    exact next
  | effect eff k s s' middle v a safe step next ih =>
    intro f b final tail
    exact FetchRun.effect eff (fun x => k x >>= f) s s' final v b safe step (ih f tail)

theorem interpret_read (s : MState) (r : Register) (v : RegisterType r)
    (h : s.regs.get? r = some v) :
    interpretInstructionEffect (ue := exception) (.regRead r none) s = .ok v s := by
  simp [interpretInstructionEffect, getThe, get, bind, pure, EStateM.bind,
    EStateM.get, EStateM.pure, MonadStateOf.get, h]
theorem interpret_write (s : MState) (r : Register) (v : RegisterType r) :
    interpretInstructionEffect (ue := exception) (.regWrite r none v) s =
      .ok () { s with regs := s.regs.insert r v } := by rfl
end CompilerLabCurrent
