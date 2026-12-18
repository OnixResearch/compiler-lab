#!/usr/bin/env python3
"""Compile the retained exact-artifact support against the pinned current model."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--model', type=Path, required=True)
parser.add_argument('--source', type=Path, required=True)
parser.add_argument('--out', type=Path, required=True)
args = parser.parse_args()
model = args.model.resolve()
out = args.out.resolve()
project = out / 'source'
shutil.copytree(args.source, project)
evidence = out / 'evidence'
evidence.mkdir()
identities = json.loads((model / 'identities.json').read_text())
library = project / '.lake/build/lib/lean'
library.mkdir(parents=True)


for dependency in [model / 'model/.lake/build/lib/lean', Path(identities['sail_library_lean_path'])]:
    for path in dependency.iterdir():
        os.symlink(path, library / path.name)
sources = {'.'.join(path.relative_to(project).with_suffix('').parts): path
           for path in sorted(project.rglob('*.lean')) if '.lake' not in path.parts}
imports = {name: [item for item in re.findall(r'^import\s+(\S+)', path.read_text(), re.M)
                  if item in sources] for name, path in sources.items()}
order = []
visited = set()
active = set()


def visit(name):
    if name in visited:
        return
    if name in active:
        raise RuntimeError(f'Import cycle: {name}')
    active.add(name)
    for dependency in imports[name]:
        visit(dependency)
    active.remove(name)
    visited.add(name)
    order.append(name)


visit('CaptureTheorem')
lean = (model / 'bin/lean').resolve()
environment = dict(os.environ)
environment['LEAN_PATH'] = str(library)
environment['LEAN_SYSROOT'] = str(lean.parent.parent)
environment['LEAN_ABORT_ON_PANIC'] = '1'
environment.pop('LEAN_TOOLCHAIN', None)
environment.pop('ELAN_TOOLCHAIN', None)
records = []
for name in order:
    source = sources[name]
    target = library / (name.replace('.', '/') + '.olean')
    target.parent.mkdir(parents=True, exist_ok=True)
    command = [str(lean), '-j1', '-s400000', '-R', str(project), '-o', str(target), str(source)]
    started = time.monotonic()
    with (evidence / 'proof-compile.log').open('a') as log:
        log.write(json.dumps(command) + '\n')
        log.flush()
        result = subprocess.run(command, cwd=project, env=environment, stdout=log, stderr=subprocess.STDOUT)
    record = {'module': name, 'command': command, 'exit': result.returncode,
              'elapsed_seconds': time.monotonic() - started,
              'source_sha256': hashlib.sha256(source.read_bytes()).hexdigest()}
    if result.returncode == 0:
        record['olean_sha256'] = hashlib.sha256(target.read_bytes()).hexdigest()
    records.append(record)
    (evidence / 'proof-compile.json').write_text(json.dumps(records, indent=2) + '\n')
    print(json.dumps(record), flush=True)
    if result.returncode:
        raise SystemExit(result.returncode)
(out / 'lib').mkdir()
os.symlink(library, out / 'lib/lean')
(out / 'bin').mkdir()
os.symlink(model / 'bin/lean', out / 'bin/lean')
shutil.copyfile(model / 'pins.json', out / 'pins.json')
shutil.copyfile(model / 'identities.json', out / 'model-identities.json')
summary = {'schema': 1, 'model_root': str(model), 'model': str(model / 'model'),
           'model_lean_library': str(model / 'model/.lake/build/lib/lean'),
           'sail_lean_library': identities['sail_library_lean_path'],
           'toolchain': 'leanprover/lean4:v4.29.0', 'root_module': 'CaptureTheorem',
           'theorem_root': 'CompilerLabCurrent.captured_correct',
           'compiled_proof_modules': len(records), 'artifact_admitted': False,
           'sources': {name: hashlib.sha256(path.read_bytes()).hexdigest() for name, path in sources.items()}}
(out / 'current-proofs.json').write_text(json.dumps(summary, indent=2) + '\n')
