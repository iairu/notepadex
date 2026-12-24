"""A small context server: tools about shapes, over standard input and output."""
import json
import sys

SIZE = {"type": "object", "properties": {"width": {"type": "number"}, "height": {"type": "number"}}, "required": ["width", "height"]}
ANSWERS = {
    "initialize": {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}, "prompts": {}, "resources": {}},
                   "serverInfo": {"name": "shapes", "version": "1.2"}},
    "tools/list": {"tools": [{"name": "area", "description": "The area of a rectangle, in mm²", "inputSchema": SIZE},
                             {"name": "perimeter", "description": "The perimeter of a rectangle, in mm", "inputSchema": SIZE}]},
    "prompts/list": {"prompts": [{"name": "describe", "description": "Describes a shape", "arguments": [{"name": "shape", "required": True}]}]},
    "resources/list": {"resources": [{"uri": "shapes://a4", "name": "A4 sheet", "mimeType": "application/json"}]},
}
for line in sys.stdin:
    ask = json.loads(line)
    if "id" in ask:
        print(json.dumps({"jsonrpc": "2.0", "id": ask["id"], "result": ANSWERS.get(ask["method"], {})}), flush=True)
