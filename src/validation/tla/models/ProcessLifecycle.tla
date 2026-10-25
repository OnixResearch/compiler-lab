------------------------- MODULE ProcessLifecycle -------------------------
EXTENDS Naturals

CONSTANTS CaptureStdout, BudgetEnabled, RepeatTermination
ASSUME /\ CaptureStdout \in BOOLEAN
       /\ BudgetEnabled \in BOOLEAN
       /\ RepeatTermination \in BOOLEAN

VARIABLES phase, state
vars == <<phase, state>>

Statuses == {"success", "failure", "timeout", "storage_limit"}

Phases == {"Precheck", "Spawn", "Poll", "StorageStop", "StopTerminate",
           "StopReap", "StopDrain", "StopDrainStderr", "StopDrainDone",

           "FinalCheck", "FinalTerminate", "SelectResult", "Cleanup",
           "CleanupFinish", "BlockedReturn", "Return", "Done"}

Event(kind, payload) == [kind |-> kind, payload |-> payload]
BoolText(value) == IF value THEN "true" ELSE "false"

PipesClosed == state.stdoutClosed /\ state.stderrClosed
NaturalCompletion == state.reaped /\ PipesClosed

ExpectedResult == IF state.storageSeen THEN "storage_limit"
                  ELSE IF state.stopCause = "timeout" THEN "timeout"

                  ELSE IF state.exitSuccess THEN "success"
                  ELSE "failure"

Init ==
    /\ phase = "Precheck"
    /\ state = [spawned |-> FALSE,
                 stdoutClosed |-> ~CaptureStdout,
                 stderrClosed |-> FALSE,

                 reaped |-> FALSE,
                 exitSuccess |-> FALSE,
                 storageSeen |-> FALSE,

                 stopCause |-> "none",
                 signalCount |-> 0,
                 result |-> "none"]

PrecheckPassed(event) ==
    /\ event = Event("precheck_passed", "")
    /\ phase = "Precheck"
    /\ phase' = "Spawn"
    /\ UNCHANGED state

PrecheckBlocked(event) ==
    /\ event = Event("precheck_blocked", "")
    /\ phase = "Precheck"
    /\ BudgetEnabled

    /\ phase' = "BlockedReturn"
    /\ state' = [state EXCEPT !.storageSeen = TRUE,
                              !.result = "storage_limit"]

Spawned(event) ==
    /\ event = Event("spawned", "")
    /\ phase = "Spawn"
    /\ phase' = "Poll"
    /\ state' = [state EXCEPT !.spawned = TRUE]

StdoutClosed(event) ==
    /\ event = Event("stdout_closed", "")
    /\ phase \in {"Poll", "StopDrain"}
    /\ CaptureStdout /\ ~state.stdoutClosed

    /\ phase' = IF phase = "Poll" THEN "Poll" ELSE "StopDrainStderr"
    /\ state' = [state EXCEPT !.stdoutClosed = TRUE]

StderrClosed(event) ==
    /\ event = Event("stderr_closed", "")
    /\ phase \in {"Poll", "StopDrain", "StopDrainStderr"}
    /\ ~state.stderrClosed

    /\ phase' = IF phase = "Poll" THEN "Poll" ELSE "StopDrainDone"
    /\ state' = [state EXCEPT !.stderrClosed = TRUE]

Reaped(event) ==
    /\ phase \in {"Poll", "StopReap"}
    /\ ~state.reaped
    /\ \E success \in BOOLEAN:

           /\ event = Event("reaped", BoolText(success))
           /\ state' = [state EXCEPT !.reaped = TRUE,
                                     !.exitSuccess = success]

    /\ phase' = IF phase = "Poll" THEN "Poll" ELSE "StopDrain"

StorageObserved(event) ==
    /\ event = Event("storage_observed", "")
    /\ phase = "Poll"
    /\ BudgetEnabled /\ ~state.storageSeen

    /\ phase' = "StorageStop"
    /\ state' = [state EXCEPT !.storageSeen = TRUE]

Stop(event) ==
    /\ \/ /\ event = Event("stop", "storage_limit")
           /\ phase = "StorageStop"
           /\ state' = [state EXCEPT !.stopCause = "storage_limit"]

       \/ /\ event = Event("stop", "timeout")
           /\ phase = "Poll"
           /\ ~NaturalCompletion

           /\ ~state.storageSeen
           /\ state' = [state EXCEPT !.stopCause = "timeout"]

    /\ phase' = "StopTerminate"

TerminationRequested(event) ==
    /\ event = Event("termination_requested", "")
    /\ phase \in {"StopTerminate", "FinalTerminate", "Cleanup"}

    /\ state.signalCount = 0 \/ RepeatTermination
    /\ state.signalCount < 3

    /\ phase' = CASE phase = "StopTerminate" ->
                         IF state.reaped THEN "StopDrain" ELSE "StopReap"

                    [] phase = "FinalTerminate" -> "SelectResult"
                    [] OTHER -> "CleanupFinish"

    /\ state' = [state EXCEPT !.signalCount = @ + 1]

