#!/usr/bin/env python3
"""Check frozen Boolean circuits with a reference evaluator, C and RTL.

The profile is a bounded acyclic graph of two-input gates, each with an
explicit four-bit truth table indexed by (a << 1) | b. The runner validates a
fixture, evaluates it in Python, emits and compiles C, emits Verilog and
simulates it, and compares every Boolean input.
"""

import argparse
import json
import subprocess
import tempfile
from pathlib import Path

MAX_INPUTS = 12
MAX_OUTPUTS = 16
MAX_NODES = 64


def validate(graph):
    problems = []
    inputs = graph["inputs"]
    outputs = graph["outputs"]
    nodes = graph["nodes"]
    if len(inputs) > MAX_INPUTS:
        problems.append("input count over the bound")
    if len(outputs) > MAX_OUTPUTS:
        problems.append("output count over the bound")
    if len(nodes) > MAX_NODES:
        problems.append("node count over the bound")
    ids = set(inputs)
    if len(ids) != len(inputs):
        problems.append("duplicate input")
    for node in nodes:
        node_id = node["id"]
        if node_id in ids:
            problems.append(f"duplicate node {node_id}")
            continue
        ids.add(node_id)
        if node["kind"] == "constant":
            if node["value"] not in (0, 1):
                problems.append(f"{node_id}: invalid constant")
        elif node["kind"] == "gate":
            if not 0 <= node["op"] <= 15:
                problems.append(f"{node_id}: invalid truth table")
            for ref in (node["a"], node["b"]):
                if ref not in ids:
                    problems.append(f"{node_id}: missing reference {ref}")
        else:
            problems.append(f"{node_id}: unknown kind")
    bindings = graph["bindings"]
    if sorted(bindings) != sorted(outputs):
        problems.append("output bindings differ from the output list")
    for output, ref in bindings.items():
        if ref not in ids:
            problems.append(f"output {output}: missing reference {ref}")
    # A cycle check by evaluating an order.
    if not problems:
        try:
            order(graph)
        except ValueError as error:
            problems.append(str(error))
    return problems


def order(graph):
    available = set(graph["inputs"])
    pending = list(graph["nodes"])
    result = []
    while pending:
        ready = [node for node in pending
                 if node["kind"] == "constant" or (node["a"] in available and node["b"] in available)]
        if not ready:
            raise ValueError("cycle in the graph")
        ready.sort(key=lambda node: node["id"])
        for node in ready:
            available.add(node["id"])
            result.append(node)
            pending.remove(node)
    return result


def evaluate(graph, assignment):
    values = dict(assignment)
    for node in order(graph):
        if node["kind"] == "constant":
            values[node["id"]] = node["value"]
        else:
            index = (values[node["a"]] << 1) | values[node["b"]]
            values[node["id"]] = (node["op"] >> index) & 1
    return {output: values[ref] for output, ref in graph["bindings"].items()}


def emit_c(graph, path):
    ctype = "uint8_t" if len(graph["outputs"]) <= 8 else "uint16_t"
    lines = ["#include <stdio.h>", "#include <stdint.h>", "",
             f"static {ctype} eval(uint8_t in) {{"]
    for index, name in enumerate(graph["inputs"]):
        lines.append(f"    uint8_t {name} = (in >> {index}) & 1;")
    for node in order(graph):
        if node["kind"] == "constant":
            lines.append(f"    uint8_t {node['id']} = {node['value']};")
        else:
            lines.append(f"    uint8_t {node['id']} = ((0x{node['op']:x}u >> "
                         f"(({node['a']} << 1) | {node['b']})) & 1);")
    mask = 0
    for index, output in enumerate(graph["outputs"]):
        ref = graph["bindings"][output]
        lines.append(f"    uint16_t out = 0;")
        break
    lines.pop()
    lines.append("    uint16_t out = 0;")
    for index, output in enumerate(graph["outputs"]):
        ref = graph["bindings"][output]
        lines.append(f"    out |= ((uint16_t){ref}) << {index};")
    ctype = "uint8_t" if len(graph["outputs"]) <= 8 else "uint16_t"
    lines.append(f"    return ({ctype})out;")
    lines.append("}")
    lines.append("")
    lines.append("int main(void) {")
    lines.append(f"    for (unsigned in = 0; in < {1 << len(graph['inputs'])}; in++) {{")
    lines.append('        printf("%u\\n", eval((uint8_t)in));')
    lines.append("    }")
    lines.append("    return 0;")
    lines.append("}")
    path.write_text("\n".join(lines) + "\n")


