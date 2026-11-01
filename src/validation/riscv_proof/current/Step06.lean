import Step05
namespace CompilerLabCurrent
open LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem
set_option maxRecDepth 1000000
set_option maxHeartbeats 128000000
noncomputable def step06 (s : MState) (x y ra sp : BitVec 64)
    (hRa : ra &&& 3#64 = 0#64) :
    { out : MState // run (try_step 6 false) ((step05 s x y ra sp hRa).val) = .ok false out } := by
  refine ⟨?_, ?_⟩
  case refine_2 => effect_steps 1000
#print axioms step06
end CompilerLabCurrent
