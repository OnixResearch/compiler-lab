"""Client for `compiler-lab serve-local-research --socket PATH --session-root NEW_DIR`.

One connection owns one session. Call `hello()` for version 1 capabilities.
`submit()` and `wait()` separate a work request from its result. Use `cancel()`
with the returned request ID. The client does not start a process.

Frames are newline-terminated JSON-RPC 2.0 objects with `schema_version: 1`.
Request IDs are unsigned 32-bit integers. They must increase on each connection.
Case words, expected words, and observation values are decimal strings.
Evidence handles expire when the connection closes. They are not paths.
A cancelled request returns an incomplete result with no evidence handle.
The server runs fixed tools from its own environment. Use a trusted `PATH`.
The local endpoint is not a sandbox for tools or other same-user processes.
"""

from copy import deepcopy
import json
import socket
import time

VERSION = 1
FRAME_BYTES = 1024 * 1024
MAX_PENDING = 16


class RpcError(Exception):
    """A structured transport or request error."""

    def __init__(self, kind, message, *, code=None, request_id=None):
        super().__init__(message)
        self.kind = kind
        self.code = code
        self.request_id = request_id


def decode_word(value):
    """Decode one canonical unsigned decimal word to a Python integer."""
    if (
        not isinstance(value, str)
        or not 1 <= len(value) <= 20
        or any(character < "0" or character > "9" for character in value)
        or (len(value) > 1 and value[0] == "0")
        or int(value) >= 2**64
    ):
        raise ValueError("expected a canonical u64 decimal string")
    return int(value)


def encode_word(value):
    """Encode a Python integer or validate an existing wire word."""
    if isinstance(value, str):
        decode_word(value)
        return value
    if type(value) is not int or not 0 <= value < 2**64:
        raise ValueError("expected a u64 integer")
    return str(value)


def _case_words(case, convert):
    result = deepcopy(case)
    result["seed"] = convert(result["seed"])
    result["inputs"] = [[convert(word) for word in row] for row in result["inputs"]]
    if result.get("buffers") is not None:
        result["buffers"]["input"] = [convert(word) for word in result["buffers"]["input"]]
    for step in result["steps"]:
        for key in ("immediate", "pivot", "mask"):
            if key in step:
                step[key] = convert(step[key])
        if step["kind"] == "switch":
            step["cases"] = [[convert(label), operation, convert(word)]
                             for label, operation, word in step["cases"]]
            operation, word = step["default"]
            step["default"] = [operation, convert(word)]
    return result


def encode_case(case):
    """Copy a CLI case and encode its words for the wire."""
    return _case_words(case, encode_word)


def decode_case(case):
    """Copy a wire case and restore the integer words of a CLI case."""
    return _case_words(case, decode_word)