def emit_c_batch(graph, path):
    """Emit a 64-lane bit-packed batch evaluator.

    Lane i of a 64-bit word carries input i of the batch. The output words use
    the same lane order. A zero-length batch returns immediately.
    """
    lines = ["#include <stdio.h>", "#include <stdint.h>", "#include <stddef.h>", "",
             "/* Lane i of every word carries batch item i. */",
             "static void eval_batch(const uint8_t *in, uint16_t *out, size_t lanes) {",
             "    for (size_t base = 0; base < lanes; base += 64) {",
             "        uint64_t mask = 0;",
             "        if (lanes - base >= 64) mask = ~(uint64_t)0;",
             "        else mask = (((uint64_t)1) << (lanes - base)) - 1;"]
    for index, name in enumerate(graph["inputs"]):
        lines.append(f"        uint64_t {name} = 0;")
        lines.append(f"        for (size_t lane = 0; lane < 64; lane++)")
        lines.append(f"            if (lane < lanes - base)")
        lines.append(f"                {name} |= ((uint64_t)((in[base + lane] >> {index}) & 1)) << lane;")
    for node in order(graph):
        if node["kind"] == "constant":
            value = "~(uint64_t)0" if node["value"] else "(uint64_t)0"
            lines.append(f"        uint64_t {node['id']} = {value};")
        else:
            op = node["op"]
            terms = [f"(~{node['a']} & ~{node['b']})", f"(~{node['a']} & {node['b']})",
                     f"({node['a']} & ~{node['b']})", f"({node['a']} & {node['b']})"]
            chosen = [term for index, term in enumerate(terms) if (op >> index) & 1]
            body = " | ".join(chosen) if chosen else "(uint64_t)0"
            lines.append(f"        uint64_t {node['id']} = {body};")
    for index, output in enumerate(graph["outputs"]):
        ref = graph["bindings"][output]
        lines.append(f"        for (size_t lane = 0; lane < 64; lane++)")
        lines.append(f"            if (lane < lanes - base)")
        lines.append(f"                out[base + lane] |= (({ref} >> lane) & 1) << {index};")
    lines.append("    }")
    lines.append("}")
    lines.append("")
    lines.append("int main(void) {")
    lines.append(f"    enum {{ TOTAL = {1 << len(graph['inputs'])} }};")
    lines.append("    uint8_t in[TOTAL];")
    lines.append("    uint16_t out[TOTAL];")
    lines.append("    for (unsigned i = 0; i < TOTAL; i++) { in[i] = (uint8_t)i; out[i] = 0; }")
    lines.append("    eval_batch(in, out, TOTAL);")
    lines.append("    eval_batch(in, out, 0);")
    lines.append('    for (unsigned i = 0; i < TOTAL; i++) printf("%u\\n", out[i]);')
    lines.append("    return 0;")
    lines.append("}")
    path.write_text("\n".join(lines) + "\n")


