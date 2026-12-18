#!/usr/bin/env python3
"""Generate the complete executable model from pinned Sail sources."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
for name in ['source', 'sail', 'library', 'config', 'output', 'evidence']:
    parser.add_argument('--' + name, required=True, type=Path)
args = parser.parse_args()
args.output.mkdir(parents=True, exist_ok=True)
args.evidence.mkdir(parents=True, exist_ok=True)
command = [
    str(args.sail), '--strict-var', '--strict-bitvector', '--strict-exponentials',
    '--require-version', (args.source / 'cmake/sail_required_version.txt').read_text().strip(),
    '--memo-z3-path', str(args.evidence / 'sail_smt_cache'),
    '--config', str(args.config),
    '--lean', '--lean-noncomputable', '--memo-z3', '--lean-output-dir', str(args.output),
    '--lean-force-output', '--lean-lib-path', str(args.library),
    '--lean-non-beq-type', 'instruction', '--lean-non-beq-type', 'instr_info',
    '--lean-non-beq-type', 'HartState', '--lean-non-beq-type', 'ExecutionResult',
    '--lean-non-beq-type', 'Step',
    '--lean-import-file', '../handwritten_support/RiscvExtrasExecutable.lean',
    '-o', 'Lean_RV64D_executable', '--all-modules', 'riscv.sail_project',
]
(args.evidence / 'generate-command.json').write_text(json.dumps(command, indent=2) + '\n')
with (args.evidence / 'generate.stdout').open('w') as out, (args.evidence / 'generate.stderr').open('w') as err:
    result = subprocess.run(command, cwd=args.source / 'model', stdout=out, stderr=err)
(args.evidence / 'generate-result.json').write_text(json.dumps({'exit': result.returncode}) + '\n')
if result.returncode:
    raise SystemExit(result.returncode)
project = args.output / 'Lean_RV64D_executable'
manifest = {str(path.relative_to(project)): hashlib.sha256(path.read_bytes()).hexdigest()
            for path in sorted(project.rglob('*.lean'))}
(args.evidence / 'generated-source-sha256.json').write_text(json.dumps(manifest, indent=2) + '\n')
