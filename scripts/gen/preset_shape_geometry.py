#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Write rs/crates/nitro-xml-opc/src/drawingml/data/preset_shape_geometry.json from `presetShapeDefinitions.xml`.

The XML is the machine-readable form of ECMA-376 Part 1, annex D.1 (the preset shapes of `a:prstGeom`). A verbatim copy
ships in Apache POI (`org/apache/poi/sl/draw/geom/presetShapeDefinitions.xml` in poi-5.3.0.jar on Maven Central).

    python3 scripts/gen/preset_shape_geometry.py presetShapeDefinitions.xml

Names the XML lacks but files and older code use (`cylinder`, `pentArrow`, ...) are kept as the JSON has them.
"""
import json
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
OUT = Path(__file__).resolve().parents[2] / "rs/crates/nitro-xml-opc/src/drawingml/data/preset_shape_geometry.json"


def command(node):
    kind = node.tag.removeprefix(A)
    if kind == "close":
        return {"kind": kind}
    if kind == "arcTo":
        return {"kind": kind, **{k: node.get(k) for k in ("wR", "hR", "stAng", "swAng")}}
    points = node.findall(A + "pt")
    if len(points) == 1:
        return {"kind": kind, "x": points[0].get("x"), "y": points[0].get("y")}
    return {"kind": kind, **{f"{axis}{i}": p.get(axis) for i, p in enumerate(points, 1) for axis in ("x", "y")}}


def path(node):
    out = {k: int(node.get(k)) for k in ("w", "h") if node.get(k)}
    if node.get("fill"):
        out["fill"] = node.get("fill")
    if node.get("stroke") in ("0", "false"):
        out["stroke"] = False
    return out | {"commands": [command(c) for c in node]}


def shape(node):
    out = {}
    adjust = node.find(A + "avLst")
    if adjust is not None and len(adjust):
        out["avLst"] = {g.get("name"): int(g.get("fmla").split()[1]) for g in adjust}
    guides = node.find(A + "gdLst")
    if guides is not None and len(guides):
        out["gdLst"] = [{"name": g.get("name"), "formula": " ".join(g.get("fmla").split())} for g in guides]
    rect = node.find(A + "rect")
    if rect is not None:
        out["rect"] = {side: rect.get(side) for side in "ltrb"}
    out["pathLst"] = [path(p) for p in node.find(A + "pathLst")]
    return out


def main():
    old = json.loads(OUT.read_text())
    shapes = {node.tag: shape(node) for node in ET.parse(sys.argv[1]).getroot()}
    # The published text box of `pie` has its top and right swapped (l=il t=ir r=it b=ib).
    shapes["pie"]["rect"] = {"l": "il", "t": "it", "r": "ir", "b": "ib"}
    for name, geometry in old.items():
        if name not in shapes:
            geometry.pop("name", None)
            for guide in geometry.get("gdLst", ()):
                guide.pop("args", None)
            shapes[name] = geometry
    OUT.write_text(json.dumps(dict(sorted(shapes.items())), separators=(",", ":")) + "\n")
    print(f"{len(shapes)} shapes, {OUT.stat().st_size} bytes")


if __name__ == "__main__":
    main()
