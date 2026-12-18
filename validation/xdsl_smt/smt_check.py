#!/usr/bin/env python3
"""Check one SMT-LIB script with the pinned z3 Python package."""

import sys

from z3 import Solver, parse_smt2_string, sat

text = sys.stdin.read()
solver = Solver()
solver.add(parse_smt2_string(text))
result = solver.check()
print(result)
if result == sat:
    print(solver.model())
