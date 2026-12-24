"""Makes the versions that Local History keeps ten minutes older."""
import json
import pathlib

for f in pathlib.Path(".config/notepadex/history").glob("*/entries.json"):
    v = json.loads(f.read_text())
    for e in v["entries"]:
        e["timestamp"] -= 600_000
    f.write_text(json.dumps(v))
