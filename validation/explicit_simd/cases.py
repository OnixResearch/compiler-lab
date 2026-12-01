"""Version 1 codec, stable generator, and scalar lane model."""

import json
import struct

WORD = (1 << 32) - 1
SIGN = 1 << 31
ARITY = {'add': 2, 'xor': 2, 'lt_s': 2, 'bitselect': 3, 'shuffle': 2}


def integer(value, low, high):
    return type(value) is int and low <= value <= high


def validate(case):
    if type(case) is not dict or case.keys() != {'profile', 'version', 'seed', 'size', 'inputs', 'steps'}:
        raise ValueError('invalid case fields')
    if case['profile'] != 'i32x4' or not integer(case['version'], 1, 1):
        raise ValueError('invalid profile or version')
    if not integer(case['seed'], 0, (1 << 64) - 1) or not integer(case['size'], 1, 32):
        raise ValueError('invalid seed or size')
    rows, steps = case['inputs'], case['steps']
    if type(rows) is not list or not 1 <= len(rows) <= 32:
        raise ValueError('invalid input count')
    for pair in rows:
        if type(pair) is not list or len(pair) != 2 or any(
            type(vector) is not list or len(vector) != 4 or
            not all(integer(word, 0, WORD) for word in vector) for vector in pair
        ):
            raise ValueError('invalid i32x4 input pair')
    if type(steps) is not list or len(steps) != case['size']:
        raise ValueError('invalid step count')
    for i, step in enumerate(steps):
        if type(step) is not dict or type(step.get('op')) is not str or step['op'] not in ARITY:
            raise ValueError(f'invalid operation at step {i}')
        op = step['op']
        required = {'op', 'args', 'lanes'} if op == 'shuffle' else {'op', 'args'}
        if step.keys() != required:
            raise ValueError(f'invalid fields at step {i}')
        args = step['args']
        if type(args) is not list or len(args) != ARITY[op] or not all(integer(a, 0, i + 1) for a in args):
            raise ValueError(f'invalid reference at step {i}')
        if op == 'shuffle':
            lanes = step['lanes']
            if type(lanes) is not list or len(lanes) != 4 or not all(integer(n, 0, 7) for n in lanes):
                raise ValueError(f'invalid selector at step {i}')
    return case


def unique_fields(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f'duplicate field {key}')
        result[key] = value
    return result


def load(path):
    return validate(json.loads(path.read_bytes(), object_pairs_hook=unique_fields))


def encode(case):
    return (json.dumps(validate(case), sort_keys=True, separators=(',', ':')) + '\n').encode()


def generate(seed, size, rows):
    if not integer(seed, 0, (1 << 64) - 1) or not integer(size, 1, 32) or not integer(rows, 1, 32):
        raise ValueError('seed, size, or row count is out of range')
    state = seed

    def word():
        # SplitMix64. The case version fixes the draw order and truncation.
        mask = (1 << 64) - 1
        nonlocal state
        state = (state + 0x9e3779b97f4a7c15) & mask
        z = (state ^ (state >> 30)) * 0xbf58476d1ce4e5b9 & mask
        z = (z ^ (z >> 27)) * 0x94d049bb133111eb & mask
        return (z ^ (z >> 31)) & WORD

    inputs = [
        [[0, 1, 2, 3], [4, 5, 6, 7]],
        [[WORD, SIGN, SIGN - 1, 0x55aa55aa], [1, SIGN - 1, SIGN, 0xaa55aa55]],
    ][:rows]
    inputs.extend([[word() for _ in range(4)], [word() for _ in range(4)]] for _ in range(rows - len(inputs)))
    steps = []
    cycle = ('shuffle', 'add', 'xor', 'lt_s', 'bitselect')
    for i in range(size):
        op = cycle[i % len(cycle)]
        args = [word() % (i + 2) for _ in range(ARITY[op])]
        if i < 4:
            args = [0, 1]
        if i == 4:
            args = [0, 1, 0]
        step = {'op': op, 'args': args}
        if op == 'shuffle':
            step['lanes'] = [7, 0, 7, 4] if i == 0 else [word() % 8 for _ in range(4)]
        steps.append(step)
    return validate({'profile': 'i32x4', 'version': 1, 'seed': seed, 'size': size, 'inputs': inputs, 'steps': steps})


def raw_inputs(case):
    return b''.join(struct.pack('<4I', *vec) for row in case['inputs'] for vec in row)


def evaluate(case):
    validate(case)
    observations = []
    for pair in case['inputs']:
        values = list(pair)
        for step in case['steps']:
            op = step['op']
            a, b, *m = [values[ref] for ref in step['args']]
            if op == 'shuffle':
                result = [a[n] if n < 4 else b[n - 4] for n in step['lanes']]
            else:
                result = []
                for lane, (x, y) in enumerate(zip(a, b)):
                    if op == 'add':
                        z = (x + y) & WORD
                    elif op == 'xor':
                        z = x ^ y
                    elif op == 'lt_s':
                        z = WORD if (x ^ SIGN) < (y ^ SIGN) else 0
                    else:
                        mask = m[0][lane]
                        z = (x & mask) | (y & (WORD ^ mask))
                    result.append(z)
            values.append(result)
        observations.append(values[2:])
    return observations


def decode(case, raw):
    width = len(case['steps'])
    rows = len(case['inputs'])
    if len(raw) != width * rows * 16:
        raise ValueError('incomplete or excess lane output')
    vectors = [list(v) for v in struct.iter_unpack('<4I', raw)]
    return [vectors[start:start + width] for start in range(0, len(vectors), width)]


def compare(case, observed):
    expected = evaluate(case)
    if type(observed) is not list or len(observed) != len(expected) or any(
        type(row) is not list or len(row) != len(case['steps']) or any(
            type(vector) is not list or len(vector) != 4 or not all(integer(w, 0, WORD) for w in vector)
            for vector in row
        ) for row in observed
    ):
        raise ValueError('invalid observation shape')
    for r, row in enumerate(expected):
        for s, vector in enumerate(row):
            for lane, word in enumerate(vector):
                actual = observed[r][s][lane]
                if actual != word:
                    return {'row': r, 'step': s, 'operation': case['steps'][s]['op'], 'lane': lane,
                            'expected': word, 'actual': actual}
    return None
