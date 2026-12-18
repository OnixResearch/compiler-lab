import EffectSteps
namespace CompilerLabCurrent
open LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem
set_option maxRecDepth 1000000
set_option maxHeartbeats 128000000
noncomputable def step00 (s : MState) (x y ra sp : BitVec 64)
    (hRa : ra &&& 3#64 = 0#64) :
    { out : MState // run (try_step 0 false) (initialState s x y ra sp) = .ok false out } := by
  refine ⟨?_, ?_⟩
  case refine_2 => effect_steps 1000
#print axioms step00
end CompilerLabCurrent
