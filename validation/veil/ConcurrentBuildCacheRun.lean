module

public import Veil

/-!
# Concurrent BuildCache model in Veil

This module hand-translates the Stateright concurrent cache model.
Each Veil action matches one Stateright `Action` variant.
The actor and key types carry the Stateright `Config` bounds.
The unsealed control stays a theory value.
Uppercase variables inside `after_init` and inside whole-state updates are
universally quantified.
-/

veil module ConcurrentBuildCacheRun

type actor
type key

/- The operation that an actor chose for its bounded round. -/
enum operation = {publish, copy, evict}

/- The per-actor phase, which advances through one bounded round. -/
enum actor_phase =
  { choose, key_phase, global_phase, start, installed, sealed_phase, renamed,
    binary, mapping, release, recover_key, recover_global, recover, done }

function actorPhase : actor -> actor_phase
function actorKey : actor -> key
function actorOperation : actor -> operation
relation actorInterrupted : actor -> Bool
relation actorTemporary : actor -> Bool
relation actorSealed : actor -> Bool
function actorObserved : actor -> Nat
function actorBinary : actor -> Nat
function actorMapping : actor -> Nat

/- A key is populated exactly when its identity is not zero. -/
relation entryPopulated : key -> Bool
function entryIdentity : key -> Nat
relation entrySealed : key -> Bool

relation keyLocked : key -> Bool
relation keyLockOwnerIs : key -> actor -> Bool
relation globalLocked : Bool
relation globalOwnerIs : actor -> Bool

relation partialRead : Bool
relation interruptedCopy : Bool

immutable individual unsealedControl : Bool

/- The seed of a populated key, which must be injective for the instances. -/
immutable function populatedIdentity : key -> Nat

/- The index of an actor, which the rename rule records as an identity. -/
immutable function actorIndex : actor -> Nat

#gen_state

ghost relation allActorsDone := ∀ A, actorPhase A = done

after_init {
  actorPhase A := choose
  actorKey A := default
  actorOperation A := publish
  actorInterrupted A := false
  actorTemporary A := false
  actorSealed A := false
  actorObserved A := 0
  actorBinary A := 0
  actorMapping A := 0
  entryPopulated K := *
  entryIdentity K := if entryPopulated K then populatedIdentity K else 0
  entrySealed K := entryPopulated K
  keyLocked K := false
  keyLockOwnerIs K B := false
  globalLocked := false
  globalOwnerIs A := false
  partialRead := false
  interruptedCopy := false
}

/- One bounded round starts with a key and an operation choice. -/
action choose (a : actor) (k : key) (op : operation) {
  require actorPhase a = choose
  actorKey a := k
  actorOperation a := op
  actorPhase a := key_phase
}

/- An actor takes the per-key lock, and keeps it across an interruption. -/
action takeKeyLock (a : actor) {
  require actorPhase a = key_phase ∨ actorPhase a = recover_key
  require ¬ keyLocked (actorKey a)
  keyLocked (actorKey a) := true
  keyLockOwnerIs (actorKey a) B := B = a
  if actorPhase a = key_phase then
    actorPhase a := global_phase
  else
    actorPhase a := recover_global
}

/- Only one actor holds the global lock. -/
action takeGlobalLock (a : actor) {
  require actorPhase a = global_phase ∨ actorPhase a = recover_global
  require ¬ globalLocked
  globalLocked := true
  globalOwnerIs B := B = a
  if actorPhase a = global_phase then
    actorPhase a := start
  else
    actorPhase a := recover
}

/- A publish installs a temporary entry unless the key is populated. -/
action install (a : actor) {
  require actorPhase a = start
  require actorOperation a = publish
  if entryIdentity (actorKey a) ≠ 0 then
    actorPhase a := release
  else
    actorTemporary a := true
    actorPhase a := installed
}

action sealEntry (a : actor) {
  require actorPhase a = installed
  actorSealed a := true
  actorPhase a := sealed_phase
}

