import Lean

/-!

Export stored expression references from checked declarations.

Keep this file without a module header so legacy imports retain theorem bodies.

These edges cover Expr.const references, not every structural kernel dependency.

A reference does not establish that a premise is necessary.

-/

namespace CompilerLab.ProofProvenance

open Lean Elab Command

private def stringsJson (values : Array String) : Json :=

  .arr (values.map Json.str)

private def namesJson (names : Array Name) : Json :=

  stringsJson ((names.map fun name => name.toString).qsort (fun a b => decide (a < b)))

private def sortedRecords (records : Array (String × Json)) : Array Json :=

  (records.qsort (fun a b => decide (a.1 < b.1))).map (·.2)

private def kindString : ConstantKind → String

  | .axiom => "axiom"

  | .defn => "definition"

  | .thm => "theorem"

  | .opaque => "opaque"

  | .quot => "quotient"

  | .induct => "inductive"

  | .ctor => "constructor"

  | .recursor => "recursor"

private def expectsBody : ConstantKind → Bool

  | .defn | .thm | .opaque => true

  | _ => false

private def manifestRoots (contents : String) : Except String (Array Name) := do

  let manifest ← Json.parse contents

  let obligations ← (← manifest.getObjVal? "obligations").getArr?

  let mut names : Array String := #[]

  for obligation in obligations do

    names := names.push (← (← obligation.getObjVal? "name").getStr?)

  let mut seen : NameHashSet := {}

  let mut roots := #[]

  for text in names.qsort (fun a b => decide (a < b)) do

    let name := text.toName

    if name == .anonymous then

      throw s!"Invalid obligation declaration name: {text}"

    if !seen.contains name then

      seen := seen.insert name

      roots := roots.push name

  return roots

private def requiredPath (key : String) : IO System.FilePath := do

  let some value ← IO.getEnv key

    | throw (IO.userError s!"Missing environment variable: {key}")

  return System.FilePath.mk value

private def definingModule (env : Environment) (name : Name) : Option Name :=

  match env.getModuleIdxFor? name with

  | some index => env.allImportedModuleNames[index]?

  | none => some env.mainModule

private def compiledPath (searchPath : SearchPath) (moduleName : Name) : IO (Option String) := do

  try

    let some path ← searchPath.findModuleWithExt "olean" moduleName

      | return none

    return some (← IO.FS.realPath path).toString

  catch _ =>

    return none

/-- Export provenance without a second proof check or a change to the environment. -/

def exportFromEnvironment : CommandElabM Unit := do

  let input ← liftIO (requiredPath "COMPILER_LAB_PROOF_INPUT")

  let output ← liftIO (requiredPath "COMPILER_LAB_PROOF_OUTPUT")

  let contents ← liftIO (IO.FS.readFile input)

  let roots ← match manifestRoots contents with

    | .ok roots => pure roots

    | .error message => throwError "Cannot read provenance obligations: {message}"

  let env := (← getEnv).setExporting false

  let checked := env.toKernelEnv

  let searchPath ← liftIO searchPathRef.get

  let mut pending := roots

  let mut seen : NameHashSet := {}

  for root in roots do

    seen := seen.insert root

  let mut rootRecords : Array (String × Json) := #[]

  for root in roots do

    let axioms ← collectAxioms root

    let name := root.toString

    rootRecords := rootRecords.push (name, Json.mkObj [

      ("name", .str name),

      ("axioms", namesJson axioms)

    ])

    -- Axiom metadata can cover structural dependencies outside the expression graph.

    -- Retain those declarations without extra expression edges.

    for axiomName in axioms do

      if !seen.contains axiomName then

        seen := seen.insert axiomName

        pending := pending.push axiomName

  let mut nodes : Array (String × Json) := #[]

  let mut modules : Array (String × Json) := #[]

  let mut moduleSeen : NameHashSet := {}

  let mut missing : Array String := #[]

  let mut cursor := 0

  while cursor < pending.size do

    let declaration := pending[cursor]!

    cursor := cursor + 1

    let name := declaration.toString

    let some info := checked.find? declaration

      | missing := missing.push s!"declaration:{name}"

        continue

    let kind := (getOriginalConstKind? env declaration).getD

      (ConstantKind.ofConstantInfo info)

    let body := info.value? (allowOpaque := true)

    let bodyExpected := expectsBody kind

    if bodyExpected && body.isNone then

      missing := missing.push s!"body:{name}"

    let typeRefs := info.type.getUsedConstants

    let bodyRefs := match body with

      | some value => value.getUsedConstants

      | none => #[]

    for dependency in typeRefs do

      if !seen.contains dependency then

        seen := seen.insert dependency

        pending := pending.push dependency

    for dependency in bodyRefs do

      if !seen.contains dependency then

        seen := seen.insert dependency

        pending := pending.push dependency

    let moduleName := definingModule env declaration

    let mut moduleJson := Json.null

    match moduleName with

      | none =>

        missing := missing.push s!"module-owner:{name}"


      | some moduleName =>

        let moduleText := moduleName.toString

        if !moduleSeen.contains moduleName then

          moduleSeen := moduleSeen.insert moduleName

          let path ← liftIO (compiledPath searchPath moduleName)

          if path.isNone then

            missing := missing.push s!"module:{moduleText}"

          modules := modules.push (moduleText, Json.mkObj [

            ("name", .str moduleText),

            ("path", match path with

              | some path => .str path

              | none => .null)

          ])

        moduleJson := Json.str moduleText

    nodes := nodes.push (name, Json.mkObj [

      ("name", .str name),

      ("kind", .str (kindString kind)),

      ("module", moduleJson),

      ("body_available", .bool body.isSome),

      ("body_expected", .bool bodyExpected),

      ("type_references", namesJson typeRefs),

      ("body_references", namesJson bodyRefs)

    ])

  let result := Json.mkObj [

    ("schema", 1),

    ("edge_kind", .str "Expr.const_reference"),

    ("roots", .arr (sortedRecords rootRecords)),

    ("nodes", .arr (sortedRecords nodes)),

    ("modules", .arr (sortedRecords modules)),

    ("missing", stringsJson (missing.qsort (fun a b => decide (a < b))))

  ]

  liftIO (IO.FS.writeFile output (result.compress ++ "\n"))

end CompilerLab.ProofProvenance
