"""A fake llama-server for the version 2 facade tests (no model needed).

Usage: fake_llama_server.py --record DIR [llama-server arguments...]

Serves /health, /tokenize (one token per word, spaces kept on the word),
/apply-template (a ChatML-like rendering), /v1/chat/completions (streamed or
not, with per-token log probabilities and alternatives) and /completion
(streamed, with n_probs). Every POST body is appended to DIR/requests.jsonl and
the command line to DIR/args.txt, so tests can check what the facade sent.
"""

import json
import os
import re
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ANSWER = ["Hello", ",", " world", "!"]
CONTINUATION = [" banana", " is", " sweet", "."]
LOGPROB = -0.105  # about 90%


def arg(name, default=None):
    argv = sys.argv
    for i, a in enumerate(argv):
        if a == name and i + 1 < len(argv):
            return argv[i + 1]
    return default


RECORD = arg("--record")
PORT = int(arg("--port", "18080"))


def pieces(text):
    return re.findall(r"\s*\S+|\s+", text)


def token(i, text):
    alts = [
        {"id": i, "token": text, "bytes": list(text.encode()), "logprob": LOGPROB},
        {"id": 900 + i, "token": " maybe", "bytes": list(b" maybe"), "logprob": -2.4},
        {"id": 950 + i, "token": " perhaps", "bytes": list(b" perhaps"), "logprob": -3.1},
    ]
    return {"id": i, "token": text, "bytes": list(text.encode()), "logprob": LOGPROB, "top_logprobs": alts}


def render(messages):
    out = []
    for m in messages:
        content = m.get("content")
        if isinstance(content, list):
            content = " ".join(p.get("text", "[image]") for p in content if isinstance(p, dict))
        out.append("<|im_start|>%s\n%s<|im_end|>\n" % (m.get("role"), content))
    out.append("<|im_start|>assistant\n")
    return "".join(out)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send_json(self, value):
        body = json.dumps(value).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def start_stream(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()

    def event(self, value):
        self.wfile.write(b"data: " + json.dumps(value).encode() + b"\n\n")
        self.wfile.flush()

    def do_GET(self):
        if self.path == "/health":
            self.send_json({"status": "ok"})
        else:
            self.send_error(404)

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = json.loads(self.rfile.read(length) or b"{}")
        if RECORD:
            with open(os.path.join(RECORD, "requests.jsonl"), "a") as f:
                f.write(json.dumps({"path": self.path, "body": body}) + "\n")
        if self.path == "/tokenize":
            toks = [{"id": i, "piece": p} for i, p in enumerate(pieces(body.get("content", "")))]
            self.send_json({"tokens": toks})
        elif self.path == "/apply-template":
            self.send_json({"prompt": render(body.get("messages", []))})
        elif self.path == "/v1/chat/completions":
            self.chat(body)
        elif self.path == "/completion":
            self.completion(body)
        else:
            self.send_error(404)

    def chat(self, body):
        want = body.get("logprobs") is True
        prompt_tokens = sum(len(pieces(str(m.get("content")))) for m in body.get("messages", []))
        usage = {"prompt_tokens": prompt_tokens, "completion_tokens": len(ANSWER)}
        timings = {"prompt_per_second": 500.0, "predicted_per_second": 50.0}
        if not body.get("stream"):
            choice = {"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": "".join(ANSWER)}}
            if want:
                choice["logprobs"] = {"content": [token(i, t) for i, t in enumerate(ANSWER)]}
            self.send_json({"choices": [choice], "usage": usage, "timings": timings})
            return
        self.start_stream()
        for i, t in enumerate(ANSWER):
            choice = {"index": 0, "finish_reason": None, "delta": {"content": t}}
            if want:
                choice["logprobs"] = {"content": [token(i, t)]}
            self.event({"choices": [choice]})
        self.event({"choices": [{"index": 0, "finish_reason": "stop", "delta": {}}], "usage": usage, "timings": timings})
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()

    def completion(self, body):
        n = body.get("n_probs")
        self.start_stream()
        for i, t in enumerate(CONTINUATION):
            ev = {"index": 0, "content": t, "stop": False}
            if n:
                ev["completion_probabilities"] = [token(i, t)]
            self.event(ev)
        self.event({
            "index": 0, "content": "", "stop": True, "tokens_predicted": len(CONTINUATION),
            "tokens_evaluated": len(pieces(body.get("prompt", ""))),
            "timings": {"prompt_per_second": 400.0, "predicted_per_second": 40.0},
        })


if __name__ == "__main__":
    if RECORD:
        with open(os.path.join(RECORD, "args.txt"), "w") as f:
            f.write(" ".join(sys.argv[1:]))
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
