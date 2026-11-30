"""Train only with pinned Stitch compress or Babble list executables.

The operator supplies trusted executables built at the declared revisions and
pins their bytes. Native results are retained before typed conversion.
"""

from dataclasses import asdict, dataclass
import os
import re
import subprocess

from validation.scalar_library.model import (
    ENCODING, EQUATIONS, OPS, SEMANTICS, WORD, Definition, canonical, dependencies,
    expand, freeze_library, read_json, require, sha, validate,
)
from validation.scalar_library.proof import Tool

TIMEOUT = 60
ARITY = 2


@dataclass(frozen=True)
class Producer:
    name: str
    repository: str
    revision: str
    binary: str
    args: tuple[str, ...]
    equations: tuple[str, ...]


STITCH = Producer("syntax-only", "https://github.com/mlb2251/stitch",
                  "350804b7b35807c78bd21c313785ae5152ae2985", "compress",
                  ("train.json", "--out", "native.json", "--max-arity=2", "--iterations=1",
                   "--threads=1"), ())
BABBLE = Producer("equation-aware", "https://github.com/dcao/babble",
                  "115f920db52f124fd7247d1f80e811f3784e6896", "list",
                  ("train.bab", "--dsr", "equations.txt", "--max-arity", "2",
                   "--beams", "40", "--lps", "1", "--rounds", "1", "--learn-constants"),
                  EQUATIONS)


@dataclass(frozen=True)
class Frozen:
    definitions: tuple[Definition, ...]
    programs: tuple[tuple, ...]
    sha256: str


def native(term, babble=False):
    tag, *args = term
    if tag == "input":
        return ("varA", "varB")[args[0]]
    if tag == "const":
        return f"word{args[0]}"
    left, right = (native(arg, babble) for arg in args)
    return f"(@ (@ {tag} {left}) {right})" if babble else f"({tag} {left} {right})"


def equation_file():
    return ("mul8-as-shl3: (@ (@ u64Mul ?x) word8) => (@ (@ u64Shl ?x) word3)\n"
            "add-zero: (@ (@ u64Add ?x) word0) => ?x\n").encode()


class Tokens:
    def __init__(self, text):
        self.tokens = re.findall(r"->|[()\[\],=λ]|[^\s()\[\],=λ]+", text)
        self.index = 0
        require(len(self.tokens) <= 65536, "Native expression exceeds its size limit")

    def peek(self):
        return self.tokens[self.index] if self.index < len(self.tokens) else None

    def take(self, expected=None):
        token = self.peek()
        require(token is not None and (expected is None or token == expected),
                f"Unexpected native token: {token!r}")
        self.index += 1
        return token

    def end(self):
        require(self.peek() is None, "Unexpected native trailing tokens")

    def expression(self, babble=False, depth=0):
        require(depth <= 64, "Native expression too deep")
        parts = []
        while self.peek() not in (None, ")", "]", ",", "in"):
            token = self.take()
            if token == "(":
                token = self.expression(babble, depth + 1)
                self.take(")")
            else:
                require(re.fullmatch(r"[A-Za-z0-9_#]+", token), "Not a scalar native expression")
            parts.append(token)
            if not babble:
                # Stitch applications occur inside explicit parentheses.
                break
        require(bool(parts), "Empty native expression")
        return parts[0] if len(parts) == 1 else tuple(parts)

    def stitch_expression(self, depth=0):
        require(depth <= 64, "Native expression too deep")
        if self.peek() != "(":
            return self.expression(depth=depth)
        self.take("(")
        parts = []
        while self.peek() != ")":
            parts.append(self.stitch_expression(depth + 1))
        self.take(")")
        require(bool(parts), "Empty Stitch application")
        return parts[0] if len(parts) == 1 else tuple(parts)


