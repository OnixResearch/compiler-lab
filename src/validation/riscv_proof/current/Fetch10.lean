import FetchProof
import Step10
namespace CompilerLabCurrent
open LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem
set_option maxRecDepth 1000000
set_option maxHeartbeats 128000000
theorem fetch10 (s : MState) (x y ra sp : BitVec 64)
    (hRa : ra &&& 3#64 = 0#64) :
    FetchRun (try_step 10 false) ((step09 s x y ra sp hRa).val) false (step10 s x y ra sp hRa).val := by
  fetch_from_step (step10 s x y ra sp hRa)
#print axioms fetch10
end CompilerLabCurrent
