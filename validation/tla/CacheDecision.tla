---- MODULE CacheDecision ----
EXTENDS Naturals

CONSTANTS RequestCount, NeedsExecution, AllowStaleReuse

Verdicts == {"pass","fail","timeout","storage_limit","unavailable","checker_error"}
Origins == {"none","build","cache"}
Phases == {"start","lookup","build","bind","execute","publish","report","reported","done"}

VARIABLES phase, request, cachePublished, cacheAvailable, cacheMatches, origin,
          build, compilerVerified, inputsMatch, artifactMatch, epochCurrent,
          executionMatch, restarted, published, reportedSuccess
vars == <<phase, request, cachePublished, cacheAvailable, cacheMatches, origin,
          build, compilerVerified, inputsMatch, artifactMatch, epochCurrent,
          executionMatch, restarted, published, reportedSuccess>>

Init ==
  /\ phase = "start"
  /\ request = 0
  /\ cachePublished = FALSE
  /\ cacheAvailable = FALSE
  /\ cacheMatches = FALSE
  /\ origin = "none"
  /\ build = "unset"
  /\ compilerVerified = FALSE
  /\ inputsMatch = FALSE
  /\ artifactMatch = FALSE
  /\ epochCurrent = TRUE
  /\ executionMatch = FALSE
  /\ restarted = FALSE
  /\ published = FALSE
  /\ reportedSuccess = FALSE

NativeOrReuse ==
  \/ origin = "build" /\ build = "pass" /\ compilerVerified
  \/ origin = "cache" /\ cacheAvailable /\ cacheMatches

StaleCandidate == AllowStaleReuse /\ origin = "cache" /\ cacheAvailable

Eligible ==
  /\ NativeOrReuse \/ StaleCandidate
  /\ inputsMatch \/ StaleCandidate
  /\ artifactMatch
  /\ epochCurrent
  /\ (~NeedsExecution \/ executionMatch)

Active == phase \notin {"start","reported","done"}
Complete == phase = "done"

Begin(cacheAvailableInput, cacheMatchesInput) ==
  /\ phase = "start"
  /\ (~cacheAvailableInput \/ cachePublished)
  /\ (~cacheMatchesInput \/ cacheAvailableInput)
  /\ phase' = "lookup"
  /\ request' = request
  /\ cachePublished' = cacheAvailableInput
  /\ cacheAvailable' = cacheAvailableInput
  /\ cacheMatches' = cacheMatchesInput
  /\ origin' = "none"
  /\ build' = "unset"
  /\ compilerVerified' = FALSE
  /\ inputsMatch' = FALSE
  /\ artifactMatch' = FALSE
  /\ epochCurrent' = TRUE
  /\ executionMatch' = FALSE
  /\ restarted' = FALSE
  /\ published' = FALSE
  /\ reportedSuccess' = FALSE

Lookup(reuse) ==
  /\ phase = "lookup"
  /\ (~reuse \/ (cacheAvailable /\ (cacheMatches \/ AllowStaleReuse)))
  /\ origin' = IF reuse THEN "cache" ELSE "build"
  /\ phase' = IF reuse THEN "bind" ELSE "build"
  /\ UNCHANGED <<request, cachePublished, cacheAvailable, cacheMatches, build,
                 compilerVerified, inputsMatch, artifactMatch, epochCurrent,
                 executionMatch, restarted, published, reportedSuccess>>

Build(v, verified) ==
  /\ phase = "build"
  /\ v \in Verdicts
  /\ build' = v
  /\ compilerVerified' = verified
  /\ phase' = IF v = "pass" /\ verified THEN "bind" ELSE "report"
  /\ UNCHANGED <<request, cachePublished, cacheAvailable, cacheMatches, origin,
                 inputsMatch, artifactMatch, epochCurrent, executionMatch,
                 restarted, published, reportedSuccess>>

