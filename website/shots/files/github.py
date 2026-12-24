"""A stand-in for GitHub's API: one repository with two pull requests."""
import json
import re
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

user = lambda n: {"login": n}
ref = lambda r: {"ref": r, "sha": "4f1c2ab9d0e1", "repo": {"full_name": "ada/shapes"}}
WEB = "https://github.com/ada/shapes/pull/"
PULLS = [
    {"number": 12, "title": "Add circles", "user": user("bruno"), "state": "open", "draft": False,
     "created_at": "2026-12-22T09:12:00Z", "updated_at": "2026-12-23T08:00:00Z", "html_url": WEB + "12",
     "body": "A circle has a center and a radius. Its area is exact, unlike a polygon with many corners.",
     "labels": [{"name": "shapes", "color": "f5c542"}], "head": ref("circles"), "base": ref("main"),
     "comments": 1, "commits": 2, "changed_files": 2, "additions": 17, "deletions": 1, "mergeable_state": "clean"},
    {"number": 11, "title": "Export to SVG", "user": user("ada"), "state": "open", "draft": True,
     "created_at": "2026-12-20T15:40:00Z", "updated_at": "2026-12-21T10:00:00Z", "html_url": WEB + "11",
     "body": "First steps.", "labels": [], "head": ref("svg"), "base": ref("main"), "comments": 0},
]
PATCH = """@@ -29,6 +29,20 @@ impl fmt::Display for Point {
     }
 }
 
+/// A circle around a point.
+#[derive(Clone, Copy, Debug)]
+pub struct Circle {
+    pub center: Point,
+    pub radius: f64,
+}
+
+impl Circle {
+    pub fn area(self) -> f64 {
+        3.14 * self.radius * self.radius
+    }
+}
+
 /// A closed shape: its corners, in order.
 #[derive(Clone, Debug, Default)]
 pub struct Polygon {"""
FILES = [
    {"filename": "src/geometry.rs", "status": "modified", "additions": 14, "deletions": 0, "patch": PATCH},
    {"filename": "README.md", "status": "modified", "additions": 1, "deletions": 1,
     "patch": "@@ -6,5 +6,5 @@\n \n - [x] Points and polygons\n - [x] Area and perimeter\n-- [ ] Circles and curves\n+- [x] Circles\n - [ ] Export to SVG"},
]
COMMENTS = [{"id": 1, "user": user("ada"), "body": "Please use `std::f64::consts::PI` here.", "path": "src/geometry.rs",
             "created_at": "2026-12-23T07:55:00Z", "side": "RIGHT", "line": 41, "original_line": 41}]
CHECKS = {"total_count": 2, "check_runs": [
    {"name": "Tests (Linux)", "status": "completed", "conclusion": "success",
     "started_at": "2026-12-23T07:40:00Z", "completed_at": "2026-12-23T07:42:10Z", "html_url": WEB},
    {"name": "Clippy", "status": "completed", "conclusion": "success",
     "started_at": "2026-12-23T07:40:00Z", "completed_at": "2026-12-23T07:41:05Z", "html_url": WEB}]}


def answer(path):
    if path == "/user":
        return user("ada")
    path = re.sub(r"^/repos/ada/shapes", "", path)
    for p in PULLS:
        if path in (f"/pulls/{p['number']}", f"/issues/{p['number']}"):
            return p
    return {
        "": {"full_name": "ada/shapes", "default_branch": "main", "permissions": {"push": True}},
        "/pulls": PULLS,
        "/issues": PULLS,
        "/pulls/12/files": FILES,
        "/pulls/12/comments": COMMENTS,
        "/pulls/12/reviews": [{"id": 5, "user": user("ada"), "state": "COMMENTED", "body": "Nearly there.", "submitted_at": "2026-12-23T07:55:00Z"}],
        "/issues/12/comments": [{"id": 7, "user": user("ada"), "body": "Thank you! One question about the area.", "created_at": "2026-12-22T17:20:00Z"}],
    }.get(path, CHECKS if path.endswith("check-runs") else {"statuses": []} if path.endswith("status") else [])


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        path = self.path.split("?")[0]
        text = json.dumps(answer(path) if "page=2" not in self.path else []).encode()
        print(self.path, file=sys.stderr, flush=True)
        self.send_response(200)
        self.send_header("Content-Length", str(len(text)))
        self.end_headers()
        self.wfile.write(text)

    def log_message(self, *args):
        pass


ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
