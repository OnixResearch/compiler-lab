--------------------------- MODULE ProcessTrace ---------------------------
EXTENDS ProcessLifecycle, Sequences

CONSTANT TraceEvents
VARIABLE cursor
traceVars == <<vars, cursor>>

TraceInit == Init /\ cursor = 1

TraceNext ==
    \/ /\ cursor <= Len(TraceEvents)
       /\ NextEvent(TraceEvents[cursor])
       /\ cursor' = cursor + 1

    \/ /\ cursor = Len(TraceEvents) + 1
       /\ phase = "Done"
       /\ UNCHANGED traceVars

\* Native deadlock checks reject invalid events and incomplete traces.
\* A complete trace must consume Returned as its last event.
\* Exact record equality rejects unknown tags, payloads, and extra fields.

TraceSpec == TraceInit /\ [][TraceNext]_traceVars /\ WF_traceVars(TraceNext)

TraceComplete == <> (cursor = Len(TraceEvents) + 1 /\ phase = "Done")
=============================================================================
