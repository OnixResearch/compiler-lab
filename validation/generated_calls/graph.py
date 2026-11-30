"""Saved call-abi-v1 programs and their independent interpreter."""
import random

TARGET = 'aarch64-apple-darwin'
MASK = (1 << 64) - 1
WIDTH = {'u64': 1, 'Pair': 2, 'Triple': 3}


def require(ok, detail):
    if not ok:
        raise ValueError(detail)


def word(x):
    return type(x) is int and 0 <= x <= MASK


def validate(case):
    require(case['schema'] == 'call-abi-v1' and case['generator'] == 1
            and case['target'] == TARGET and case['entry'] == 0 and word(case['seed']), 'case header')
    nodes = case['nodes']
    require(2 <= len(nodes) <= 8, 'node budget')
    depths = {0: 0}
    for i, node in enumerate(nodes):
        require(i in depths and depths[i] <= 4, f'node {i}: reachability/depth')
        params, ret = node['params'], node['ret']
        require(len(params) <= 12 and all(t in WIDTH for t in [*params, ret]), f'node {i}: signature')
        require(len(node['calls']) <= 2, f'node {i}: call budget')
        types = list(params)
        ops = 0

        def expr(e, where):
            nonlocal ops
            require(isinstance(e, list) and len(e) > 0, where)
            op, *args = e
            if op == 'const':
                require(len(args) == 1 and word(args[0]), where)
                return 'u64'
            if op in ('ref', 'field'):
                require(len(args) == (1 if op == 'ref' else 2) and type(args[0]) is int
                        and 0 <= args[0] < len(types), where)
                t = types[args[0]]
                if op == 'ref':
                    return t
                require(t != 'u64' and type(args[1]) is int and 0 <= args[1] < WIDTH[t], where)
                return 'u64'
            if op in ('add', 'xor', 'rot'):
                ops += 1
                require(ops <= 32, f'node {i}: operation budget')
                require(len(args) == 2 and all(expr(a, where) == 'u64' for a in args), where)
                return 'u64'
            require(op in ('Pair', 'Triple') and len(args) == WIDTH[op]
                    and all(expr(a, where) == 'u64' for a in args), where)
            return op

        for j, call in enumerate(node['calls']):
            where = f'edge {i}:{j}'
            target, args = call['target'], call['args']
            require(type(target) is int and i < target < len(nodes), where + ': target')
            signature = nodes[target]['params']
            require(len(args) == len(signature), where + ': arity')
            require([expr(a, where) for a in args] == signature, where + ': types')
            types.append(nodes[target]['ret'])
            depths[target] = max(depths.get(target, 0), depths[i] + 1)
        require(expr(node['result'], f'node {i}: result') == ret, f'node {i}: return type')
    require(nodes[0]['params'] == ['u64'] * 12 and nodes[0]['ret'] == 'Triple', 'entry signature')
    rows = case['inputs']
    require(1 <= len(rows) <= 128 and all(len(r) == 12 and all(map(word, r)) for r in rows), 'inputs')
    return depths


def interpret(case):
    validate(case)
    nodes = case['nodes']

    def evaluate(e, values):
        op, *args = e
        if op == 'const':
            return args[0]
        if op == 'ref':
            return values[args[0]]
        if op == 'field':
            return values[args[0]][args[1]]
        a, *rest = [evaluate(x, values) for x in args]
        if op in ('Pair', 'Triple'):
            return [a, *rest]
        b = rest[0]
        if op == 'add':
            return (a + b) & MASK
        if op == 'xor':
            return a ^ b
        b &= 63
        return ((a << b) | (a >> (64 - b))) & MASK

    def visit(i, values, trace):
        node = nodes[i]
        for j, call in enumerate(node['calls']):
            args = [evaluate(e, values) for e in call['args']]
            audit = dict(edge=[i, j, call['target']], args=args)
            trace.append(audit)
            result = visit(call['target'], args.copy(), trace)
            audit['result'] = result
            values.append(result)
        return evaluate(node['result'], values)

    output = []
    for row in case['inputs']:
        trace = []
        output.append({'fields': visit(0, list(row), trace), 'edges': trace})
    return output


def generate(seed):
    rng = random.Random(seed)
    diamond = seed % 2
    const = lambda x: ['const', x]
    ref = lambda x: ['ref', x]
    field = lambda x, y: ['field', x, y]

    def fold(start, args):
        for arg in args:
            start = ['xor', ['rot', start, const(7)], arg]
        return start

    def node(arity, ret, calls, result, pair=False):
        return dict(params=['u64'] * (arity - pair) + (['Pair'] if pair else []), ret=ret,
                    calls=[dict(target=t, args=a) for t, a in calls], result=result)

    def forward(slot):
        return ['Triple', ['xor', field(slot, 0), const(1)], field(slot, 1), field(slot, 2)]

    nine = 2 + diamond
    root_calls = [(1, [ref(i) for i in range(8)])]
    if diamond:
        root_calls.append((2, [ref(11)]))
    nodes = [node(12, 'Triple', root_calls, ['Triple',
             fold(field(12, 0), [ref(i) for i in range(12)]), field(12, 1),
             ['xor', field(12, 2), field(13, 0)] if diamond else field(12, 2)])]
    nodes.append(node(8, 'Triple', [(nine, [ref(i) for i in range(8)] + [const(rng.getrandbits(64))])], forward(8)))
    if diamond:
        nodes.append(node(1, 'Triple', [(nine, [ref(0)] + [const(rng.getrandbits(64)) for _ in range(8)])], forward(1)))
    nodes.append(node(9, 'Triple', [(nine + 1, [ref(i) for i in range(6)] + [['Pair', ref(7), ref(8)]])],
                      ['Triple', fold(ref(6), [ref(7), ref(8), field(9, 0), field(9, 1)]),
                       ['add', ref(7), field(9, 0)], ['xor', ref(8), field(9, 1)]]))
    nodes.append(node(7, 'Pair', [(nine + 2, [])], ['Pair',
                      fold(field(7, 0), [*[ref(i) for i in range(6)], field(6, 0)]),
                      ['xor', field(7, 1), field(6, 1)]], pair=True))
    nodes.append(node(0, 'Pair', [], ['Pair', const(rng.getrandbits(64)), const(rng.getrandbits(64))]))
    case = dict(schema='call-abi-v1', generator=1, target=TARGET, entry=0, seed=seed, nodes=nodes,
                inputs=[[((i + 1) << 56) | rng.getrandbits(56) for i in range(12)] for _ in range(4)])
    validate(case)
    return case