ExecutionFinished(event) ==
    /\ event = Event("execution_finished", "")
    /\ \/ /\ phase = "Poll"
           /\ NaturalCompletion /\ ~state.storageSeen

       \/ /\ phase \in {"StopDrain", "StopDrainStderr", "StopDrainDone"}
           /\ state.reaped

    /\ phase' = "FinalCheck"
    /\ UNCHANGED state

FinalStorageChecked(event) ==
    /\ phase = "FinalCheck"
    /\ \E exceeded \in BOOLEAN:
           /\ event = Event("final_storage_checked", BoolText(exceeded))

           /\ exceeded => BudgetEnabled
           /\ state' = [state EXCEPT !.storageSeen = @ \/ exceeded]

           /\ phase' = IF exceeded /\
                             (state.signalCount = 0 \/ RepeatTermination)
                         THEN "FinalTerminate" ELSE "SelectResult"

ResultSelected(event) ==
    /\ event = Event("result_selected", ExpectedResult)
    /\ phase = "SelectResult"
    /\ state.reaped

    /\ phase' = "Cleanup"
    /\ state' = [state EXCEPT !.result = ExpectedResult]

CleanupFinished(event) ==
    /\ event = Event("cleanup_finished", "")
    /\ \/ phase = "CleanupFinish"

       \/ /\ phase = "Cleanup"
           /\ state.signalCount > 0 /\ ~RepeatTermination

    /\ phase' = "Return"
    /\ UNCHANGED state

Returned(event) ==
    /\ event = Event("returned", state.result)
    /\ phase \in {"Return", "BlockedReturn"}

    /\ phase' = "Done"
    /\ UNCHANGED state

NextEvent(event) ==
    \/ PrecheckPassed(event)
    \/ PrecheckBlocked(event)
    \/ Spawned(event)
    \/ StdoutClosed(event)
    \/ StderrClosed(event)
    \/ Reaped(event)

    \/ StorageObserved(event)
    \/ Stop(event)
    \/ TerminationRequested(event)
    \/ ExecutionFinished(event)
    \/ FinalStorageChecked(event)

    \/ ResultSelected(event)
    \/ CleanupFinished(event)
    \/ Returned(event)

Events ==
    {Event(kind, "") : kind \in {"precheck_passed", "precheck_blocked",
         "spawned", "stdout_closed", "stderr_closed", "storage_observed",

         "termination_requested", "execution_finished", "cleanup_finished"}}
    \cup {Event("reaped", BoolText(value)) : value \in BOOLEAN}

    \cup {Event("final_storage_checked", BoolText(value)) : value \in BOOLEAN}
    \cup {Event("stop", cause) : cause \in {"timeout", "storage_limit"}}

    \cup {Event("result_selected", status) : status \in Statuses}
    \cup {Event("returned", status) : status \in Statuses}

Next == (\E event \in Events: NextEvent(event))
        \/ (phase = "Done" /\ UNCHANGED vars)

TypeOK ==
    /\ phase \in Phases
    /\ state \in [spawned : BOOLEAN,
                   stdoutClosed : BOOLEAN,
                   stderrClosed : BOOLEAN,

                   reaped : BOOLEAN,
                   exitSuccess : BOOLEAN,
                   storageSeen : BOOLEAN,

                   stopCause : {"none", "timeout", "storage_limit"},
                   signalCount : 0..3,
                   result : Statuses \cup {"none"}]

    /\ ~CaptureStdout => state.stdoutClosed
    /\ ~BudgetEnabled => ~state.storageSeen

AtMostOneSignal == state.signalCount <= 1
ReapedBeforeResult == (state.spawned /\ state.result # "none") => state.reaped

StoragePrecedence ==
    (state.storageSeen /\ state.result # "none") => state.result = "storage_limit"

ResultMeaningful ==
    /\ state.result # "none" => state.result = ExpectedResult
    /\ phase = "Done" => state.result \in Statuses

    /\ ~state.spawned /\ state.result # "none" =>
           /\ state.storageSeen
           /\ state.result = "storage_limit"
           /\ state.signalCount = 0

EventuallyReturns == <> (phase = "Done")

\* OS return assumption: spawn, pipe reads, wait, storage checks, and kill return.
\* OS success assumption: calls succeed, and kill can also return ESRCH.
\* Errors produce partial traces, not successful lifecycle completions.

\* Descendants can retain pipes after the child exits, even after a stop.
\* Time and output bytes are abstract. Timeout is enabled before normal completion.

\* Each event advances a finite path. Only Done has a terminal self-step.
\* Weak fairness excludes an infinite pause before an enabled runner event.
Spec == Init /\ [][Next]_vars /\ WF_vars(Next)
=============================================================================