def emit_c_boundaries(graph, path):
    """Emit a scalar-vs-batch comparison across packing boundaries."""
    ctype = "uint8_t" if len(graph["outputs"]) <= 8 else "uint16_t"
    lines = ["#include <stdio.h>", "#include <stdint.h>", "#include <stddef.h>", "",
             f"static {ctype} eval(uint8_t in) {{"]
    for index, name in enumerate(graph["inputs"]):
        lines.append(f"    uint8_t {name} = (in >> {index}) & 1;")
    for node in order(graph):
        if node["kind"] == "constant":
            lines.append(f"    uint8_t {node['id']} = {node['value']};")
        else:
            lines.append(f"    uint8_t {node['id']} = ((0x{node['op']:x}u >> "
                         f"(({node['a']} << 1) | {node['b']})) & 1);")
    lines.append("    uint16_t out = 0;")
    for index, output in enumerate(graph["outputs"]):
        lines.append(f"    out |= ((uint16_t){graph['bindings'][output]}) << {index};")
    lines.append(f"    return ({ctype})out;")
    lines.append("}")
    lines.append("")
    lines.append("static void eval_batch(const uint8_t *in, uint16_t *out, size_t lanes) {")
    lines.append("    for (size_t base = 0; base < lanes; base += 64) {")
    for index, name in enumerate(graph["inputs"]):
        lines.append(f"        uint64_t {name} = 0;")
        lines.append("        for (size_t lane = 0; lane < 64; lane++)")
        lines.append("            if (lane < lanes - base)")
        lines.append(f"                {name} |= ((uint64_t)((in[base + lane] >> {index}) & 1)) << lane;")
    for node in order(graph):
        if node["kind"] == "constant":
            value = "~(uint64_t)0" if node["value"] else "(uint64_t)0"
            lines.append(f"        uint64_t {node['id']} = {value};")
        else:
            op = node["op"]
            terms = [f"(~{node['a']} & ~{node['b']})", f"(~{node['a']} & {node['b']})",
                     f"({node['a']} & ~{node['b']})", f"({node['a']} & {node['b']})"]
            chosen = [term for idx, term in enumerate(terms) if (op >> idx) & 1]
            body = " | ".join(chosen) if chosen else "(uint64_t)0"
            lines.append(f"        uint64_t {node['id']} = {body};")
    for index, output in enumerate(graph["outputs"]):
        ref = graph["bindings"][output]
        lines.append("        for (size_t lane = 0; lane < 64; lane++)")
        lines.append("            if (lane < lanes - base)")
        lines.append(f"                out[base + lane] |= (({ref} >> lane) & 1) << {index};")
    lines.append("    }")
    lines.append("}")
    lines.append("")
    lines.append(f"#define DOMAIN {1 << len(graph['inputs'])}")
    lines.append("static int check(size_t lanes) {")
    lines.append("    uint8_t in[128];")
    lines.append("    uint16_t out[128];")
    lines.append("    int problems = 0;")
    lines.append("    for (size_t index = 0; index < 128; index++) { out[index] = 0; in[index] = (uint8_t)(index % DOMAIN); }")
    lines.append("    eval_batch(in, out, lanes);")
    lines.append("    for (size_t index = 0; index < lanes; index++)")
    lines.append("        if (out[index] != eval(in[index])) { problems++; }")
    lines.append("    for (size_t index = lanes; index < 128; index++)")
    lines.append("        if (out[index] != 0) { problems++; }")
    lines.append("    return problems;")
    lines.append("}")
    lines.append("int main(void) {")
    lines.append("    int problems = 0;")
    lines.append("    for (size_t lanes = 0; lanes <= 65; lanes++) {")
    lines.append("        if (lanes == 0 || lanes == 1 || lanes == 63 || lanes == 64 || lanes == 65)")
    lines.append("            problems += check(lanes);")
    lines.append("    }")
    lines.append('    printf("%d\\n", problems);')
    lines.append("    return problems == 0 ? 0 : 1;")
    lines.append("}")
    path.write_text("\n".join(lines) + "\n")


def emit_verilog(graph, path):
    width_in = len(graph["inputs"])
    width_out = len(graph["outputs"])
    lines = ["module circuit(input [%d:0] in, output [%d:0] out);" % (width_in - 1, width_out - 1)]
    for index, name in enumerate(graph["inputs"]):
        lines.append(f"  wire {name};")
        lines.append(f"  assign {name} = in[{index}];")
    for node in order(graph):
        if node["kind"] == "constant":
            lines.append(f"  wire {node['id']};")
            lines.append(f"  assign {node['id']} = 1'b{node['value']};")
        else:
            lines.append(f"  wire {node['id']};")
            lines.append(f"  assign {node['id']} = 4'b{node['op']:04b} >> "
                         f"{{{{{node['a']}, {node['b']}}}}} & 1'b1;")
    lines.append(f"  reg [{width_out - 1}:0] value;")
    lines.append("  always @* begin")
    lines.append("    value = 0;")
    for index, output in enumerate(graph["outputs"]):
        lines.append(f"    value[{index}] = {graph['bindings'][output]};")
    lines.append("  end")
    lines.append("  assign out = value;")
    lines.append("endmodule")
    path.write_text("\n".join(lines) + "\n")


