"""Shrink a retained numerical failure and replay each accepted witness."""

from copy import deepcopy
import json
from pathlib import Path
import shutil
import tempfile

import cases
from run import artifacts, capture, put, replay, sha


def witness(receipt, backend, step_ids):
    results = receipt['results']
    native = backend in ('optimized', 'scalar')
    if native:
        result = results['native'].get('semantics', {}).get(backend, {})
    else:
        result = results[backend]
    if result.get('status') != ('wrong_words' if native else 'wrong_lanes'):
        return None
    fault = result['failure']
    signature = {'backend': backend, 'class': result['status'], 'step': step_ids[fault['step']],
                 'operation': fault['operation'], 'lane': fault['lane']}
    if native:
        loop = next((loop for loop in results['native']['loops'] if loop['step'] == fault['step']), None)
        if not loop or not loop['exact_loop_predicate']:
            return None
        if backend == 'optimized' and results['native']['semantics']['scalar']['status'] != 'match':
            return None
        signature.update(region=fault['region'], exact_loop=True)
        if fault['region'] == 'suffix':
            signature['prefix'] = fault['prefix']
    return signature


def dependencies(case, step):
    live = {step}
    pending = [step]
    while pending:
        for arg in case['steps'][pending.pop()]['args']:
            if arg >= 2 and arg - 2 not in live:
                live.add(arg - 2)
                pending.append(arg - 2)
    return live


def select_steps(case, order):
    remap = {0: 0, 1: 1, **{old + 2: new + 2 for new, old in enumerate(order)}}
    if any(arg not in remap for i in order for arg in case['steps'][i]['args']):
        return None
    out = deepcopy(case)
    out['steps'] = [dict(case['steps'][i], args=[remap[r] for r in case['steps'][i]['args']]) for i in order]
    out['size'] = len(order)
    return cases.validate(out)


def candidates(case, ids, failing_id):
    failing = ids.index(failing_id)
    keep = sorted(dependencies(case, failing))
    if len(keep) < len(ids):
        yield select_steps(case, keep), [ids[i] for i in keep]
    for i in range(len(ids) - 1, -1, -1):
        if i in keep:
            continue
        order = [j for j in range(len(ids)) if i != j]
        candidate = select_steps(case, order)
        if candidate is not None:
            yield candidate, [ids[j] for j in order]
    if len(case['inputs']) > 1:
        for i in range(len(case['inputs'])):
            out = deepcopy(case)
            del out['inputs'][i]
            yield out, ids
    values = (0, 1, cases.SIGN, cases.WORD)
    for i, pair in enumerate(case['inputs']):
        for j, vector in enumerate(pair):
            for k, word in enumerate(vector):
                for simpler in values[:values.index(word)] if word in values else values:
                    out = deepcopy(case)
                    out['inputs'][i][j][k] = simpler
                    yield out, ids
    for i, step in enumerate(case['steps']):
        if step['op'] == 'shuffle':
            for j, sel in enumerate(step['lanes']):
                for smaller in range(sel):
                    out = deepcopy(case)
                    out['steps'][i]['lanes'][j] = smaller
                    yield out, ids


def reduce_bundle(source, dest, backend, budget):
    if dest.exists() or dest.is_symlink():
        raise ValueError('reduced bundle must use a new path')
    if not 1 <= budget <= 4096:
        raise ValueError('reduction budget must be between 1 and 4096')
    original = replay(source)
    case = cases.load(source / 'case.json')
    ids = list(range(case['size']))
    predicate = witness(original, backend, ids)
    if predicate is None:
        raise ValueError('no numerical failure with the selected backend and loop evidence')
    tools = original['tools']
    best = source
    tries = 0
    seen = {cases.encode(case)}
    with tempfile.TemporaryDirectory(prefix='explicit-simd-reduce-') as tmp:
        while tries < budget:
            for candidate, new_ids in candidates(case, ids, predicate['step']):
                encoded = cases.encode(candidate)
                if encoded in seen:
                    continue
                if tries >= budget:
                    break
                seen.add(encoded)
                tries += 1
                trial = Path(tmp) / str(tries)
                receipt = capture(trial, candidate, original['control'], tools['driver']['requested'],
                                  tools['clang']['requested'], original['timeout'])
                if receipt['tools'] != tools or receipt['host'] != original['host']:
                    raise ValueError('identity_drift: reduction tool or host identity changed')
                if witness(receipt, backend, new_ids) != predicate:
                    continue
                try:
                    repeated = replay(trial)
                except ValueError:
                    continue
                if witness(repeated, backend, new_ids) == predicate:
                    case, ids, best = candidate, new_ids, trial
                    break
            else:
                break
        shutil.copytree(best, dest)
    result = json.loads((dest / 'receipt.json').read_bytes())
    put(dest / 'reduction.json', {'original_receipt_sha256': sha(source / 'receipt.json'),
                                'predicate': predicate, 'step_ids': ids, 'attempts': tries,
                                'changed': best != source})
    result['artifacts'] = artifacts(dest)
    put(dest / 'receipt.json', result)
    return replay(dest)
