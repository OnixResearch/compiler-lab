---- MODULE CacheDecision ----
EXTENDS Naturals
CONSTANTS RequestCount, NeedsExecution, AllowStaleReuse
Verdicts == {"unset","pass","fail","timeout","storage_limit","unavailable","checker_error"}
Origins == {"no_origin","build_origin","cache_origin"}
Phases == {"start_phase","lookup_phase","build_phase","bind_phase","execute_phase",
           "publish_phase","report_phase","reported_phase","done_phase"}
VARIABLES currentPhase, request, cachePublished, cacheAvailable, cacheMatches, origin,
          buildVerdict, compilerVerified, inputsMatch, artifactMatch, epochCurrent,
          executionMatch, restarted, published, reportedSuccess
vars == <<currentPhase, request, cachePublished, cacheAvailable, cacheMatches, origin,
          buildVerdict, compilerVerified, inputsMatch, artifactMatch, epochCurrent,
          executionMatch, restarted, published, reportedSuccess>>
BOOL == {TRUE, FALSE}
eligible ==
  /\ ((origin = "build_origin" /\ buildVerdict = "pass" /\ compilerVerified)
      \/ (origin = "cache_origin" /\ cacheAvailable /\ cacheMatches)
      \/ (AllowStaleReuse /\ origin = "cache_origin" /\ cacheAvailable))
  /\ (inputsMatch \/ (AllowStaleReuse /\ origin = "cache_origin" /\ cacheAvailable))
  /\ artifactMatch
  /\ epochCurrent
  /\ (~NeedsExecution \/ executionMatch)
active == ~(currentPhase = "start_phase" \/ currentPhase = "reported_phase" \/ currentPhase = "done_phase")
complete == currentPhase = "done_phase"
Init ==
  /\ currentPhase = "start_phase"
  /\ request = 0
  /\ cachePublished = FALSE
  /\ cacheAvailable = FALSE
  /\ cacheMatches = FALSE
  /\ origin = "no_origin"
  /\ buildVerdict = "unset"
  /\ compilerVerified = FALSE
  /\ inputsMatch = FALSE
  /\ artifactMatch = FALSE
  /\ epochCurrent = TRUE
  /\ executionMatch = FALSE
  /\ restarted = FALSE
  /\ published = FALSE
  /\ reportedSuccess = FALSE
Begin(cacheAvailableInput, cacheMatchesInput) ==
  /\ currentPhase = "start_phase"
  /\ (~cacheAvailableInput \/ cachePublished)
  /\ (~cacheMatchesInput \/ cacheAvailableInput)
  /\ currentPhase' = "lookup_phase"
  /\ cachePublished' = cacheAvailableInput
  /\ cacheAvailable' = cacheAvailableInput
  /\ cacheMatches' = cacheMatchesInput
  /\ origin' = "no_origin"
  /\ buildVerdict' = "unset"
  /\ compilerVerified' = FALSE
  /\ inputsMatch' = FALSE
  /\ artifactMatch' = FALSE
  /\ epochCurrent' = TRUE
  /\ executionMatch' = FALSE
  /\ restarted' = FALSE
  /\ published' = FALSE
  /\ reportedSuccess' = FALSE
  /\ UNCHANGED <<request>>
Lookup(reuse) ==
  /\ currentPhase = "lookup_phase"
  /\ (~reuse \/ (cacheAvailable /\ (cacheMatches \/ AllowStaleReuse)))
  /\ origin' = IF reuse THEN "cache_origin" ELSE "build_origin"
  /\ currentPhase' = IF reuse THEN "bind_phase" ELSE "build_phase"
  /\ UNCHANGED <<request, cachePublished, cacheAvailable, cacheMatches, buildVerdict,
                  compilerVerified, inputsMatch, artifactMatch, epochCurrent,
                  executionMatch, restarted, published, reportedSuccess>>
Build(v, verified) ==
  /\ currentPhase = "build_phase"
  /\ v # "unset"
  /\ buildVerdict' = v
  /\ compilerVerified' = verified
  /\ currentPhase' = IF v = "pass" /\ verified THEN "bind_phase" ELSE "report_phase"
  /\ UNCHANGED <<request, cachePublished, cacheAvailable, cacheMatches, origin,
                  inputsMatch, artifactMatch, epochCurrent, executionMatch,
                  restarted, published, reportedSuccess>>
