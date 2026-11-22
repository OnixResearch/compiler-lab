---- MODULE ConcurrentBuildCache ----
EXTENDS Naturals

CONSTANTS Actor, Key, Unsealed

VARIABLES aPhase, aKey, aOp, aInt, aTmp, aSealed, aObs, aBin, aMap, ePop, eId, eSealed, kLock, kOwn, gLock, gOwn, partialRead, interruptedCopy
vars == <<aPhase, aKey, aOp, aInt, aTmp, aSealed, aObs, aBin, aMap, ePop, eId, eSealed, kLock, kOwn, gLock, gOwn, partialRead, interruptedCopy>>
Ops == {"publish","copy","evict"}

Init ==
  /\ aPhase = [a \in Actor |-> "choose"]
  /\ aKey = [a \in Actor |-> 0]
  /\ aOp = [a \in Actor |-> "publish"]
  /\ aInt = [a \in Actor |-> FALSE]
  /\ aTmp = [a \in Actor |-> FALSE]
  /\ aSealed = [a \in Actor |-> FALSE]
  /\ aObs = [a \in Actor |-> 0]
  /\ aBin = [a \in Actor |-> 0]
  /\ aMap = [a \in Actor |-> 0]
  /\ ePop \in [Key -> BOOLEAN]
  /\ eId = [k \in Key |-> IF ePop[k] THEN 4 + k ELSE 0]
  /\ eSealed = ePop
  /\ kLock = [k \in Key |-> FALSE]
  /\ kOwn = [k \in Key |-> {}]
  /\ gLock = FALSE
  /\ gOwn = {}
  /\ partialRead = FALSE
  /\ interruptedCopy = FALSE

Choose(a, k, op) ==
  /\ aPhase[a] = "choose"
  /\ aKey' = [aKey EXCEPT ![a] = k]
  /\ aOp' = [aOp EXCEPT ![a] = op]
  /\ aPhase' = [aPhase EXCEPT ![a] = "key_phase"]
  /\ UNCHANGED <<aInt, aTmp, aSealed, aObs, aBin, aMap, ePop, eId, eSealed, kLock, kOwn, gLock, gOwn, partialRead, interruptedCopy>>

TakeKeyLock(a) ==
  /\ aPhase[a] \in {"key_phase","recover_key"}
  /\ ~kLock[aKey[a]]
  /\ kLock' = [kLock EXCEPT ![aKey[a]] = TRUE]
  /\ kOwn' = [kOwn EXCEPT ![aKey[a]] = {a}]
  /\ aPhase' = [aPhase EXCEPT ![a] = IF aPhase[a] = "key_phase" THEN "global_phase" ELSE "recover_global"]
  /\ UNCHANGED <<aKey, aOp, aInt, aTmp, aSealed, aObs, aBin, aMap, ePop, eId, eSealed, gLock, gOwn, partialRead, interruptedCopy>>

TakeGlobalLock(a) ==
  /\ aPhase[a] \in {"global_phase","recover_global"}
  /\ ~gLock
  /\ gLock' = TRUE
  /\ gOwn' = {a}
  /\ aPhase' = [aPhase EXCEPT ![a] = IF aPhase[a] = "global_phase" THEN "start" ELSE "recover"]
  /\ UNCHANGED <<aKey, aOp, aInt, aTmp, aSealed, aObs, aBin, aMap, ePop, eId, eSealed, kLock, kOwn, partialRead, interruptedCopy>>

Install(a) ==
  /\ aPhase[a] = "start"
  /\ aOp[a] = "publish"
  /\ aTmp' = IF eId[aKey[a]] # 0 THEN aTmp ELSE [aTmp EXCEPT ![a] = TRUE]
  /\ aPhase' = [aPhase EXCEPT ![a] = IF eId[aKey[a]] # 0 THEN "release" ELSE "installed"]
  /\ UNCHANGED <<aKey, aOp, aInt, aSealed, aObs, aBin, aMap, ePop, eId, eSealed, kLock, kOwn, gLock, gOwn, partialRead, interruptedCopy>>

SealEntry(a) ==
  /\ aPhase[a] = "installed"
  /\ aSealed' = [aSealed EXCEPT ![a] = TRUE]
  /\ aPhase' = [aPhase EXCEPT ![a] = "sealed_phase"]
  /\ UNCHANGED <<aKey, aOp, aInt, aTmp, aObs, aBin, aMap, ePop, eId, eSealed, kLock, kOwn, gLock, gOwn, partialRead, interruptedCopy>>

Rename(a) ==
  /\ aPhase[a] = "sealed_phase" \/ (Unsealed /\ aPhase[a] = "installed")
  /\ eId' = [eId EXCEPT ![aKey[a]] = a + 1]
  /\ ePop' = [ePop EXCEPT ![aKey[a]] = TRUE]
  /\ eSealed' = [eSealed EXCEPT ![aKey[a]] = aSealed[a]]
  /\ aTmp' = [aTmp EXCEPT ![a] = FALSE]
  /\ aPhase' = [aPhase EXCEPT ![a] = "renamed"]
  /\ UNCHANGED <<aKey, aOp, aInt, aSealed, aObs, aBin, aMap, kLock, kOwn, gLock, gOwn, partialRead, interruptedCopy>>

