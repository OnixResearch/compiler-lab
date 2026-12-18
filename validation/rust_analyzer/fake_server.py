#!/usr/bin/env python3
"""Answer one references request with a cancellation error."""

import json
import sys


def read_message():
    headers = b""
    while b"\r\n\r\n" not in headers:
        chunk = sys.stdin.buffer.read(1)
        if not chunk:
            return None
        headers += chunk
    length = 0
    for line in headers.split(b"\r\n"):
        if line.lower().startswith(b"content-length:"):
            length = int(line.split(b":", 1)[1])
    body = sys.stdin.buffer.read(length)
    return json.loads(body) if body else None


def send_message(message):
    data = json.dumps(message).encode()
    sys.stdout.buffer.write(f"Content-Length: {len(data)}\r\n\r\n".encode() + data)
    sys.stdout.buffer.flush()


def main():
    while True:
        message = read_message()
        if message is None:
            return
        method = message.get("method")
        if method == "initialize":
            send_message(
                {"jsonrpc": "2.0", "id": message["id"], "result": {"capabilities": {}}}
            )
        elif method == "textDocument/references":
            while True:
                cancel = read_message()
                if cancel is None:
                    return
                if cancel.get("method") == "$/cancelRequest":
                    send_message(
                        {
                            "jsonrpc": "2.0",
                            "id": message["id"],
                            "error": {"code": -32800, "message": "request cancelled"},
                        }
                    )
                    break
        elif method == "shutdown":
            send_message({"jsonrpc": "2.0", "id": message["id"], "result": None})
        elif method == "exit":
            return
        elif "id" in message:
            send_message({"jsonrpc": "2.0", "id": message["id"], "result": None})


if __name__ == "__main__":
    main()
