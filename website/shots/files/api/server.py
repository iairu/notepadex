"""A stand-in for the web service of requests.http."""
import json
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

ITEMS = [
    {"id": 11, "name": "A4 sheet", "width": 210, "height": 297, "tags": ["paper"]},
    {"id": 12, "name": "Bank card", "width": 85.6, "height": 54, "tags": ["plastic", "small"]},
]


class Handler(BaseHTTPRequestHandler):
    def answer(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        body = {"token": "eyJhbGciOi"} if self.path == "/login" else {"page": 2, "items": ITEMS, "next": None}
        text = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(text)))
        self.end_headers()
        self.wfile.write(text)

    do_GET = do_POST = answer

    def log_message(self, *args):
        pass


HTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
