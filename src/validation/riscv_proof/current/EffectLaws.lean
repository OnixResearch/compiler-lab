import Sail.ArchSemSequential
namespace CompilerLabCurrent
open Sail Sail.ArchSem
variable [Arch]
theorem lift_bind
    {Eff : Type} [Effect Eff]
    {m : Type → Type} [Monad m] [LawfulMonad m]
    (interp : (eff : Eff) → m (Effect.ret eff))
    (x : FreeM Eff α) (f : α → FreeM Eff β) :
    FreeM.liftM interp (FreeM.bind x f) =
      (FreeM.liftM interp x >>= fun a => FreeM.liftM interp (f a)) := by
  induction x with
  | pure a => simp [FreeM.bind, FreeM.liftM]
  | impure eff cont ih =>
    simp only [FreeM.bind, FreeM.liftM, bind_assoc, ih]
theorem interpret_bind
    (x : PreSailM ε α) (f : α → PreSailM ε β) :
    interpretSailEffects (x >>= f) =
      (interpretSailEffects x >>= fun a => interpretSailEffects (f a)) :=
  lift_bind _ x f
end CompilerLabCurrent
