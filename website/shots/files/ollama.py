"""A stand-in for Ollama: chats by script, embeds by counting words."""
import json
import math
import re
import sys
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SAME = {"big": "area", "large": "area", "size": "area", "calculated": "area", "computed": "area",
        "watered": "water", "watering": "water", "plants": "garden", "far": "distance", "apart": "distance"}
BETTER = """fn describe(name: &str, shape: &Polygon) -> String {
    format!(
        "{name}: {:.1} mm², {:.1} mm around",
        shape.area(),
        shape.perimeter(),
    )
}"""


def vector(text):
    v = [0.0] * 256
    for w in re.findall(r"[a-z]+", text.split("text: ")[-1].split("query: ")[-1].lower()):
        if len(w) > 2 and w not in ("the", "and", "for", "are", "how", "what", "where", "with"):
            v[zlib.crc32(SAME.get(w, w).encode()) % 256] += 1.0
    n = math.sqrt(sum(x * x for x in v)) or 1.0
    return [x / n for x in v]


def chat(messages):
    asked = " ".join(str(m.get("content")) for m in messages if m["role"] == "user")
    done = sum(m["role"] == "tool" for m in messages)
    call = lambda name, **a: {"role": "assistant", "content": "", "tool_calls": [{"function": {"name": name, "arguments": a}}]}
    if "circle" not in asked.lower():
        return {"role": "assistant", "content": BETTER}
    path = sys.argv[2] + "/src/geometry.rs"
    if done == 0:
        return call("read_file", path=path)
    if done == 1:
        m = call("edit_file", path=path, old_text="/// A closed shape: its corners, in order.",
                 new_text="/// A circle around a point.\n#[derive(Clone, Copy, Debug)]\npub struct Circle {\n    pub center: Point,\n    pub radius: f64,\n}\n\n/// A closed shape: its corners, in order.")
        m["content"] = "`Polygon` keeps its corners, so a circle needs a type of its own. I will add it above `Polygon`."
        return m
    return {"role": "assistant", "content": "I added `Circle` with a center and a radius."}


class Handler(BaseHTTPRequestHandler):
    def answer(self):
        data = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        ask = json.loads(data) if data else {}
        if self.path == "/api/tags":
            names = ["qwen3-coder:30b", "qwen2.5-coder:1.5b", "embeddinggemma:latest"]
            out = {"models": [{"name": n, "model": n} for n in names]}
        elif self.path == "/api/show":
            embeds = "embed" in ask.get("model", "")
            out = {"capabilities": ["embedding"] if embeds else ["completion", "tools", "insert"],
                   "model_info": {"general.architecture": "x", "x.context_length": 32768}}
        elif self.path == "/api/embed":
            out = {"embeddings": [vector(t) for t in ask["input"]]}
        elif self.path == "/api/generate":
            out = {"response": "self.corners.len() < 3\n    }", "done": True, "done_reason": "stop"}
        else:
            out = {"message": chat(ask["messages"]), "done": True, "prompt_eval_count": 2400, "eval_count": 60}
        text = (json.dumps(out) + "\n").encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(text)))
        self.end_headers()
        self.wfile.write(text)

    do_GET = do_POST = answer

    def log_message(self, *args):
        print(args, file=sys.stderr)


ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
