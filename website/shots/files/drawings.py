"""note.excalidraw, order.drawio and shapes.uxf."""
import json

seed = 100


def el(kind, x, y, w, h, **more):
    global seed
    seed += 7
    e = {"id": f"e{seed}", "type": kind, "x": x, "y": y, "width": w, "height": h, "angle": 0,
         "strokeColor": "#1e1e1e", "backgroundColor": "transparent", "fillStyle": "solid", "strokeWidth": 2,
         "strokeStyle": "solid", "roughness": 1, "opacity": 100, "groupIds": [], "frameId": None,
         "roundness": {"type": 3} if kind == "rectangle" else {"type": 2}, "seed": seed, "version": 1,
         "versionNonce": seed, "isDeleted": False, "boundElements": [], "updated": 1, "link": None, "locked": False}
    e.update(more)
    return e


out = []


def box(kind, x, y, w, h, text, colour):
    b = el(kind, x, y, w, h, backgroundColor=colour)
    n = max(map(len, text.split("\n"))) * 10.5
    lines = text.count("\n") + 1
    t = el("text", x + (w - n) / 2, y + (h - 25 * lines) / 2, n, 25 * lines, text=text, originalText=text, fontSize=20,
           fontFamily=5, textAlign="center", verticalAlign="middle", containerId=b["id"], lineHeight=1.25,
           autoResize=True, roundness=None)
    b["boundElements"].append({"id": t["id"], "type": "text"})
    out.extend([b, t])
    return b


def arrow(a, b, start, end, **more):
    e = el("arrow", *start, abs(end[0] - start[0]), abs(end[1] - start[1]),
           points=[[0, 0], [end[0] - start[0], end[1] - start[1]]], lastCommittedPoint=None, startArrowhead=None,
           endArrowhead="arrow", elbowed=False, startBinding={"elementId": a["id"], "focus": 0, "gap": 4},
           endBinding={"elementId": b["id"], "focus": 0, "gap": 4}, **more)
    for s in (a, b):
        s["boundElements"].append({"id": e["id"], "type": "arrow"})
    out.append(e)


def words(x, y, text, size=20, colour="#1e1e1e"):
    lines = text.split("\n")
    out.append(el("text", x, y, max(map(len, lines)) * size * 0.52, size * 1.25 * len(lines), text=text, originalText=text,
                  fontSize=size, fontFamily=5, textAlign="left", verticalAlign="top", containerId=None, lineHeight=1.25,
                  autoResize=True, strokeColor=colour, roundness=None))


words(-440, -260, "How a note is saved", 36)
desk = box("rectangle", -440, -140, 170, 80, "Desktop", "#a5d8ff")
phone = box("rectangle", -440, 20, 170, 80, "Web app", "#a5d8ff")
sync = box("ellipse", -160, -70, 190, 120, "Cloud Sync", "#ffec99")
same = box("diamond", 140, -90, 190, 160, "Changed\ntwice?", "#b2f2bb")
save = box("rectangle", 440, -50, 170, 80, "Save", "#d0bfff")
merge = box("rectangle", 150, 160, 170, 80, "Merge", "#ffc9c9")
arrow(desk, sync, (-266, -95), (-150, -45))
arrow(phone, sync, (-266, 55), (-150, 20))
arrow(sync, same, (34, -10), (136, -10))
arrow(same, save, (334, -10), (436, -10))
arrow(same, merge, (235, 74), (235, 156))
arrow(merge, save, (324, 200), (520, 34), strokeStyle="dashed")
words(350, -44, "no", 16)
words(250, 98, "yes", 16)
words(-150, 90, "keeps what both\npeople typed", 16, "#e03131")


def save(name):
    json.dump({"type": "excalidraw", "version": 2, "source": "https://www.notepadex.com", "elements": out,
               "appState": {"gridSize": 20, "viewBackgroundColor": "#ffffff"}, "files": {}}, open(name, "w"), indent=2)
    out.clear()


save("note.excalidraw")

# tall and narrow, to stand beside code
words(-190, -330, "From code to page", 32)
polygon = box("rectangle", -200, -240, 170, 80, "Polygon", "#a5d8ff")
circle = box("ellipse", 30, -245, 170, 90, "Circle", "#b2f2bb")
shape = box("diamond", -105, -90, 210, 150, "Fits on\nthe sheet?", "#ffec99")
smaller = box("rectangle", 130, 110, 130, 70, "Scale it", "#ffc9c9")
sheet = box("rectangle", -110, 160, 220, 80, "Export to SVG", "#d0bfff")
arrow(polygon, shape, (-115, -156), (-40, -66))
arrow(circle, shape, (115, -152), (40, -66))
arrow(shape, sheet, (0, 64), (0, 156))
arrow(shape, smaller, (108, -14), (195, 106))
arrow(smaller, sheet, (195, 184), (114, 205), strokeStyle="dashed")
words(12, 92, "yes", 16)
words(168, 20, "no", 16)
words(-240, 20, "A4 is\n210 x 297 mm", 16, "#e03131")
save("page.excalidraw")