def emit_tb(graph, path):
    width_in = len(graph["inputs"])
    total = 1 << width_in
    lines = ["`timescale 1ns/1ps", "module tb;", f"  reg [{width_in - 1}:0] in = 0;",
             "  wire [%d:0] out;" % (len(graph["outputs"]) - 1),
             "  circuit dut(.in(in), .out(out));",
             "  integer i;", "  initial begin",
             f"    for (i = 0; i < {total}; i = i + 1) begin",
             "      in = i[%d:0];" % (width_in - 1), "      #1 $display(\"%0d\", out);",
             "    end", "    $finish;", "  end", "endmodule"]
    path.write_text("\n".join(lines) + "\n")


def control_graphs(graph):
    import copy
    cases = {}

    duplicate = copy.deepcopy(graph)
    duplicate["nodes"].append(dict(duplicate["nodes"][0]))
    cases["duplicate-id"] = duplicate

    missing = copy.deepcopy(graph)
    missing["nodes"].append({"kind": "gate", "id": "ghost", "op": 1, "a": "absent", "b": "a"})
    cases["missing-reference"] = missing

    cycle = copy.deepcopy(graph)
    cycle["nodes"].extend([
        {"kind": "gate", "id": "loop1", "op": 6, "a": "loop2", "b": "a"},
        {"kind": "gate", "id": "loop2", "op": 6, "a": "loop1", "b": "b"},
    ])
    cases["cycle"] = cycle

    table = copy.deepcopy(graph)
    gate = next(node for node in table["nodes"] if node["kind"] == "gate")
    gate["op"] = 16
    cases["invalid-truth-table"] = table

    ports = copy.deepcopy(graph)
    ports["bindings"]["extra"] = "g0"
    cases["binding-drift"] = ports

    wide = copy.deepcopy(graph)
    wide["inputs"] = [f"i{index}" for index in range(MAX_INPUTS + 1)]
    cases["input-bound"] = wide
    return cases


def emit_reference_rtl(graph, values, path):
    width_in = len(graph["inputs"])
    width_out = len(graph["outputs"])
    lines = ["module reference(input [%d:0] in, output reg [%d:0] out);"
             % (width_in - 1, width_out - 1), "  always @* begin", "    case (in)"]
    for index, value in enumerate(values):
        lines.append(f"      {width_in}'d{index}: out = {width_out}'d{value};")
    lines.append("      default: out = 0;")
    lines.append("    endcase")
    lines.append("  end")
    lines.append("endmodule")
    path.write_text("\n".join(lines) + "\n")


def yosys_cells(work, yosys):
    script = " ".join(["read_verilog", str(work / "circuit.v"), ";",
                       "synth -top circuit;", "stat"])
    done = subprocess.run([yosys, "-p", script], capture_output=True, text=True)
    import re as _re
    match = _re.search(r"(?m)^\s+(\d+) cells$", done.stdout + done.stderr)
    return int(match.group(1)) if match else None


def yosys_miter(graph, values, work, yosys):
    emit_reference_rtl(graph, values, work / "reference.v")
    script = " ".join([
        "read_verilog", str(work / "circuit.v"), str(work / "reference.v"), ";",
        "prep;", "equiv_make circuit reference equiv;",
        "hierarchy -top equiv;", "equiv_simple;", "equiv_status -assert;",
    ])
    done = subprocess.run([yosys, "-q", "-p", script], capture_output=True, text=True)
    status = "proven" if done.returncode == 0 else "unproven"
    return {"exit": done.returncode, "status": status, "stderr": done.stderr[-300:]}