def parse_stitch(data):
    result = read_json(data)
    rewritten = result["rewritten"]
    abstractions = result["abstractions"]
    require(isinstance(rewritten, list) and isinstance(abstractions, list) and
            result["num_abstractions"] == len(abstractions), "Invalid Stitch result")

    def parse(expr):
        tokens = Tokens(expr)
        term = tokens.stitch_expression()
        tokens.end()
        return term

    definitions = []
    for entry in abstractions:
        arity, name = entry["arity"], entry["name"]
        require(type(arity) is int and 0 <= arity <= ARITY and
                isinstance(name, str) and re.fullmatch(r"fn_[0-9]+", name), "Invalid Stitch helper")
        definitions.append((name, tuple(f"#{i}" for i in range(arity)), parse(entry["body"])))
    return definitions, tuple(parse(expr) for expr in rewritten)


def parse_babble(data):
    # Babble list has no machine output for the extracted expression. Decode
    # the pinned version's Pretty output. Only this first-order subset is valid.
    marker = "\nFinal beam results\n"
    text = data.decode()
    require(text.count(marker) == 1 and "\ncost diff:" in text.split(marker)[1],
            "Missing unique Babble extraction")
    tokens = Tokens(text.split(marker)[1].split("\ncost diff:", 1)[0])
    definitions = []
    while tokens.peek() == "lib":
        tokens.take("lib")
        name = tokens.take()
        require(re.fullmatch(r"l[0-9]+", name), "Invalid Babble helper name")
        tokens.take("=")
        parameters = []
        if tokens.peek() == "λ":
            tokens.take()
            while tokens.peek() != "->":
                param = tokens.take()
                require(re.fullmatch(r"x[0-9]+", param) and param not in parameters and
                        len(parameters) < ARITY, "Invalid Babble parameter")
                parameters.append(param)
            tokens.take("->")
            require(bool(parameters), "Empty Babble lambda")
        definitions.append((name, tuple(parameters), tokens.expression(babble=True)))
        tokens.take("in")
    tokens.take("[")
    programs = []
    while tokens.peek() != "]":
        programs.append(tokens.expression(babble=True))
        if tokens.peek() != "]":
            tokens.take(",")
            require(tokens.peek() != "]", "Unexpected Babble trailing comma")
    tokens.take("]")
    tokens.end()
    return definitions, tuple(programs)


def application(node):
    if isinstance(node, str):
        return node, ()
    head, args = application(node[0])
    return head, (*args, *node[1:])


def typed_output(spec, raw, sources):
    """Convert native bindings to local slots and lift any implicit inputs."""
    raw_defs, rewritten = (parse_stitch if spec == STITCH else parse_babble)(raw)
    require(len(raw_defs) <= 1 and len(rewritten) == len(sources), "Native result count differs")
    symbols = {}
    definitions = []

    def translate(expr, params):
        head, args = application(expr)
        if head in OPS:
            require(len(args) == 2, "Partial or over-applied scalar operator")
            return (head, *(translate(arg, params) for arg in args))
        if head in symbols:
            index, arity, inputs = symbols[head]
            require(len(args) == arity, "Partial or over-applied helper")
            return ("call", index, *(translate(arg, params) for arg in (*args, *inputs)))
        require(not args, "Higher-order native abstraction is outside the word grammar")
        if params is not None and head in params:
            return ("param", params[head])
        if head in ("varA", "varB"):
            return ("input", int(head == "varB"))
        require(re.fullmatch(r"word(?:0|[1-9][0-9]{0,19})", head), "Unknown native scalar symbol")
        return ("const", int(head[4:]))

    def close(body, inputs, arity):
        if body[0] == "input":
            return ("param", arity + inputs.index(("varA", "varB")[body[1]]))
        if body[0] == "call":
            return (*body[:2], *(close(arg, inputs, arity) for arg in body[2:]))
        if body[0] in OPS:
            return (body[0], *(close(arg, inputs, arity) for arg in body[1:]))
        return body

    def free_inputs(body):
        if body[0] == "input":
            return {("varA", "varB")[body[1]]}
        start = 2 if body[0] == "call" else 1
        return set().union(*(free_inputs(arg) for arg in body[start:])) if (
            body[0] in OPS or body[0] == "call") else set()

    for name, parameters, expr in raw_defs:
        require(name not in symbols, "Duplicate native helper")
        body = translate(expr, {name: i for i, name in enumerate(parameters)})
        inputs = tuple(sorted(free_inputs(body)))
        body = close(body, inputs, len(parameters))
        symbols[name] = (len(definitions), len(parameters), inputs)
        definitions.append(Definition((WORD,) * (len(parameters) + len(inputs)), WORD,
                                      dependencies(body), body))
    library = freeze_library(definitions)
    programs = tuple(translate(expr, None) for expr in rewritten)
    for source, program in zip(sources, programs):
        validate(program, library)
        expanded = expand(program, library)
        require(spec != STITCH or expanded == source, "Stitch changed a training expression")
    return library, programs