cells = []
for i, (label, style, x, y, w, h) in enumerate([
    ("Order", "ellipse;fillColor=#d5e8d4;strokeColor=#82b366;", 40, 160, 120, 70),
    ("In stock?", "rhombus;fillColor=#fff2cc;strokeColor=#d6b656;", 240, 145, 130, 100),
    ("Pack", "rounded=1;fillColor=#dae8fc;strokeColor=#6c8ebf;", 460, 165, 120, 60),
    ("Print the label", "shape=document;fillColor=#dae8fc;strokeColor=#6c8ebf;", 660, 157.5, 130, 75),
    ("Send", "ellipse;fillColor=#d5e8d4;strokeColor=#82b366;", 870, 160, 120, 70),
    ("Stock", "shape=cylinder3;boundedLbl=1;size=12;fillColor=#ffe6cc;strokeColor=#d79b00;", 465, 330, 110, 90),
    ("Order more", "shape=parallelogram;fillColor=#f8cecc;strokeColor=#b85450;", 235, 345, 140, 60),
]):
    cells.append(f'<mxCell id="n{i}" value="{label}" style="{style}whiteSpace=wrap;html=1;fontSize=14;" vertex="1" parent="1"><mxGeometry x="{x}" y="{y}" width="{w}" height="{h}" as="geometry"/></mxCell>')
for i, (a, b, label) in enumerate([(0, 1, ""), (1, 2, "yes"), (2, 3, ""), (3, 4, ""), (1, 6, "no"), (6, 5, ""), (5, 2, "")]):
    cells.append(f'<mxCell id="c{i}" value="{label}" style="edgeStyle=orthogonalEdgeStyle;rounded=1;html=1;strokeWidth=2;" edge="1" parent="1" source="n{a}" target="n{b}"><mxGeometry relative="1" as="geometry"/></mxCell>')
open("order.drawio", "w").write('<mxfile host="NotepadEX"><diagram id="p1" name="Orders"><mxGraphModel dx="1000" dy="600" grid="1" gridSize="10" guides="1" tooltips="1" connect="1" arrows="1" fold="1" page="0" pageScale="1" pageWidth="1100" pageHeight="850" math="0" shadow="0"><root><mxCell id="0"/><mxCell id="1" parent="0"/>' + "".join(cells) + '</root></mxGraphModel></diagram><diagram id="p2" name="Returns"><mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/></root></mxGraphModel></diagram></mxfile>')


def uml(kind, x, y, w, h, text, more=""):
    text = text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
    return f"<element><id>{kind}</id><coordinates><x>{x}</x><y>{y}</y><w>{w}</w><h>{h}</h></coordinates><panel_attributes>{text}</panel_attributes><additional_attributes>{more}</additional_attributes></element>"


open("shapes.uxf", "w").write('<?xml version="1.0" encoding="UTF-8" standalone="no"?><diagram program="umlet" version="15.1"><zoom_level>10</zoom_level>' + "".join([
    uml("UMLClass", 290, 40, 210, 110, "/Shape/\n--\n-name: String\n--\n+area(): f64\n+perimeter(): f64\nbg=yellow"),
    uml("UMLClass", 90, 270, 200, 90, "Circle\n--\n-center: Point\n-radius: f64\nbg=#a5d8ff"),
    uml("UMLClass", 330, 270, 200, 90, "Polygon\n--\n-corners: Vec<Point>\nbg=#a5d8ff"),
    uml("UMLClass", 640, 270, 160, 90, "Point\n--\n+x: f64\n+y: f64\nbg=green"),
    uml("UMLNote", 600, 40, 210, 80, "Sizes are in\nmillimetres\nbg=orange"),
    uml("UMLActor", 100, 40, 60, 110, "Ada"),
    uml("Relation", 180, 140, 200, 150, "lt=<<-", "180.0;10.0;180.0;70.0;10.0;70.0;10.0;130.0"),
    uml("Relation", 420, 140, 30, 150, "lt=<<-", "10.0;10.0;10.0;130.0"),
    uml("Relation", 520, 300, 140, 40, "lt=<<<<-\nm2=3..n", "10.0;20.0;120.0;20.0"),
]) + "</diagram>")