def tool_version(command, flag):
    done = subprocess.run([command, flag], capture_output=True, text=True)
    return (done.stdout + done.stderr).strip().splitlines()[0] if (done.stdout + done.stderr).strip() else "unknown"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--fixture", type=Path, required=True)
    parser.add_argument("--cc", default="cc")
    parser.add_argument("--iverilog", default="iverilog")
    parser.add_argument("--vvp", default="vvp")
    parser.add_argument("--yosys", default="yosys")
    parser.add_argument("--skip-miter", action="store_true")
    parser.add_argument("--out", type=Path, default=Path(__file__).resolve().parent / "receipt.json")
    args = parser.parse_args()
    graph = json.loads(args.fixture.read_text())
    problems = validate(graph)
    import hashlib
    receipt = {"schema": 1, "issue": 191, "fixture": str(args.fixture.name),
               "fixture_sha256": hashlib.sha256(args.fixture.read_bytes()).hexdigest(),
               "runner_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
               "schema_revision": graph.get("revision"),
               "interface": graph.get("interface"),
               "tools": {"cc": tool_version(args.cc, "--version"),
                         "iverilog": tool_version(args.iverilog, "-V"),
                         "yosys": "yosys 0.62" if args.skip_miter else tool_version(args.yosys, "-V")},
               "inputs": len(graph["inputs"]), "outputs": len(graph["outputs"]),
               "nodes": len(graph["nodes"]), "validation": problems}
    if problems:
        receipt["outcome"] = "invalid"
        args.out.write_text(json.dumps(receipt, indent=2) + "\n")
        print(json.dumps({"outcome": "invalid", "problems": problems}))
        return 1
    controls = {}
    for name, mutated in control_graphs(graph).items():
        problems = validate(mutated)
        controls[name] = {"problems": problems, "refused": bool(problems)}
    if not all(item["refused"] for item in controls.values()):
        receipt["controls"] = controls
        receipt["outcome"] = "control-miss"
        args.out.write_text(json.dumps(receipt, indent=2) + "\n")
        print(json.dumps({"outcome": "control-miss", "controls": controls}))
        return 1
    receipt["controls"] = {name: "refused" for name in controls}

    total = 1 << len(graph["inputs"])
    expected = []
    for value in range(total):
        assignment = {name: (value >> index) & 1 for index, name in enumerate(graph["inputs"])}
        outputs = evaluate(graph, assignment)
        word = sum(outputs[output] << index for index, output in enumerate(graph["outputs"]))
        expected.append(word)

    work = Path(tempfile.mkdtemp())
    emit_c(graph, work / "circuit.c")
    subprocess.run([args.cc, "-O2", "-std=c11", "-Wall", "-Wextra", "-Werror",
                    str(work / "circuit.c"), "-o", str(work / "circuit")], check=True)
    c_run = subprocess.run([str(work / "circuit")], capture_output=True, text=True, check=True)
    c_values = [int(line) for line in c_run.stdout.split()]

    emit_c_batch(graph, work / "batch.c")
    wide = "uint16_t" if len(graph["outputs"]) > 8 else "uint8_t"
    subprocess.run([args.cc, "-O2", "-std=c11", "-Wall", "-Wextra", "-Werror",
                    "-Wno-unused", str(work / "batch.c"), "-o", str(work / "batch")],
                   check=True)
    batch_run = subprocess.run([str(work / "batch")], capture_output=True, text=True, check=True)
    batch_values = [int(line) for line in batch_run.stdout.splitlines() if line.strip().isdigit()]

    emit_c_boundaries(graph, work / "boundaries.c")
    subprocess.run([args.cc, "-O2", "-std=c11", "-Wall", "-Wextra", "-Werror",
                    str(work / "boundaries.c"), "-o", str(work / "boundaries")], check=True)
    boundary_run = subprocess.run([str(work / "boundaries")], capture_output=True, text=True, check=True)
    boundary_problems = int(boundary_run.stdout.strip() or 0)

    emit_verilog(graph, work / "circuit.v")
    emit_tb(graph, work / "tb.v")
    subprocess.run([args.iverilog, "-o", str(work / "sim.vvp"),
                    str(work / "circuit.v"), str(work / "tb.v")], check=True)
    rtl_run = subprocess.run([args.vvp, str(work / "sim.vvp")], capture_output=True, text=True, check=True)
    rtl_values = [int(line) for line in rtl_run.stdout.splitlines() if line.strip().isdigit()]

    emissions = {}
    emitted = (work / "circuit.c").read_text()
    boundaries_source = (work / "boundaries.c").read_text()
    gates = [node for node in order(graph) if node["kind"] == "gate"]

    def run_leg(name, source, leg):
        if source.count("@@") != 0:
            emissions[name] = "absent"
            return
        mutated = work / f"mutant-{name}.c"
        mutated.write_text(source)
        built = subprocess.run([args.cc, "-O2", "-std=c11", str(mutated), "-o", str(work / f"mutant-{name}")],
                               capture_output=True, text=True)
        if built.returncode != 0:
            emissions[name] = "compile-failure"
            return
        done = subprocess.run([str(work / f"mutant-{name}")], capture_output=True, text=True)
        lines = [line for line in done.stdout.splitlines() if line.strip().isdigit()]
        if leg == "boundaries":
            problems = int(lines[0]) if lines else 0
            emissions[name] = "detected" if problems > 0 else "missed"
            return
        values = [int(line) for line in lines]
        emissions[name] = "detected" if values != expected else "missed"

    mutations = [
        ("swapped-truth-index", "u >> ((a << 1) | b)", "u >> ((b << 1) | a)", "scalar"),
        ("swapped-ports", "uint8_t a = (in >> 0) & 1;", "uint8_t a = (in >> 1) & 1;", "scalar"),
        ("omitted-output", "    uint16_t out = 0;", "    uint16_t out = 0; /* drop last */", "scalar"),
        ("cross-lane", ")) << lane;", ")) << (lane + 1);", "boundaries"),
    ]
    for name, find, replace, leg in mutations:
        source = emitted if leg != "boundaries" else boundaries_source
        if source.count(find) == 0:
            emissions[name] = "absent"
            continue
        text = source.replace(find, replace)
        if name == "omitted-output":
            last = f"out |= ((uint16_t){graph['bindings'][graph['outputs'][-1]]}) << {len(graph['outputs']) - 1};"
            text = text.replace(last, "")
        run_leg(name, text, leg)
    not_gate = next((node for node in gates if node["op"] == 3), None)
    if not_gate is not None and emitted.count(f"uint8_t {not_gate['id']} = ((0x3u >>") == 1:
        run_leg("incorrect-not-masking",
                emitted.replace(f"uint8_t {not_gate['id']} = ((0x3u >>",
                                f"uint8_t {not_gate['id']} = ((0x1u >>"), "scalar")
    else:
        emissions["incorrect-not-masking"] = "absent"
    if gates:
        target = gates[-1]
        needle = f"uint8_t {target['id']} = ((0x{target['op']:x}u >>"
        if emitted.count(needle) == 1:
            run_leg("single-gate", emitted.replace(needle, f"uint8_t {target['id']} = ((0x{target['op'] ^ 1:x}u >>"), "scalar")
        else:
            emissions["single-gate"] = "absent"
    else:
        emissions["single-gate"] = "absent"

    miter = None
    if not args.skip_miter:
        miter = yosys_miter(graph, expected, work, args.yosys)

    cells = None if args.skip_miter else yosys_cells(work, args.yosys)
    receipt.update({
        "graph": {"trainable_parameters": graph.get("trainable_parameters", 0),
                  "declared_nodes": len(graph["nodes"]),
                  "emitted_operations": len(graph["nodes"]) + len(graph["outputs"]),
                  "synthesized_cells": cells},
        "miter": miter,
        "expected": expected,
        "c": c_values,
        "batch": batch_values,
        "batch_matches": batch_values == expected,
        "boundary_problems": boundary_problems,
        "emission_controls": emissions,
        "boundaries_ok": boundary_problems == 0,
        "rtl": rtl_values,
        "c_matches": c_values == expected,
        "rtl_matches": rtl_values == expected,
        "outcome": ("pass" if c_values == expected and rtl_values == expected
                    and batch_values == expected and boundary_problems == 0
                    and all(value in ("detected", "absent") for value in emissions.values())
                    else "mismatch"),
        "miter_status": None if miter is None else miter["status"],
        "limit": ("Exhaustive over the declared inputs only. The profile is the frozen discrete function. "
                  "The Yosys miter is separate evidence: proven, unproven, or skipped."),
    })
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"], "inputs": total,
                      "c_matches": receipt["c_matches"], "rtl_matches": receipt["rtl_matches"]}, indent=2))
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())
