import Lean
import Export.Parse
import Init.Data.BitVec.Lemmas

open Lean Elab Command

private def frozen : Prop :=
  ∀ (x y : BitVec 64), (x ^^^ y) ^^^ y = x

private def theoremName : Name := `ScalarRewriteRules.xorCancel64

private def emit (fields : List (String × Json)) : IO Unit :=
  IO.FS.writeFile "audit.json" (Json.mkObj fields).compress

-- Keep binders and remove metadata, as in the export.
private partial def stripMetadata : Expr → Expr
  | .mdata _ e => stripMetadata e
  | .app f a => .app (stripMetadata f) (stripMetadata a)
  | .forallE n t b i => .forallE n (stripMetadata t) (stripMetadata b) i
  | e => e

private def auditHeader : IO Unit := do
  let source ← IO.FS.readFile "Candidate.lean"
  let input := Parser.mkInputContext source "Candidate.lean"
  let (header, _, messages) ← Parser.parseHeader input

  let actual := HeaderSyntax.imports header

  let expected : Array Import := #[{ module := `Init.Data.BitVec.Lemmas }]
  let env ← Lean.importModules expected {}
  let importsMatch := !messages.hasErrors && !HeaderSyntax.isModule header && actual == expected
  emit [("imports_match", toJson importsMatch), ("imports", toJson actual),
        ("closure", toJson (env.allImportedModuleNames.map toString))]

private def auditExport : CommandElabM Unit := do
  let handle ← IO.FS.Handle.mk "proof.ndjson" .read
  let exported ← Export.parseStream (.ofHandle handle)

  let some (.defnInfo reference) := (← getEnv).find? ``frozen
    | throwError "Frozen proposition is absent"
  let typeMatches := match exported.constMap[theoremName]? with
    | some (.thmInfo thm) => thm.levelParams.isEmpty && thm.type.equal (stripMetadata reference.value)
    | _ => false

  -- The exporter receives one theorem name. Its export contains that declaration and its dependencies.
  let axioms := exported.constOrder.filterMap fun n =>
    match exported.constMap[n]? with
    | some (.axiomInfo _) => some n.toString
    | _ => none

  emit [("exact_type", toJson typeMatches), ("axioms", toJson (axioms.qsort (· < ·))),
        ("declarations", toJson exported.constMap.size)]

run_cmd do
  match ← IO.getEnv "SCALAR_RULE_AUDIT" with
  | some "header" => auditHeader
  | some "export" => auditExport
  | _ => throwError "Unknown audit stage"
