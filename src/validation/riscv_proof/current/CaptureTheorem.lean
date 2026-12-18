import ExactArtifact
namespace CompilerLabCurrent
open LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem
set_option maxRecDepth 1000000
set_option maxHeartbeats 128000000
def capturedLength : Nat := 52
def capturedInstructionCount : Nat := 13
def capturedExecutionBound : Nat := 4096
def capturedLoaded (m : Std.ExtHashMap Nat (BitVec 8)) : Prop :=
  m[2147483648]? = some 51#8 ∧
  m[2147483649]? = some 6#8 ∧
  m[2147483650]? = some 181#8 ∧
  m[2147483651]? = some 0#8 ∧
  m[2147483652]? = some 147#8 ∧
  m[2147483653]? = some 6#8 ∧
  m[2147483654]? = some 16#8 ∧
  m[2147483655]? = some 1#8 ∧
  m[2147483656]? = some 19#8 ∧
  m[2147483657]? = some 245#8 ∧
  m[2147483658]? = some 246#8 ∧
  m[2147483659]? = some 3#8 ∧
  m[2147483660]? = some 147#8 ∧
  m[2147483661]? = some 6#8 ∧
  m[2147483662]? = some 0#8 ∧
  m[2147483663]? = some 4#8 ∧
  m[2147483664]? = some 51#8 ∧
  m[2147483665]? = some 135#8 ∧
  m[2147483666]? = some 166#8 ∧
  m[2147483667]? = some 64#8 ∧
  m[2147483668]? = some 179#8 ∧
  m[2147483669]? = some 150#8 ∧
  m[2147483670]? = some 165#8 ∧
  m[2147483671]? = some 0#8 ∧
  m[2147483672]? = some 51#8 ∧
  m[2147483673]? = some 215#8 ∧
  m[2147483674]? = some 229#8 ∧
  m[2147483675]? = some 0#8 ∧
  m[2147483676]? = some 147#8 ∧
  m[2147483677]? = some 5#8 ∧
  m[2147483678]? = some 0#8 ∧
  m[2147483679]? = some 0#8 ∧
  m[2147483680]? = some 99#8 ∧
  m[2147483681]? = some 4#8 ∧
  m[2147483682]? = some 5#8 ∧
  m[2147483683]? = some 0#8 ∧
  m[2147483684]? = some 147#8 ∧
  m[2147483685]? = some 5#8 ∧
  m[2147483686]? = some 7#8 ∧
  m[2147483687]? = some 0#8 ∧
  m[2147483688]? = some 51#8 ∧
  m[2147483689]? = some 229#8 ∧
  m[2147483690]? = some 182#8 ∧
  m[2147483691]? = some 0#8 ∧
  m[2147483692]? = some 51#8 ∧
  m[2147483693]? = some 69#8 ∧
  m[2147483694]? = some 166#8 ∧
  m[2147483695]? = some 0#8 ∧
  m[2147483696]? = some 103#8 ∧
  m[2147483697]? = some 128#8 ∧
  m[2147483698]? = some 0#8 ∧
  m[2147483699]? = some 0#8
def capturedSpec (x y : BitVec 64) : BitVec 64 :=
  let v0 := x
  let v1 := (v0 + (y ^^^ 0#64))
  v1 ^^^ BitVec.rotateLeft y 17
theorem captured_length : capturedLength = 52 := by decide
theorem captured_count : capturedInstructionCount = 13 := by decide
theorem captured_bound : capturedInstructionCount ≤ capturedExecutionBound := by decide
theorem captured_specification (x y : BitVec 64) : capturedSpec x y = scalarSpec x y := by rfl
theorem captured_bytes (s : MState) (x y ra sp : BitVec 64) :
    capturedLoaded (initialState s x y ra sp).mem := by
  simp [capturedLoaded, initialState, codeMemory,
    Std.ExtHashMap.getElem?_insert, Std.ExtHashMap.getElem_insert]
theorem artifact_retired (s : MState) (x y ra sp : BitVec 64)
    (hRa : ra &&& 3#64 = 0#64) :
    (step12 s x y ra sp hRa).val.regs.get? Register.minstret = some 13#64 := by
  simp [step12, initialState, Std.ExtDHashMap.get?_insert]
  all_goals with_unfolding_all rfl

theorem captured_correct (s : MState) (x y ra sp : BitVec 64)
    (hRa : ra &&& 3#64 = 0#64) :
    capturedLength = 52 ∧ capturedInstructionCount = 13 ∧
    capturedInstructionCount ≤ capturedExecutionBound ∧
    capturedLoaded (initialState s x y ra sp).mem ∧
    ∃ out, FetchRun artifactRun (initialState s x y ra sp) () out ∧
      run artifactRun (initialState s x y ra sp) = .ok () out ∧
      out.regs.get? Register.x10 = some (capturedSpec x y) ∧
      out.regs.get? Register.PC = some ra ∧
      out.mem = (initialState s x y ra sp).mem ∧
      out.tags = s.tags ∧ out.sailOutput = s.sailOutput ∧
      preserved (initialState s x y ra sp) out ∧
      out.regs.get? Register.minstret = some 13#64 := by
  rcases artifact_state s x y ra sp hRa with ⟨hResult, hPC, hMem, hTags, hOutput, hABI⟩
  have hCaptured : (step12 s x y ra sp hRa).val.regs.get? Register.x10 = some (capturedSpec x y) := by
    simpa only [captured_specification] using hResult
  have hFetch := artifact_fetches s x y ra sp hRa
  exact ⟨captured_length, captured_count, captured_bound, captured_bytes s x y ra sp,
    _, hFetch, hFetch.sound, hCaptured, hPC, hMem, hTags, hOutput, hABI,
    artifact_retired s x y ra sp hRa⟩
#print axioms captured_correct
end CompilerLabCurrent
