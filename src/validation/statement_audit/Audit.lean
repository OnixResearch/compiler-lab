import SemantEq
import SemantEq.ProofAudit.Fixture

open Lean SemantEq

namespace CompilerLab.StatementAudit

private def field (j : Json) (name : String) : IO Json :=
  match j.getObjVal? name with
  | .ok value => pure value
  | .error message => throw (IO.userError message)

private def text (j : Json) (name : String) : IO String := do
  match (← field j name).getStr? with
  | .ok value => pure value
  | .error message => throw (IO.userError message)

private def strings (xs : Array String) : Json := .arr (xs.map Json.str)

private def declaration (env : Environment) (name : Name) : IO ConstantInfo := do

  let some info := env.toKernelEnv.find? name
    | throw (IO.userError s!"Missing elaborated role: {name}")

  unless info matches .thmInfo _ do
    throw (IO.userError s!"The elaborated role is not a theorem: {name}")

  return info

private def localNames (env : Environment) : Array Name :=
  env.constants.map₂.toList.toArray.filterMap fun (name, _) =>
    if isLocalConst env name then some name else none

-- Only explicit proof rejections use the String channel. IO errors stop the audit.
private abbrev ProofCheck := ExceptT String IO

private def compile (source path : String) : IO (Except String Environment) := do

  let options := ({} : Options).setBool `Elab.async false

  let side ← compileSide source path (opts := options)

  let some state := side.cmdState?
    | throw (IO.userError s!"No elaboration environment for {path}: {side.report.errors}")

  if side.report.supersetEnv then
    throw (IO.userError s!"The imports for {path} exceed the fixed profile")

  unless side.report.ok do
    return .error s!"The controlled source did not elaborate: {side.report.errors}"

  return .ok state.env

private def compileFixed (source path : String) : IO Environment := do
  IO.ofExcept (← compile source path)

private def roleType (header proposition : String) : IO Expr := do

  let source := header ++ "\ntheorem expected : " ++ proposition ++ " := by sorry\n"

  let env ← compileFixed source "expected.lean"

  unless localNames env == #[`expected] do
    throw (IO.userError "The statement adds an unapproved declaration")

  return (← declaration env `expected).type

private def moduleClosure (env : Environment) : IO Json := do

  let searchPath ← searchPathRef.get

  let mut modules := #[]

  for name in env.allImportedModuleNames do
    let some path ← searchPath.findModuleWithExt "olean" name
      | throw (IO.userError s!"Missing imported module artifact: {name}")

    let actual ← IO.FS.realPath path

    let mut artifacts := #[]

    for extension in ["olean", "olean.server", "olean.private", "ir", "ir.sig"] do
      let artifact := actual.withExtension extension

      if ← artifact.pathExists then
        let resolved ← IO.FS.realPath artifact

        artifacts := artifacts.push (Json.mkObj [
          ("kind", .str extension),
          ("path", .str resolved.toString)])

    let entry := Json.mkObj [
      ("name", .str name.toString),
      ("path", .str actual.toString),
      ("artifacts", .arr artifacts)]

    modules := modules.push entry

  return .arr modules

private def confinePlaceholder (env : Environment) (body : Expr) : ProofCheck Unit := do

  let mut pending := body.getUsedConstants

  let mut seen : NameSet := {}

  let mut cursor := 0

  while cursor < pending.size do
    let name := pending[cursor]!

    cursor := cursor + 1

    if name == `antecedent || seen.contains name then continue

    seen := seen.insert name

    if name == ``sorryAx then
      throw "A proof dependency uses sorry outside the assumed statement"

    if let some info := env.toKernelEnv.find? name then
      pending := pending ++ info.type.getUsedConstants

      if let some value := valueOf? env name (allowOpaque := true) then
        pending := pending ++ value.getUsedConstants

private partial def checkPureSyntax : Syntax → ProofCheck Unit
  | .node _ kind arguments => do
    let name := kind.toString

    let structural := ["null", "num", "hygieneInfo", "Lean.binderIdent", "Lean.Parser.Term.binderIdent", "Lean.Parser.Term.hygieneInfo"]

    let terms := ["ident", "app", "explicit", "fun", "basicFun", "forall", "arrow", "depArrow", "typeAscription", "paren", "hygienicLParen", "hygienicRParen"]

    let bindings := ["let", "letDecl", "letIdDecl", "letIdLhs", "letId", "letIdBinder", "letConfig", "have", "haveDecl"]

    let binders := ["explicitBinder", "implicitBinder", "strictImplicitBinder", "bracketedBinder", "funBinder", "optType"]

    let values := ["tuple", "anonymousCtor", "proj", "numericProj", "fieldIdx", "type", "sort", "prop", "num", "hole", "namedArgument"]

    let names := (terms ++ bindings ++ binders ++ values).map ("Lean.Parser.Term." ++ ·)

    unless structural.contains name || names.contains name || name.startsWith "Lean.Parser.Level." do
      throw s!"The pure proof profile forbids syntax {name}"

    for argument in arguments do
      checkPureSyntax argument

  | _ => pure ()

private def validateProof (header proof : String) : ProofCheck Unit := do

  let env ← compileFixed header "profile-imports.lean"

  let .ok parsed := Parser.runParserCategory env `term proof
    | throw "The proof must be one complete pure term"

  checkPureSyntax parsed

private def auditDirection (header anteType goalType proof path direction : String) : ProofCheck Json := do

  let assumed := "\ntheorem antecedent : " ++ anteType ++ " := by sorry\n"

  let target := "theorem goal : " ++ goalType ++ " := " ++ proof ++ "\n"

  let source := header ++ assumed ++ target

  IO.FS.writeFile path source

  validateProof header proof

  let separated := String.ofList (proof.toList.map fun ch => if ch.isAlphanum || ch == '_' then ch else ' ')

  let forbidden := ["sorry", "admit", "axiom", "instance", "letI", "haveI", "def", "abbrev"]

  let commands := ["import", "theorem", "lemma", "opaque", "namespace", "section", "end", "attribute"]

  let execution := ["run_tac", "run_cmd", "run_meta", "run_elab", "elab", "elab_rules", "initialize", "unsafe"]

  let extensions := ["set_option", "macro", "syntax", "notation", "open", "variable", "native_decide"]

  for token in separated.splitOn " " do
    if (forbidden ++ commands ++ execution ++ extensions).contains token then
      throw s!"The restricted proof profile forbids {token}"

  let env ← ExceptT.mk (compile source path)

  let locals := (localNames env).qsort (fun a b => a.toString < b.toString)

  unless locals == #[`antecedent, `goal] do
    throw s!"Unapproved local declarations: {locals}"

  let ante ← declaration env `antecedent

  let goal ← declaration env `goal

  let expectedAnte ← roleType header anteType

  let expectedGoal ← roleType header goalType

  let rolesOk ← ExceptT.lift <| runMetaM env {} do
    return (← Meta.isDefEq ante.type expectedAnte) && (← Meta.isDefEq goal.type expectedGoal)

  unless rolesOk do
    throw "The elaborated role types differ from the frozen statements"

  let some body := goal.value? (allowOpaque := true)
    | throw "The goal has no checked proof"

  confinePlaceholder env body

  let axioms ← ExceptT.lift <| runMetaM env {} (collectAxioms `goal)

  for axiomName in axioms do
    unless #[``propext, ``Classical.choice, ``Quot.sound, ``sorryAx].contains axiomName do
      throw s!"Unapproved transitive axiom: {axiomName}"

  let result ← ProofAudit.auditFixture path (strict := true) (source? := some source)

  let roles := result.ante == `antecedent && result.goal == `goal && result.assumed.isEmpty

  -- An auditor error can occur before the auditor selects the roles.
  unless result.verdict == "ERROR" || roles do
    throw "The upstream roles differ from the elaborated roles"

  let identity ← ExceptT.lift <| runMetaM env {} do
    let options := ({} : Options).setBool `pp.all true

    withOptions (fun _ => options) do
      let anteText := toString (← Meta.ppExpr ante.type)

      let goalText := toString (← Meta.ppExpr goal.type)

      let proofText := toString (← Meta.ppExpr body)

      return Json.mkObj [
        ("antecedent_name", .str "antecedent"),
        ("goal_name", .str "goal"),
        ("antecedent_type", .str anteText),
        ("goal_type", .str goalText),
        ("proof_term", .str proofText),
        ("axioms", strings (axioms.map (·.toString))),
        ("local_declarations", strings (locals.map (·.toString))),
        ("roles_match", .bool rolesOk)]

  return Json.mkObj [
    ("direction", .str direction),
    ("fixture", .str source),
    ("proof", .str proof),
    ("elaborated", identity),
    ("modules", ← moduleClosure env),
    ("verdict", result.toJson)]

private def proofFromSearch (j : Json) (direction : String) : IO (Option String) := do

  let .ok directions := j.getObjVal? "directions" | return none

  let .ok result := directions.getObjVal? direction | return none

  let .ok (.bool true) := result.getObjVal? "closed" | return none

  let .ok (.bool true) := result.getObjVal? "anteUsed" | return none

  let proof ← text result "proof"

  if proof.isEmpty || (proof.splitOn "[truncated]").length > 1 then return none

  let proof := proof.replace "SemantEqRef.reference" "antecedent"

  return some (proof.replace "SemantEqCand.candidate" "antecedent")

private def execute (request : Json) (outputDirectory : String) : IO Json := do

  let header ← text request "header"

  let reference ← text request "reference"

  let candidate ← text request "candidate"

  let mode ← text request "mode"

  let id ← text request "id"

  let referenceSource := header ++ "\ntheorem reference : " ++ reference ++ " := by sorry\n"

  let candidateSource := header ++ "\ntheorem candidate : " ++ candidate ++ " := by sorry\n"

  let pair : PairInput := { id, reference := referenceSource, candidate := candidateSource }

  let _ ← roleType header reference

  let _ ← roleType header candidate

  let mut search := Json.null

  let mut proofs : Array (Option String) := #[none, none]

  if mode == "search" then
    search ← guardedPair pair

    let verdict ← text search "verdict"

    if verdict == "ExactMatch" || verdict == "DefEq" then
      proofs := #[some "antecedent", some "antecedent"]
    else
      let forward ← proofFromSearch search "ref_to_cand"

      let reverse ← proofFromSearch search "cand_to_ref"

      proofs := #[forward, reverse]

  else if mode == "proof" then
    let .ok supplied := (← field request "proofs").getArr?
      | throw (IO.userError "The supplied proofs are not an array")

    unless supplied.size == 2 do
      throw (IO.userError "The proof audit needs exactly two directions")

    for i in [0:2] do
      let .ok value := supplied[i]!.getStr?
        | throw (IO.userError "A supplied proof is not text")

      proofs := proofs.set! i (some value)

  else throw (IO.userError "Unsupported audit mode")

  let mut directions := #[]

  let mut refusals := #[]

  for i in [0:2] do
    if let some proof := proofs[i]! then
      let direction := if i == 0 then "ref_to_cand" else "cand_to_ref"

      let ante := if i == 0 then reference else candidate

      let goal := if i == 0 then candidate else reference

      let path := outputDirectory ++ "/" ++ direction ++ ".lean"

      let result ← (auditDirection header ante goal proof path direction).run

      match result with
      | .ok record => directions := directions.push record
      | .error reason =>
        refusals := refusals.push (Json.mkObj [
          ("direction", .str direction),
          ("reason", .str reason)])

  let input ← field request "input_blake3"

  let configuration ← field request "configuration"

  return Json.mkObj [

    ("schema", toJson (1 : Nat)),

    ("id", .str id),

    ("input_blake3", input),

    ("reference_source", .str referenceSource),

    ("candidate_source", .str candidateSource),

    ("configuration", configuration),

    ("search", search),

    ("directions", .arr directions),

    ("refusals", .arr refusals)]

end CompilerLab.StatementAudit

-- The fixed profile does not read SemantEq environment switches.
def main (args : List String) : IO UInt32 := do

  let [input, outputDirectory] := args
    | throw (IO.userError "The driver needs a request and an evidence directory")

  Lean.initSearchPath (← Lean.findSysroot)

  SemantEq.configRef.set {

    strict := true,

    raw := true,

    depth := 1,

    lemmaCap := 24,

    stateCap := 24,

    discoveryBudget := 64,

    armBudget := 80,

    deepLevelBudget := 1000000,

    searchHeartbeats := 100000,

    timeoutSecs := 20,

    maxEnvs := 1 }

  let contents ← IO.FS.readFile input

  let .ok request := Lean.Json.parse contents
    | throw (IO.userError "The request is not JSON")

  try
    let result ← CompilerLab.StatementAudit.execute request outputDirectory

    IO.FS.writeFile (outputDirectory ++ "/native-output.json") result.compress

    return 0

  catch error =>
    IO.eprintln s!"Statement audit error: {error}"

    return 1
