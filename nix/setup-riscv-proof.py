#!/usr/bin/env python3
"""Build pinned current-Sail model and proof support, not a case admission."""
import argparse
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
PINS = ROOT / 'src/validation/riscv_proof/pins.json'
PROOFS = ROOT / 'src/validation/riscv_proof/current'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--state', type=Path, required=True)
    parser.add_argument('--evaluate', action='store_true',
                        help='Print the canonical proof-library output path without a build')
    parser.add_argument('--offline', action='store_true', help='Disable network access in Nix')
    args = parser.parse_args()
    state = args.state.resolve()
    state.mkdir(parents=True, exist_ok=True)
    recipe = ROOT / 'nix/riscv-proof-current/proof-library.nix'
    expression = state / 'riscv-proof.nix'
    expression.write_text(
        f'{{ pinsFile, proofsDir }}: import (builtins.toPath {json.dumps(str(recipe))}) '
        '{ inherit pinsFile proofsDir; }'
    )
    arguments = {'pinsFile': str(PINS), 'proofsDir': str(PROOFS)}
    invocation = (
        f'(import {json.dumps(str(expression))} '
        f'(builtins.fromJSON {json.dumps(json.dumps(arguments))}))'
    )
    command = [
        'nix', 'eval' if args.evaluate else 'build', '--impure',
        *(['--raw'] if args.evaluate else ['--json', '--out-link', str(state / 'result')]),
        *(['--offline'] if args.offline else []),
        '--expr', invocation + ('.outPath' if args.evaluate else ''),
        '--option', 'builders', '', '--option', 'max-jobs', '1', '--cores', '1',
    ]
    environment = dict(os.environ)
    environment['XDG_CACHE_HOME'] = str(state / 'cache')
    (state / 'command.json').write_text(json.dumps(command, indent=2) + '\n')
    with (state / 'build.stderr').open('w') as errors:
        result = subprocess.run(command, env=environment, stdout=subprocess.PIPE,
                                stderr=errors, text=True)
    (state / 'build.stdout').write_text(result.stdout)
    if result.returncode:
        raise SystemExit(f'The current-Sail proof-library build failed. Read {state / "build.stderr"}')
    if args.evaluate:
        print(result.stdout.strip())
        return
    products = json.loads(result.stdout)
    root = Path(products[0]['outputs']['out'])
    support = json.loads((root / 'current-proofs.json').read_text())
    receipt = {
        'schema': 1, 'outcome': 'proof_support_built_not_admitted', 'root': str(root),
        'model_root': support['model_root'], 'model': support['model'],
        'lean': str(root / 'bin/lean'), 'lean_path': str(root / 'lib/lean'),
        'proof_bundle': str(root / 'source'), 'toolchain': support['toolchain'],
        'compiled_proof_modules': support['compiled_proof_modules'],
        'pins': json.loads(PINS.read_text()), 'artifact_theorem': False,
    }
    (state / 'setup.json').write_text(json.dumps(receipt, indent=2) + '\n')
    print(root)


if __name__ == '__main__':
    main()
