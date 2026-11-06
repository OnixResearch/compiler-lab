import Export.Parse
import Lean
import Lean.Replay

open Lean

-- This adapter uses the official kernel. It is not an independent kernel.

def main (args : List String) : IO UInt32 := do
  let [inputPath] := args
    | throw <| IO.userError "Expected one export file."

  let handle ← IO.FS.Handle.mk inputPath .read
  let exported ← Export.parseStream (.ofHandle handle)

  let env ← Lean.mkEmptyEnvironment
  let constants := exported.constMap.erase `Quot.mk |>.erase `Quot.lift |>.erase `Quot.ind

  if constants.size == 0 then
    throw <| IO.userError "The export has no declarations."

  try
    discard <| Lean.Environment.replay constants env
  catch error =>
    IO.eprintln s!"COMPILER_LAB_KERNEL_REJECTED: {error}"
    return 1

  IO.println s!"COMPILER_LAB_KERNEL_ACCEPTED: {constants.size} declarations"
  return 0