/- A rename publishes a fresh identity, sealed only after a seal. -/
action rename (a : actor) {
  require actorPhase a = sealed_phase
    ∨ (unsealedControl ∧ actorPhase a = installed)
  entryIdentity (actorKey a) := actorIndex a + 1
  entryPopulated (actorKey a) := true
  entrySealed (actorKey a) := actorSealed a
  actorTemporary a := false
  actorPhase a := renamed
}

/- A copy lookup clears abandoned installations under the global lock. -/
action lookup (a : actor) {
  require actorPhase a = start
  require actorOperation a = copy
  actorTemporary B := false
  actorObserved a := entryIdentity (actorKey a)
  if actorObserved a ≠ 0 ∧ ¬ entrySealed (actorKey a) then
    partialRead := true
  if actorObserved a = 0 then
    actorPhase a := release
  else
    actorPhase a := binary
}

action copyBinary (a : actor) {
  require actorPhase a = binary
  actorBinary a := entryIdentity (actorKey a)
  if actorBinary a ≠ actorObserved a then
    interruptedCopy := true
  actorPhase a := mapping
}

action copyMapping (a : actor) {
  require actorPhase a = mapping
  actorMapping a := entryIdentity (actorKey a)
  if actorMapping a ≠ actorObserved a then
    interruptedCopy := true
  actorPhase a := release
}

/- Eviction clears one key at the start of an evict round. -/
action evict (a : actor) (k : key) {
  require actorPhase a = start
  require actorOperation a = evict
  entryIdentity k := 0
  entryPopulated k := false
  entrySealed k := false
  actorPhase a := release
}

/- An interruption before a release clears the locks but keeps the phase path. -/
action interrupt (a : actor) {
  require actorPhase a = installed ∨ actorPhase a = sealed_phase
    ∨ actorPhase a = renamed
  require ¬ actorInterrupted a
  actorInterrupted a := true
  actorPhase a := recover_key
  globalLocked := false
  globalOwnerIs B := false
  keyLocked (actorKey a) := false
  keyLockOwnerIs (actorKey a) B := false
}

/- Recovery clears temporary flags, and the round restarts. -/
action recover (a : actor) {
  require actorPhase a = recover
  actorTemporary B := false
  actorSealed a := false
  actorPhase a := start
}

action releaseLocks (a : actor) {
  require actorPhase a = release ∨ actorPhase a = renamed
  globalLocked := false
  globalOwnerIs B := false
  keyLocked (actorKey a) := false
  keyLockOwnerIs (actorKey a) B := false
  actorPhase a := done
}

safety [NoPartialEntryReachesReader] ¬ partialRead

safety [CopiedIdentitiesAgree]
  ∀ A, actorMapping A = 0
    ∨ (actorBinary A = actorMapping A ∧ actorMapping A = actorObserved A)

safety [ProtectedCopyNotInterrupted] ¬ interruptedCopy

safety [UnsealedEntryNotPublished] ∀ K, entryIdentity K = 0 ∨ entrySealed K

/- Every bounded round finishes after at most one interruption. -/
temporal [BoundedRoundsComplete] 𝒲ℱ releaseLocks → ◇ ⌜ allActorsDone ⌝

#gen_spec

/- The default bounds are two actors and two keys. -/
#model_check interpreted { actor := Fin 2, key := Fin 2 } { unsealedControl := false, populatedIdentity := fun k => 4 + k.val, actorIndex := fun a => a.val }
#model_check interpreted { actor := Fin 2, key := Fin 3 } { unsealedControl := false, populatedIdentity := fun k => 4 + k.val, actorIndex := fun a => a.val }
#model_check interpreted { actor := Fin 3, key := Fin 2 } { unsealedControl := false, populatedIdentity := fun k => 4 + k.val, actorIndex := fun a => a.val }
#temporal_check [BoundedRoundsComplete] { actor := Fin 2, key := Fin 2 } { unsealedControl := false, populatedIdentity := fun k => 4 + k.val, actorIndex := fun a => a.val }

end ConcurrentBuildCacheRun
