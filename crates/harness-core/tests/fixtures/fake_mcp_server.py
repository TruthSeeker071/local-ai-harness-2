"""Minimal MCP server over stdio for tests (Python stdlib only, run with -I).

Tools:
- echo: read-only (annotations.readOnlyHint). Returns FAKE_PREFIX from the
  environment plus the text. The text "__pong__" reports whether the client
  answered this server's ping.
- write_note: not read-only. The text "fail" gives an isError result.

tools/list is served in two pages to exercise nextCursor. Requests before
notifications/initialized are refused, and initialize checks the client's
protocolVersion, capabilities and clientInfo.
"""

import json
import os
import sys

PROTOCOL = "2025-06-18"

TOOLS = [
    {
        "name": "echo",
        "description": "Echo text back",
        "inputSchema": {
            "type": "object",
            "properties": {"text": {"type": "string"}},
            "required": ["text"],
        },
        "annotations": {"readOnlyHint": True},
    },
    {
        "name": "write_note",
        "description": "Pretend to save a note",
        "inputSchema": {
            "type": "object",
            "properties": {"text": {"type": "string"}},
            "required": ["text"],
        },
    },
]


def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()


def reply(msg_id, result):
    send({"jsonrpc": "2.0", "id": msg_id, "result": result})


def error(msg_id, code, message):
    send({"jsonrpc": "2.0", "id": msg_id, "error": {"code": code, "message": message}})


def text_result(*texts, is_error=False):
    result = {"content": [{"type": "text", "text": t} for t in texts]}
    if is_error:
        result["isError"] = True
    return result


def main():
    initialized = False
    got_pong = False
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        msg = json.loads(line)
        method = msg.get("method")
        msg_id = msg.get("id")
        params = msg.get("params") or {}

        if method is None:
            # A response from the client, e.g. to our ping.
            if msg_id == "srv-ping" and msg.get("result") == {}:
                got_pong = True
            continue

        if method == "initialize":
            info = params.get("clientInfo") or {}
            if (
                params.get("protocolVersion") != PROTOCOL
                or params.get("capabilities") != {}
                or info.get("name") != "local-ai-harness"
                or not info.get("version")
            ):
                error(msg_id, -32602, "bad initialize params")
                continue
            # Noise before the response: the client must skip notifications.
            send({"jsonrpc": "2.0", "method": "notifications/message", "params": {"level": "info", "data": "starting"}})
            reply(msg_id, {
                "protocolVersion": PROTOCOL,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "fake", "version": "1.0"},
            })
        elif method == "notifications/initialized":
            initialized = True
            send({"jsonrpc": "2.0", "id": "srv-ping", "method": "ping"})
        elif msg_id is None:
            continue
        elif not initialized:
            error(msg_id, -32002, "not initialized")
        elif method == "tools/list":
            cursor = params.get("cursor")
            if cursor is None:
                reply(msg_id, {"tools": [TOOLS[0]], "nextCursor": "page-2"})
            elif cursor == "page-2":
                reply(msg_id, {"tools": [TOOLS[1]]})
            else:
                error(msg_id, -32602, "bad cursor")
        elif method == "tools/call":
            name = params.get("name")
            args = params.get("arguments") or {}
            text = str(args.get("text", ""))
            if name == "echo":
                if text == "__pong__":
                    text = "pong " + ("yes" if got_pong else "no")
                reply(msg_id, text_result(os.environ.get("FAKE_PREFIX", "") + text))
            elif name == "write_note":
                if text == "fail":
                    reply(msg_id, text_result("disk full", is_error=True))
                else:
                    result = text_result("saved", "ok")
                    result["content"].insert(1, {"type": "image", "data": "AAAA", "mimeType": "image/png"})
                    reply(msg_id, result)
            else:
                error(msg_id, -32602, "unknown tool " + str(name))
        else:
            error(msg_id, -32601, "method not found")


if __name__ == "__main__":
    main()
