import ModelState
namespace CompilerLabCurrent
open LeanRV64DExecutable Sail Sail.ArchSem
variable {α β : Type}
@[simp] theorem early_lift_pure (a : α) :
    (liftM (pure a : SailM α) : SailME β α) = pure a := by rfl
@[simp] theorem early_run_pure (a : α) :
    SailME.run (pure a : SailME α α) = pure a := by rfl
@[simp] theorem early_run_lift_bind (m : SailM α) (f : α → SailME β β) :
    SailME.run ((liftM m : SailME β α) >>= f) =
      (m >>= fun a => SailME.run (f a)) := by
  induction m with
  | pure a => rfl
  | impure eff cont ih =>
    change FreeM.impure eff (fun v => SailME.run ((liftM (cont v)) >>= f)) =
      FreeM.impure eff (fun v => FreeM.bind (cont v) (fun a => SailME.run (f a)))
    apply congrArg (FreeM.impure eff)
    funext v
    exact ih v

@[simp] theorem early_lift_pure_core (a : α) :
    (PreSail.instMonadLiftPreSailMPreSailME.lift (FreeM.pure a) : SailME β α) =
      FreeM.pure a := by rfl
@[simp] theorem early_run_pure_core (a : α) :
    PreSail.PreSailME.run (FreeM.pure a : SailME α α) = FreeM.pure a := by rfl
@[simp] theorem early_run_lift_bind_core (m : SailM α) (f : α → SailME β β) :
    PreSail.PreSailME.run
      (FreeM.bind (PreSail.instMonadLiftPreSailMPreSailME.lift m) f) =
      FreeM.bind m (fun a => PreSail.PreSailME.run (f a)) := by
  exact early_run_lift_bind m f
end CompilerLabCurrent