def discover(spec, train, pin, directory):
    """Return a typed freeze only after a fresh native invocation succeeds."""
    metadata = {**asdict(spec), "timeout_seconds": TIMEOUT, "max_native_arity": ARITY}
    sources = tuple(row["term"] for row in train)
    source_digest = sha(canonical(train))
    result = {"producer": metadata, "train_sha256": source_digest, "state": "unavailable"}
    if pin is None:
        result["detail"] = f"No pinned {spec.binary} executable from {spec.repository} was supplied"
        return None, result
    directory.mkdir()
    try:
        tool = Tool.from_pin(pin)
        with tool.path.open("rb") as binary:
            magic = binary.read(4)
        require(magic in (b"\x7fELF", b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe",
                          b"\xca\xfe\xba\xbf"), "Producer pin must name a native executable")
        result["tool"] = tool.identity()
    except (OSError, ValueError) as error:
        result["detail"] = str(error)
        return None, result
    babble = spec == BABBLE
    train_bytes = (("\n".join(native(term, babble) for term in sources) + "\n").encode()
                   if babble else canonical(tuple(map(native, sources))))
    (directory / spec.args[0]).write_bytes(train_bytes)
    result["native_input_sha256"] = sha(train_bytes)
    if babble:
        (directory / "harness/data_gen").mkdir(parents=True)
        # Babble writes its raw extraction to target/rec_expr and panics if
        # that working-directory path is absent.
        (directory / "target").mkdir()
        dsr = equation_file()
        (directory / "equations.txt").write_bytes(dsr)
        result["equations_sha256"] = sha(dsr)
    result["state"] = "producer-failed"
    try:
        env = dict(os.environ, RAYON_NUM_THREADS="1", LC_ALL="C")
        env.pop("RUST_LOG", None)
        process = subprocess.run([str(tool.path), *spec.args], cwd=directory,
                                 env=env, stdin=subprocess.DEVNULL, capture_output=True,
                                 timeout=TIMEOUT, check=False)
        (directory / "stdout").write_bytes(process.stdout)
        (directory / "stderr").write_bytes(process.stderr)
        result["exit"] = process.returncode
        require(process.returncode == 0, "Native discovery did not succeed")
        tool.verify()
        result["state"] = "unsupported-output"
        raw = process.stdout if babble else (directory / "native.json").read_bytes()
        result["native_output_sha256"] = sha(raw)
        definitions, programs = typed_output(spec, raw, sources)
    except (OSError, TypeError, AttributeError, KeyError, ValueError, RecursionError,
            subprocess.TimeoutExpired) as error:
        result["detail"] = str(error)
        return None, result
    result["state"] = "frozen"
    content = {**result, "schema": 1, "encoding": ENCODING, "semantics": SEMANTICS,
               "definitions": [asdict(item) for item in definitions], "training_programs": programs}
    data = canonical(content)
    (directory / "frozen.json").write_bytes(data)
    result["frozen_sha256"] = sha(data)
    return Frozen(definitions, programs, result["frozen_sha256"]), result
