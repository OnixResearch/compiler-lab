"""Read live fixture state through the LLDB SB API."""

import hashlib
import json
import os
import traceback

import lldb


def _source_location(line_entry):
    if not line_entry.IsValid():
        return {"file": "", "line": 0}
    spec = line_entry.GetFileSpec()
    path = os.path.join(spec.GetDirectory() or "", spec.GetFilename() or "")
    return {"file": os.path.realpath(path), "line": line_entry.GetLine()}


def _integer(value):
    result = {"value": None, "type_name": "", "byte_size": 0,
              "signed_integer": False, "error": None}
    if not value.IsValid():
        result["error"] = "The debug variable does not exist."
        return result
    value = value.GetNonSyntheticValue()
    result["type_name"] = value.GetTypeName() or ""
    type_ = value.GetType()
    result["byte_size"] = type_.GetByteSize()
    integer_flags = lldb.eTypeIsInteger | lldb.eTypeIsSigned
    result["signed_integer"] = type_.GetTypeFlags() & integer_flags == integer_flags
    error = value.GetError()
    if error.Fail():
        result["error"] = error.GetCString() or "The variable has no readable value."
        return result
    error = lldb.SBError()
    number = value.GetValueAsSigned(error)
    if error.Fail():
        result["error"] = error.GetCString() or "The integer conversion failed."
    else:
        result["value"] = number
    return result


def _executable(target):
    spec = target.GetExecutable()
    path = os.path.realpath(os.path.join(spec.GetDirectory() or "", spec.GetFilename() or ""))
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(65536), b""):
            digest.update(block)
    return {"path": path, "sha256": digest.hexdigest()}


def _capture(process, breakpoint, index):
    thread = None
    for candidate in process:
        if candidate.GetStopReason() == lldb.eStopReasonBreakpoint:
            thread = candidate
            break
    if thread is None:
        thread = process.GetSelectedThread()
    result = {
        "index": index,
        "state": lldb.SBDebugger.StateAsCString(process.GetState()) or "invalid",
        "stop_reason": "other",
        "breakpoint_id": breakpoint.GetID(),
        "hit_breakpoint_ids": [],
        "hits": breakpoint.GetHitCount(),
        "frames": [],
        "locals": {},
    }
    if not thread.IsValid():
        return result
    if thread.GetStopReason() == lldb.eStopReasonBreakpoint:
        result["stop_reason"] = "breakpoint"
        count = thread.GetStopReasonDataCount()
        result["hit_breakpoint_ids"] = [
            thread.GetStopReasonDataAtIndex(i) for i in range(0, count, 2)
        ]
    for frame_index in range(min(thread.GetNumFrames(), 64)):
        frame = thread.GetFrameAtIndex(frame_index)
        location = _source_location(frame.GetLineEntry())
        result["frames"].append({
            "index": frame_index,
            "function": frame.GetFunctionName() or "",
            "file": location["file"],
            "line": location["line"],
        })
    if thread.GetNumFrames() > 0:
        frame = thread.GetFrameAtIndex(0)
        pair = frame.FindVariable("pair").GetNonSyntheticValue()
        result["locals"]["scalar"] = _integer(frame.FindVariable("scalar"))
        result["locals"]["pair.left"] = _integer(pair.GetChildMemberWithName("left"))
        result["locals"]["pair.right"] = _integer(pair.GetChildMemberWithName("right"))
        result["locals"]["seed"] = _integer(frame.FindVariable("seed"))
    if thread.GetNumFrames() > 1:
        outer = thread.GetFrameAtIndex(1)
        result["locals"]["outer_seed"] = _integer(outer.FindVariable("outer_seed"))
    return result


def _launch_failure(message):
    text = message.lower()
    permission_errors = (
        "operation not permitted", "permission denied", "ptrace", "not allowed",
        "not permitted", "debugserver", "could not launch", "unable to launch",
        "failed to get the task", "personality set failed",
        "cannot get permission to debug processes",
    )
    if any(term in text for term in permission_errors):
        return "unavailable"
    return "harness_error"


def compiler_lab_run(configuration_json):
    configuration = json.loads(configuration_json)
    report = {
        "schema": 3,
        "target": "",
        "executable": None,
        "breakpoints": [],
        "observations": [],
        "fatal_kind": None,
        "error": None,
        "cleanup_error": None,
        "inferior_stdout": "",
        "inferior_stderr": "",
    }
    process = None
    debugger = lldb.debugger
    debugger.SetAsync(False)
    try:
        target = debugger.CreateTarget(configuration["executable"])
        if not target.IsValid():
            report["fatal_kind"] = "unsupported"
            report["error"] = "LLDB cannot create the executable target."
            return
        report["target"] = target.GetTriple() or ""
        report["executable"] = _executable(target)
        breakpoints = []
        for index, line in enumerate(configuration["lines"]):
            breakpoint = target.BreakpointCreateByLocation(configuration["source"], line)
            locations = []
            for location_index in range(breakpoint.GetNumLocations()):
                location = breakpoint.GetLocationAtIndex(location_index)
                locations.append(_source_location(location.GetAddress().GetLineEntry()))
            report["breakpoints"].append({
                "index": index,
                "id": breakpoint.GetID(),
                "locations": locations,
            })
            breakpoints.append(breakpoint)
        if any(breakpoint.GetNumLocations() == 0 for breakpoint in breakpoints):
            report["fatal_kind"] = "unsupported"
            report["error"] = "The debug information does not resolve each source breakpoint."
            return
        launch = lldb.SBLaunchInfo([])
        launch.SetExecutableFile(target.GetExecutable(), True)
        launch.SetWorkingDirectory(configuration["working_directory"])
        launch.SetLaunchFlags(launch.GetLaunchFlags() & ~lldb.eLaunchFlagDisableASLR)
        error = lldb.SBError()
        process = target.Launch(launch, error)
        if error.Fail() or not process.IsValid():
            report["error"] = error.GetCString() or "LLDB did not launch the fixture."
            report["fatal_kind"] = _launch_failure(report["error"])
            return
        for index, breakpoint in enumerate(breakpoints):
            observation = _capture(process, breakpoint, index)
            report["observations"].append(observation)
            if (observation["state"] != "stopped"
                    or breakpoint.GetID() not in observation["hit_breakpoint_ids"]):
                break
            if index + 1 < len(breakpoints):
                error = process.Continue()
                if error.Fail():
                    report["fatal_kind"] = "harness_error"
                    report["error"] = error.GetCString() or "LLDB cannot continue the fixture."
                    break
    except Exception:
        report["fatal_kind"] = "harness_error"
        report["error"] = traceback.format_exc()
    finally:
        if process is not None and process.IsValid():
            report["inferior_stdout"] = process.GetSTDOUT(1048576) or ""
            report["inferior_stderr"] = process.GetSTDERR(1048576) or ""
            if process.GetState() not in (lldb.eStateExited, lldb.eStateDetached, lldb.eStateInvalid):
                error = process.Kill()
                if error.Fail():
                    report["cleanup_error"] = error.GetCString() or "LLDB cannot terminate the fixture."
        with open(configuration["result"], "w", encoding="utf-8") as stream:
            json.dump(report, stream, indent=2)
        print("COMPILER_LAB_LLDB_RESULT " + json.dumps(report, sort_keys=True))
