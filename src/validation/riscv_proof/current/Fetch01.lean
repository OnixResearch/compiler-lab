import FetchProof
import Step01
namespace CompilerLabCurrent
open LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem
set_option maxRecDepth 1000000
set_option maxHeartbeats 128000000
theorem fetch01 (s : MState) (x y ra sp : BitVec 64)
    (hRa : ra &&& 3#64 = 0#64) :
    FetchRun (try_step 1 false) ((step00 s x y ra sp hRa).val) false (step01 s x y ra sp hRa).val := by
  fetch_from_step (step01 s x y ra sp hRa)
#print axioms fetch01
end CompilerLabCurrent
