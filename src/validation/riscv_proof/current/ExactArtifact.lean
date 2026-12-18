import ArtifactTheorem
import Fetch00
import Fetch01
import Fetch02
import Fetch03
import Fetch04
import Fetch05
import Fetch06
import Fetch07
import Fetch08
import Fetch09
import Fetch10
import Fetch11
import Fetch12
namespace CompilerLabCurrent
open LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem
set_option maxRecDepth 1000000
set_option maxHeartbeats 128000000
theorem artifact_fetches (s : MState) (x y ra sp : BitVec 64)
    (hRa : ra &&& 3#64 = 0#64) :
    FetchRun artifactRun (initialState s x y ra sp) () (step12 s x y ra sp hRa).val := by
  unfold artifactRun
  apply FetchRun.bind (fetch00 s x y ra sp hRa)
  apply FetchRun.bind (fetch01 s x y ra sp hRa)
  apply FetchRun.bind (fetch02 s x y ra sp hRa)
  apply FetchRun.bind (fetch03 s x y ra sp hRa)
  apply FetchRun.bind (fetch04 s x y ra sp hRa)
  apply FetchRun.bind (fetch05 s x y ra sp hRa)
  apply FetchRun.bind (fetch06 s x y ra sp hRa)
  apply FetchRun.bind (fetch07 s x y ra sp hRa)
  apply FetchRun.bind (fetch08 s x y ra sp hRa)
  apply FetchRun.bind (fetch09 s x y ra sp hRa)
  apply FetchRun.bind (fetch10 s x y ra sp hRa)
  apply FetchRun.bind (fetch11 s x y ra sp hRa)
  apply FetchRun.bind (fetch12 s x y ra sp hRa)
  exact FetchRun.pure () _
theorem correct (s : MState) (x y ra sp : BitVec 64)
    (hRa : ra &&& 3#64 = 0#64) :
    ∃ out, FetchRun artifactRun (initialState s x y ra sp) () out ∧
      run artifactRun (initialState s x y ra sp) = .ok () out ∧
      out.regs.get? Register.x10 = some (scalarSpec x y) ∧
      out.regs.get? Register.PC = some ra ∧
      out.mem = (initialState s x y ra sp).mem ∧
      out.tags = s.tags ∧ out.sailOutput = s.sailOutput ∧
      preserved (initialState s x y ra sp) out := by
  exact ⟨_, artifact_fetches s x y ra sp hRa,
    artifact_execution s x y ra sp hRa, artifact_state s x y ra sp hRa⟩
#print axioms correct
end CompilerLabCurrent
