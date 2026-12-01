"""Check ABI Cafe 1.1.0 result lists against the single-interface manifest."""

from pathlib import Path


def issue(status, detail, **location):
    return {"status": status, "detail": detail, **location}


def bind_functions(check, prefix, pair, functions):
    # r[impl abi_results.complete_pairs]
    names = check.get("subtest_names")
    checks = check.get("subtest_checks")
    if not isinstance(names, list) or not isinstance(checks, list):
        return issue("incomplete", "Both subtest_names and subtest_checks must be lists", pair=pair)
    if len(names) != len(checks):
        return issue("incomplete", f"{len(names)} names but {len(checks)} results",
                     pair=pair, position=min(len(names), len(checks)) + 1)

    expected = {f"{prefix}::{pair}::{f}": f for f in functions}
    bound = {}
    for position, (name, subtest) in enumerate(zip(names, checks, strict=True), 1):
        if not isinstance(name, str) or name not in expected:
            return issue("incomplete", "Undeclared qualified function name", pair=pair, name=name, position=position)
        function = expected[name]
        if function in bound:
            return issue("incomplete", "Duplicate function name", pair=pair, function=function, position=position)
        result = subtest.get("result") if isinstance(subtest, dict) else None
        # The pinned upstream serializes CheckFailure as its diagnostic string.
        if result != {"Ok": None} and not (
            isinstance(result, dict) and result.keys() == {"Err"}
            and isinstance(result["Err"], str) and result["Err"]
        ):
            return issue("incomplete", "Missing or malformed comparison result",
                         pair=pair, function=function, position=position)
        bound[function] = result
    for function in functions:
        if function not in bound:
            return issue("incomplete", "Missing declared function", pair=pair, function=function)
    return {"status": "complete", "functions": bound}


def check_report(report, manifest):
    # r[impl abi_results.derived_verdict]
    pairs, functions = manifest["pairs"], manifest["functions"]
    interface = Path(manifest["interface"]).stem
    if (not pairs or len(pairs) != len(set(pairs)) or not functions or len(functions) != len(set(functions))
            or manifest["tests"] != [interface]):
        return issue("out-of-profile", "The manifest needs one interface and distinct pairs and functions")
    options = {
        "convention": {"c": "C"}[manifest["convention"]], "repr": {"c": "C"}[manifest["repr"]],
        "val_generator": {"graffiti": "Graffiti"}[manifest["generator"]],
        "val_writer": {"harness": "HarnessCallback"}[manifest["writer"]], "functions": "All",
    }
    prefix = f"{interface}::conv_{manifest['convention']}::repr_{manifest['repr']}"
    if not isinstance(report, dict) or not isinstance(report.get("tests"), list):
        return issue("incomplete", "Missing test list")

    bound = {}
    conflicts = []
    passed = 0
    first_error = None
    for test in report["tests"]:
        if not isinstance(test, dict) or not isinstance(test.get("key"), dict):
            return issue("incomplete", "Missing test key")
        key = test["key"]
        pair = f"{key.get('caller')}_calls_{key.get('callee')}"
        if pair not in pairs or key.get("test") != interface or key.get("options") != options:
            return issue("out-of-profile", "Unexpected pair, interface, or options", pair=pair)
        if pair in bound:
            return issue("incomplete", "Duplicate pair", pair=pair)
        results = test.get("results")
        if not isinstance(results, dict) or results.get("ran_to") != "check" or not isinstance(results.get("check"), dict):
            return issue("incomplete", "Missing check stage or check output", pair=pair)
        if "key" in results and results["key"] != key:
            return issue("out-of-profile", "Result key differs from the test key", pair=pair)
        check = results["check"]
        mapping = bind_functions(check, prefix, pair, functions)
        if mapping["status"] != "complete":
            return mapping
        bound[pair] = mapping["functions"]
        pair_ok = True
        for function, result in bound[pair].items():
            if "Err" in result:
                pair_ok = False
                if first_error is None:
                    first_error = issue("value-error", result["Err"], pair=pair, function=function)
        passed += int(pair_ok)
        if check.get("all_passed") is not pair_ok:
            conflicts.append(f"{pair}.all_passed")
        if "conclusion" in test and test["conclusion"] != ("passed" if pair_ok else "failed"):
            conflicts.append(f"{pair}.conclusion")
    for pair in pairs:
        if pair not in bound:
            return issue("incomplete", "Missing declared pair", pair=pair)

    derived = {"num_tests": len(pairs), "num_passed": passed, "num_failed": len(pairs) - passed,
               "num_busted": 0, "num_skipped": 0}
    summary = report.get("summary")
    for key, expected in derived.items():
        if not isinstance(summary, dict) or type(summary.get(key)) is not int or summary[key] != expected:
            conflicts.append(f"summary.{key}")
    verdict = first_error or (issue("inconsistent-summary", "Aggregate disagrees with the comparison results")
                              if conflicts else {"status": "pass"})
    return {**verdict, "pairs": bound, "derived_summary": derived, "conflicts": conflicts}