Bind(inputsMatchInput, artifactMatchInput, epochMatchInput) ==
  LET nextInputs == inputsMatchInput /\ (origin # "cache" \/ cacheMatches)
      nextEpoch == epochCurrent /\ epochMatchInput
  IN /\ phase = "bind"
     /\ inputsMatch' = nextInputs
     /\ artifactMatch' = artifactMatchInput
     /\ epochCurrent' = nextEpoch
     /\ phase' =
          IF ~(nextInputs \/ StaleCandidate) \/ ~artifactMatchInput \/ ~nextEpoch
          THEN "report"
          ELSE IF NeedsExecution THEN "execute" ELSE "publish"
     /\ UNCHANGED <<request, cachePublished, cacheAvailable, cacheMatches, origin,
                    build, compilerVerified, executionMatch, restarted, published,
                    reportedSuccess>>

Execute(matches) ==
  /\ phase = "execute"
  /\ executionMatch' = matches
  /\ phase' = IF matches THEN "publish" ELSE "report"
  /\ UNCHANGED <<request, cachePublished, cacheAvailable, cacheMatches, origin,
                 build, compilerVerified, inputsMatch, artifactMatch,
                 epochCurrent, restarted, published, reportedSuccess>>

Publish ==
  /\ phase = "publish"
  /\ Eligible
  /\ published' = TRUE
  /\ cachePublished' = TRUE
  /\ phase' = "report"
  /\ UNCHANGED <<request, cacheAvailable, cacheMatches, origin, build,
                 compilerVerified, inputsMatch, artifactMatch, epochCurrent,
                 executionMatch, restarted, reportedSuccess>>

Report(success) ==
  /\ Active
  /\ (success => (phase = "report" /\ published /\ Eligible))
  /\ reportedSuccess' = success
  /\ phase' = "reported"
  /\ UNCHANGED <<request, cachePublished, cacheAvailable, cacheMatches, origin,
                 build, compilerVerified, inputsMatch, artifactMatch,
                 epochCurrent, executionMatch, restarted, published>>

NextRequest ==
  /\ phase = "reported"
  /\ request' = request + 1
  /\ phase' = IF request + 1 = RequestCount THEN "done" ELSE "start"
  /\ UNCHANGED <<cachePublished, cacheAvailable, cacheMatches, origin, build,
                 compilerVerified, inputsMatch, artifactMatch, epochCurrent,
                 executionMatch, restarted, published, reportedSuccess>>

Restart ==
  /\ Active
  /\ ~restarted
  /\ restarted' = TRUE
  /\ epochCurrent' = FALSE
  /\ UNCHANGED <<phase, request, cachePublished, cacheAvailable, cacheMatches,
                 origin, build, compilerVerified, inputsMatch, artifactMatch,
                 executionMatch, published, reportedSuccess>>

Next ==
  \/ \E ca, cm \in BOOLEAN : Begin(ca, cm)
  \/ \E reuse \in BOOLEAN : Lookup(reuse)
  \/ \E v \in Verdicts, verified \in BOOLEAN : Build(v, verified)
  \/ \E im, am, em \in BOOLEAN : Bind(im, am, em)
  \/ \E matches \in BOOLEAN : Execute(matches)
  \/ Publish
  \/ \E success \in BOOLEAN : Report(success)
  \/ NextRequest
  \/ Restart

Spec == Init /\ [][Next]_vars /\ WF_vars(Next)

SuccessfulResultMatchesInputs == reportedSuccess => inputsMatch
SuccessRequiresBuildOrValidReuse == reportedSuccess => NativeOrReuse
SuccessRequiresArtifactIdentity == reportedSuccess => artifactMatch
SuccessRequiresCurrentEpoch == reportedSuccess => epochCurrent
SuccessRequiresRuntimeComparison == reportedSuccess => (~NeedsExecution \/ executionMatch)
FailedBuildCannotPublish == published => (origin = "cache" \/ (build = "pass" /\ compilerVerified))
EventuallyReports == <>Complete
====