Lookup(a) ==
  /\ aPhase[a] = "start"
  /\ aOp[a] = "copy"
  /\ aTmp' = [b \in Actor |-> FALSE]
  /\ aObs' = [aObs EXCEPT ![a] = eId[aKey[a]]]
  /\ partialRead' = (partialRead \/ (eId[aKey[a]] # 0 /\ ~eSealed[aKey[a]]))
  /\ aPhase' = [aPhase EXCEPT ![a] = IF eId[aKey[a]] = 0 THEN "release" ELSE "binary"]
  /\ UNCHANGED <<aKey, aOp, aInt, aSealed, aBin, aMap, ePop, eId, eSealed, kLock, kOwn, gLock, gOwn, interruptedCopy>>

CopyBinary(a) ==
  /\ aPhase[a] = "binary"
  /\ aBin' = [aBin EXCEPT ![a] = eId[aKey[a]]]
  /\ interruptedCopy' = (interruptedCopy \/ eId[aKey[a]] # aObs[a])
  /\ aPhase' = [aPhase EXCEPT ![a] = "mapping"]
  /\ UNCHANGED <<aKey, aOp, aInt, aTmp, aSealed, aObs, aMap, ePop, eId, eSealed, kLock, kOwn, gLock, gOwn, partialRead>>

CopyMapping(a) ==
  /\ aPhase[a] = "mapping"
  /\ aMap' = [aMap EXCEPT ![a] = eId[aKey[a]]]
  /\ interruptedCopy' = (interruptedCopy \/ eId[aKey[a]] # aObs[a])
  /\ aPhase' = [aPhase EXCEPT ![a] = "release"]
  /\ UNCHANGED <<aKey, aOp, aInt, aTmp, aSealed, aObs, aBin, ePop, eId, eSealed, kLock, kOwn, gLock, gOwn, partialRead>>

Evict(a, k) ==
  /\ aPhase[a] = "start"
  /\ aOp[a] = "evict"
  /\ eId' = [eId EXCEPT ![k] = 0]
  /\ ePop' = [ePop EXCEPT ![k] = FALSE]
  /\ eSealed' = [eSealed EXCEPT ![k] = FALSE]
  /\ aPhase' = [aPhase EXCEPT ![a] = "release"]
  /\ UNCHANGED <<aKey, aOp, aInt, aTmp, aSealed, aObs, aBin, aMap, kLock, kOwn, gLock, gOwn, partialRead, interruptedCopy>>

Interrupt(a) ==
  /\ aPhase[a] \in {"installed","sealed_phase","renamed"}
  /\ ~aInt[a]
  /\ aInt' = [aInt EXCEPT ![a] = TRUE]
  /\ aPhase' = [aPhase EXCEPT ![a] = "recover_key"]
  /\ gLock' = FALSE
  /\ gOwn' = {}
  /\ kLock' = [kLock EXCEPT ![aKey[a]] = FALSE]
  /\ kOwn' = [kOwn EXCEPT ![aKey[a]] = {}]
  /\ UNCHANGED <<aKey, aOp, aTmp, aSealed, aObs, aBin, aMap, ePop, eId, eSealed, partialRead, interruptedCopy>>

Recover(a) ==
  /\ aPhase[a] = "recover"
  /\ aTmp' = [b \in Actor |-> FALSE]
  /\ aSealed' = [aSealed EXCEPT ![a] = FALSE]
  /\ aPhase' = [aPhase EXCEPT ![a] = "start"]
  /\ UNCHANGED <<aKey, aOp, aInt, aObs, aBin, aMap, ePop, eId, eSealed, kLock, kOwn, gLock, gOwn, partialRead, interruptedCopy>>

ReleaseLocks(a) ==
  /\ aPhase[a] \in {"release","renamed"}
  /\ gLock' = FALSE
  /\ gOwn' = {}
  /\ kLock' = [kLock EXCEPT ![aKey[a]] = FALSE]
  /\ kOwn' = [kOwn EXCEPT ![aKey[a]] = {}]
  /\ aPhase' = [aPhase EXCEPT ![a] = "done"]
  /\ UNCHANGED <<aKey, aOp, aInt, aTmp, aSealed, aObs, aBin, aMap, ePop, eId, eSealed, partialRead, interruptedCopy>>

Next ==
  \/ \E a \in Actor, k \in Key, op \in Ops : Choose(a, k, op)
  \/ \E a \in Actor : TakeKeyLock(a) \/ TakeGlobalLock(a) \/ Install(a) \/ SealEntry(a) \/ Rename(a)
        \/ Lookup(a) \/ CopyBinary(a) \/ CopyMapping(a) \/ Interrupt(a) \/ Recover(a) \/ ReleaseLocks(a)
  \/ \E a \in Actor, k \in Key : Evict(a, k)

AllDone == \A a \in Actor : aPhase[a] = "done"
Spec == Init /\ [][Next]_vars /\ WF_vars(Next)
NoPartialEntryReachesReader == ~partialRead
CopiedIdentitiesAgree == \A a \in Actor : aMap[a] = 0 \/ (aBin[a] = aMap[a] /\ aMap[a] = aObs[a])
ProtectedCopyNotInterrupted == ~interruptedCopy
UnsealedEntryNotPublished == \A k \in Key : eId[k] = 0 \/ eSealed[k]
BoundedRoundsComplete == <>AllDone
====
