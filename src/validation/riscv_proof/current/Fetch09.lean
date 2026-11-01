import FetchProof
import Step09
namespace CompilerLabCurrent
open LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem
set_option maxRecDepth 1000000
set_option maxHeartbeats 128000000
theorem fetch09 (s : MState) (x y ra sp : BitVec 64)
    (hRa : ra &&& 3#64 = 0#64) :
    FetchRun (try_step 9 false) ((step08 s x y ra sp hRa).val) false (step09 s x y ra sp hRa).val := by
  fetch_from_step (step09 s x y ra sp hRa)
#print axioms fetch09
end CompilerLabCurrent
