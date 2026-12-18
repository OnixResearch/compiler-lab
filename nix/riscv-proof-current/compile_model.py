#!/usr/bin/env python3
"""Compile each generated Lean module in dependency order."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--project', required=True, type=Path)
parser.add_argument('--lean', required=True, type=Path)
parser.add_argument('--library', required=True, type=Path)
parser.add_argument('--evidence', required=True, type=Path)
parser.add_argument('--module', default='LeanRV64DExecutable')
args = parser.parse_args()
project = args.project.resolve()
lean = args.lean.resolve()
output = project / '.lake/build/lib/lean'
output.mkdir(parents=True, exist_ok=True)
args.evidence.mkdir(parents=True, exist_ok=True)
sources = {'.'.join(path.relative_to(project).with_suffix('').parts): path
           for path in sorted(project.rglob('*.lean')) if '.lake' not in path.parts}
imports = {name: [item for item in re.findall(r'^import\s+(\S+)', path.read_text(), re.M)
                  if item in sources] for name, path in sources.items()}
order = []
active = set()
visited = set()


def visit(name):
    if name in visited:
        return
    if name in active:
        raise RuntimeError(f'Import cycle at {name}')
    active.add(name)
    for dependency in imports[name]:
        visit(dependency)
    active.remove(name)
    visited.add(name)
    order.append(name)


visit(args.module)
environment = dict(os.environ)
environment['LEAN_PATH'] = os.pathsep.join(map(str, [output, args.library.resolve()]))
environment['LEAN_SYSROOT'] = str(lean.parent.parent)
environment['LEAN_ABORT_ON_PANIC'] = '1'
environment.pop('LEAN_TOOLCHAIN', None)
environment.pop('ELAN_TOOLCHAIN', None)
records = []
for index, name in enumerate(order):
    source = sources[name]
    target = output / (name.replace('.', '/') + '.olean')
    target.parent.mkdir(parents=True, exist_ok=True)
    command = [str(lean), '-j1', '-s400000', '-R', str(project), '-o', str(target), str(source)]
    started = time.monotonic()
    with (args.evidence / 'compile-model.log').open('a') as log:
        log.write(json.dumps(command) + '\n')
        log.flush()
        result = subprocess.run(command, cwd=project, env=environment, stdout=log, stderr=subprocess.STDOUT)
    record = {'module': name, 'command': command, 'exit': result.returncode,
              'seconds': time.monotonic() - started,
              'source_sha256': hashlib.sha256(source.read_bytes()).hexdigest()}
    if result.returncode == 0:
        record['olean_sha256'] = hashlib.sha256(target.read_bytes()).hexdigest()
    records.append(record)
    (args.evidence / 'compile-model.json').write_text(json.dumps(records, indent=2) + '\n')
    print(f'[{index + 1}/{len(order)}] {name}: {result.returncode}', flush=True)
    if result.returncode:
        raise SystemExit(result.returncode)