Bind(inputsMatchInput, artifactMatchInput, epochMatchInput) ==
  /\ currentPhase = "bind_phase"
  /\ inputsMatch' = IF origin = "cache_origin" /\ ~cacheMatches THEN FALSE ELSE inputsMatchInput
  /\ artifactMatch' = artifactMatchInput
  /\ epochCurrent' = (epochCurrent /\ epochMatchInput)
  /\ currentPhase' =
       IF ~(inputsMatch' \/ (AllowStaleReuse /\ origin = "cache_origin" /\ cacheAvailable))
          \/ ~artifactMatchInput \/ ~epochCurrent'
       THEN "report_phase"
       ELSE IF NeedsExecution THEN "execute_phase" ELSE "publish_phase"
  /\ UNCHANGED <<request, cachePublished, cacheAvailable, cacheMatches, origin,
                  buildVerdict, compilerVerified, executionMatch, restarted,
                  published, reportedSuccess>>
Execute(matchResult) ==
  /\ currentPhase = "execute_phase"
  /\ executionMatch' = matchResult
  /\ currentPhase' = IF matchResult THEN "publish_phase" ELSE "report_phase"
  /\ UNCHANGED <<request, cachePublished, cacheAvailable, cacheMatches, origin,
                  buildVerdict, compilerVerified, inputsMatch, artifactMatch,
                  epochCurrent, restarted, published, reportedSuccess>>
Publish ==
  /\ currentPhase = "publish_phase"
  /\ eligible
  /\ published' = TRUE
  /\ cachePublished' = TRUE
  /\ currentPhase' = "report_phase"
  /\ UNCHANGED <<request, cacheAvailable, cacheMatches, origin, buildVerdict,
                  compilerVerified, inputsMatch, artifactMatch, epochCurrent,
                  executionMatch, restarted, reportedSuccess>>
Report(success) ==
  /\ active
  /\ (~success \/ (currentPhase = "report_phase" /\ published /\ eligible))
  /\ reportedSuccess' = success
  /\ currentPhase' = "reported_phase"
  /\ UNCHANGED <<request, cachePublished, cacheAvailable, cacheMatches, origin,
                  buildVerdict, compilerVerified, inputsMatch, artifactMatch,
                  epochCurrent, executionMatch, restarted, published>>
NextRequest ==
  /\ currentPhase = "reported_phase"
  /\ request' = request + 1
  /\ currentPhase' = IF request = RequestCount THEN "done_phase" ELSE "start_phase"
  /\ UNCHANGED <<cachePublished, cacheAvailable, cacheMatches, origin, buildVerdict,
                  compilerVerified, inputsMatch, artifactMatch, epochCurrent,
                  executionMatch, restarted, published, reportedSuccess>>
Restart ==
  /\ active
  /\ ~restarted
  /\ restarted' = TRUE
  /\ epochCurrent' = FALSE
  /\ UNCHANGED <<request, currentPhase, cachePublished, cacheAvailable, cacheMatches,
                  origin, buildVerdict, compilerVerified, inputsMatch, artifactMatch,
                  executionMatch, published, reportedSuccess>>
Next == \/ \E c \in BOOL, m \in BOOL : Begin(c, m)
        \/ \E reuse \in BOOL : Lookup(reuse)
        \/ \E v \in Verdicts, verified \in BOOL : Build(v, verified)
        \/ \E i \in BOOL, a \in BOOL, e \in BOOL : Bind(i, a, e)
        \/ \E m \in BOOL : Execute(m)
        \/ Publish
        \/ \E s \in BOOL : Report(s)
        \/ NextRequest
        \/ Restart
Spec == Init /\ [][Next]_vars /\ WF_vars(NextRequest) /\ WF_vars(\E c \in BOOL, m \in BOOL : Begin(c, m))
SuccessfulResultMatchesInputs == reportedSuccess => inputsMatch
SuccessRequiresBuildOrValidReuse ==
  reportedSuccess =>
    (origin = "build_origin" /\ buildVerdict = "pass" /\ compilerVerified)
      \/ (origin = "cache_origin" /\ cacheAvailable /\ cacheMatches)
SuccessRequiresArtifactIdentity == reportedSuccess => artifactMatch
SuccessRequiresCurrentEpoch == reportedSuccess => epochCurrent
SuccessRequiresRuntimeComparison == reportedSuccess => (~NeedsExecution \/ executionMatch)
FailedBuildCannotPublish == published => (origin = "cache_origin" \/ (buildVerdict = "pass" /\ compilerVerified))
EventuallyReports == <>complete
====