class ResearchClient:
    """A local client for one caller at a time. Results may arrive out of order."""

    def __init__(self, path, *, timeout=35):
        if not 0 < timeout < float("inf"):
            raise ValueError("timeout must be positive and finite")
        self._socket = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._timeout = timeout
        self._buffer = bytearray()
        self._pending = set()
        self._completed = {}
        self._next_id = 1
        self._closed = False
        try:
            self._socket.settimeout(timeout)
            self._socket.connect(str(path))
        except OSError as error:
            self.close()
            raise RpcError("connect_error", str(error)) from error

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def close(self):
        """Close the session and release its evidence handles."""
        self._closed = True
        self._socket.close()

    def _check_open(self):
        if self._closed:
            raise RpcError("disconnected", "the research session is closed")

    def submit(self, method, **params):
        """Send a request and return its numeric ID."""
        self._check_open()
        if len(self._pending) >= MAX_PENDING or self._next_id >= 2**32:
            raise RpcError("client_limit", "client request limit reached")
        request_id = self._next_id
        frame = json.dumps({"jsonrpc": "2.0", "schema_version": VERSION, "id": request_id,
                            "method": method, "params": params}, separators=(",", ":"),
                           allow_nan=False).encode("utf-8")
        if len(frame) > FRAME_BYTES:
            raise RpcError("frame_too_large", "request exceeds the frame byte limit")
        try:
            self._socket.settimeout(self._timeout)
            self._socket.sendall(frame + b"\n")
        except OSError as error:
            self.close()
            raise RpcError("disconnected", str(error), request_id=request_id) from error
        self._next_id += 1
        self._pending.add(request_id)
        return request_id

    def wait(self, request_id):
        """Return the result or raise a structured error for the given request."""
        self._check_open()
        if request_id not in self._pending:
            raise RpcError("unknown_request", "the client does not own this request",
                           request_id=request_id)
        deadline = time.monotonic() + self._timeout
        while request_id not in self._completed:
            response = self._receive(deadline, request_id)
            reply_id = response.get("id")
            error = response.get("error")
            if reply_id is None and error is not None:
                self.close()
                raise self._remote_error(error, request_id)
            if type(reply_id) is not int or reply_id not in self._pending or reply_id in self._completed:
                self._invalid_response(request_id)
            self._completed[reply_id] = response
        self._pending.remove(request_id)
        response = self._completed.pop(request_id)
        if "error" in response:
            raise self._remote_error(response["error"], request_id)
        return response["result"]

    def _receive(self, deadline, request_id):
        while (newline := self._buffer.find(b"\n")) < 0:
            if len(self._buffer) > FRAME_BYTES:
                self._invalid_response(request_id)
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise RpcError("client_timeout", "the response did not arrive in time",
                               request_id=request_id)
            try:
                self._socket.settimeout(remaining)
                chunk = self._socket.recv(min(8192, FRAME_BYTES + 1 - len(self._buffer)))
            except TimeoutError as error:
                raise RpcError("client_timeout", str(error), request_id=request_id) from error
            except OSError as error:
                self.close()
                raise RpcError("disconnected", str(error), request_id=request_id) from error
            if not chunk:
                self.close()
                kind = "truncated_response" if self._buffer else "disconnected"
                raise RpcError(kind, "the server closed the connection", request_id=request_id)
            self._buffer.extend(chunk)
        frame = bytes(self._buffer[:newline])
        del self._buffer[:newline + 1]
        try:
            response = json.loads(frame)
        except (ValueError, RecursionError):
            self._invalid_response(request_id)
        if (not isinstance(response, dict) or response.get("jsonrpc") != "2.0"
                or response.get("schema_version") != VERSION or "id" not in response
                or ("result" in response) == ("error" in response)):
            self._invalid_response(request_id)
        return response

    def _invalid_response(self, request_id):
        self.close()
        raise RpcError("invalid_response", "invalid server response", request_id=request_id)

    def _remote_error(self, error, request_id):
        if (not isinstance(error, dict) or not isinstance(error.get("data"), dict)
                or not isinstance(error["data"].get("kind"), str)
                or not isinstance(error.get("message"), str) or type(error.get("code")) is not int):
            self._invalid_response(request_id)
        return RpcError(error["data"]["kind"], error["message"], code=error["code"],
                        request_id=request_id)

    def call(self, method, **params):
        return self.wait(self.submit(method, **params))

    def hello(self):
        return self.call("hello")

    def generate(self, *, seed=1, size=24, generation="scalar-v2"):
        return self.call("generate", seed=encode_word(seed), size=size, generation=generation)

    def compare(self, case, *, lane="clif", compiler="cranelift", timeout_ms=10_000):
        return self.wait(self.submit_compare(case, lane=lane, compiler=compiler,
                                             timeout_ms=timeout_ms))

    def submit_compare(self, case, *, lane="clif", compiler="cranelift", timeout_ms=10_000):
        return self.submit("compare", case=encode_case(case), lane=lane, compiler=compiler,
                           timeout_ms=timeout_ms)

    def replay(self, evidence_handle):
        return self.call("replay", evidence_handle=evidence_handle)

    def cancel(self, request_id):
        return self.call("cancel", request_id=request_id)
