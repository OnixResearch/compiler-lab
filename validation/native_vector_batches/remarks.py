"""Classify Clang YAML optimization remarks for one source loop."""

from pathlib import Path


_YAML = 'tag:yaml.org,2002:'
_TAGS = {'!Passed', '!Missed', '!Analysis', '!AnalysisFPCommute',
         '!AnalysisAliasing', '!Failure'}
_FACTORS = {'VectorizationFactor', 'InterleaveCount'}


def _mapping(node, tag='map'):
    if node.id != 'mapping' or (tag is not None and node.tag != _YAML + tag):
        raise ValueError('expected a mapping')
    fields = {}
    for key, value in node.value:
        name = _string(key)
        if name in fields:
            raise ValueError('duplicate field')
        fields[name] = value
    return fields


def _string(node):
    if node.id != 'scalar' or node.tag != _YAML + 'str' or not node.value:
        raise ValueError('expected a nonempty string')
    return node.value


def _number(node):
    if (node.id != 'scalar' or node.tag not in (_YAML + 'int', _YAML + 'str')
            or not node.value.isascii() or not node.value.isdecimal()):
        raise ValueError('expected a decimal integer')
    return int(node.value, 10)


def _location(node):
    fields = _mapping(node)
    return _string(fields['File']), _number(fields['Line']), _number(fields['Column'])


def _record(node):
    if node.tag not in _TAGS:
        raise ValueError('unknown remark type')
    fields = _mapping(node, tag=None)
    identity = (node.tag, _string(fields['Pass']), _string(fields['Name']))
    function = _string(fields['Function'])
    location = _location(fields['DebugLoc']) if 'DebugLoc' in fields else None
    if 'Hotness' in fields:
        _number(fields['Hotness'])
    if fields.keys() - {'Pass', 'Name', 'Function', 'DebugLoc', 'Hotness', 'Args'}:
        raise ValueError('unknown remark field')

    factors = {}
    if 'Args' in fields:
        args = fields['Args']
        if args.id != 'sequence' or args.tag != _YAML + 'seq':
            raise ValueError('expected remark arguments')
        for item in args.value:
            arg = _mapping(item)
            if 'DebugLoc' in arg:
                _location(arg.pop('DebugLoc'))
            if len(arg) != 1:
                raise ValueError('expected one named argument')
            key, value = arg.popitem()
            if key in _FACTORS:
                if key in factors:
                    raise ValueError('duplicate factor')
                factors[key] = _number(value)
                if factors[key] == 0:
                    raise ValueError('expected a positive factor')
            elif value.id != 'scalar' or value.tag not in (_YAML + 'str', _YAML + 'int'):
                raise ValueError('expected a scalar argument')
    return identity, function, location, factors


# r[impl vector_batches.loop_evidence]
def classify_loop(text, source, cwd, function, line, column):
    """Require one exact match and inspect the entire stream before return."""
    try:
        import yaml
    except ImportError:
        return {'status': 'unavailable'}

    match = None
    try:
        if not isinstance(text, str):
            raise ValueError('expected remark text')
        for node in yaml.compose_all(text, Loader=yaml.SafeLoader):
            identity, owner, location, factors = _record(node)
            if identity != ('!Passed', 'loop-vectorize', 'Vectorized'):
                continue
            if location is None or factors.keys() != _FACTORS:
                raise ValueError('incomplete vectorization remark')
            file, row, col = location
            if (owner, row, col) != (function, line, column):
                continue
            if (cwd / Path(file)).resolve() != source.resolve():
                continue
            width = factors['VectorizationFactor']
            if match is not None or width == 1:
                raise ValueError('ambiguous match or scalar width')
            match = {'status': 'vectorized', 'width': width,
                     'interleave': factors['InterleaveCount']}
    except (yaml.YAMLError, ValueError, KeyError, OSError, RuntimeError):
        return {'status': 'unverified'}
    return match if match is not None else {'status': 'not-recorded'}
