# SPDX-License-Identifier: MIT
"""Check a saved .pptx the way PowerPoint's open-time repair would: things that make PowerPoint say
"PowerPoint found a problem with content" or silently drop content.

    python3 -I tools/product-test/pptx/check_package.py <file.pptx> [--libreoffice]

Prints a JSON report: {"problems": [...], "slides": n, "hidden": n, ...}. Exit 1 when there are problems.
Checks: every XML part parses; [Content_Types].xml covers every part; every internal relationship target
exists; every r:id/r:embed/r:link used in a part is defined in its rels; shape ids unique per slide;
sldId ids unique and >= 256; sections name existing slides, each slide in one section, all slides covered;
mc:Ignorable / mc:Choice Requires prefixes declared; notes slides point back at their slide; python-pptx
opens the file and reads every chart; with --libreoffice, LibreOffice converts it to PDF.
"""
import io
import json
import os
import posixpath
import re
import subprocess
import sys
import tempfile
import zipfile

from lxml import etree

NS = {
    "p": "http://schemas.openxmlformats.org/presentationml/2006/main",
    "a": "http://schemas.openxmlformats.org/drawingml/2006/main",
    "r": "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "rel": "http://schemas.openxmlformats.org/package/2006/relationships",
    "ct": "http://schemas.openxmlformats.org/package/2006/content-types",
    "p14": "http://schemas.microsoft.com/office/powerpoint/2010/main",
    "mc": "http://schemas.openxmlformats.org/markup-compatibility/2006",
}
R_NS = NS["r"]


def rels_path(part):
    d, f = posixpath.split(part)
    return posixpath.join(d, "_rels", f + ".rels")


def resolve(base_part, target):
    if target.startswith("/"):
        return target[1:]
    return posixpath.normpath(posixpath.join(posixpath.dirname(base_part), target))


def check(path, libreoffice=False):
    problems = []
    info = {}
    z = zipfile.ZipFile(path)
    names = set(n for n in z.namelist() if not n.endswith("/"))
    trees = {}
    for n in names:
        if n.endswith(".xml") or n.endswith(".rels"):
            try:
                trees[n] = etree.fromstring(z.read(n))
            except etree.XMLSyntaxError as e:
                problems.append(f"{n}: XML does not parse: {e}")

    ct = trees.get("[Content_Types].xml")
    if ct is None:
        problems.append("no [Content_Types].xml")
    else:
        defaults = {d.get("Extension").lower() for d in ct.findall("ct:Default", NS)}
        overrides = {o.get("PartName").lstrip("/") for o in ct.findall("ct:Override", NS)}
        for o in overrides:
            if o not in names:
                problems.append(f"[Content_Types].xml overrides missing part /{o}")
        for n in names:
            if n == "[Content_Types].xml":
                continue
            ext = n.rsplit(".", 1)[-1].lower() if "." in n else ""
            if n not in overrides and ext not in defaults:
                problems.append(f"{n}: no content type")
        for n in names:
            if re.match(r"ppt/(slides|slideLayouts|slideMasters|notesSlides|charts|theme)/[^/]+\.xml$", n) and n not in overrides:
                problems.append(f"{n}: main part without an Override content type")

    # relationships
    rel_ids = {}
    for n in names:
        if not n.endswith(".rels"):
            continue
        tree = trees.get(n)
        if tree is None:
            continue
        src = posixpath.join(posixpath.dirname(posixpath.dirname(n)), posixpath.basename(n)[:-5])
        if src == "":
            src = ""
        ids = {}
        for r in tree.findall("rel:Relationship", NS):
            rid = r.get("Id")
            if rid in ids:
                problems.append(f"{n}: duplicate relationship id {rid}")
            ids[rid] = r
            if r.get("TargetMode") == "External":
                continue
            tgt = resolve(src if src else "x", r.get("Target")) if src else r.get("Target").lstrip("/")
            if tgt not in names:
                problems.append(f"{n}: {rid} -> {r.get('Target')} (missing part {tgt})")
        rel_ids[src] = ids

    for n, tree in trees.items():
        if n.endswith(".rels") or n == "[Content_Types].xml":
            continue
        ids = rel_ids.get(n, {})
        used = set()
        for el in tree.iter():
            for k, v in el.attrib.items():
                if k.startswith("{%s}" % R_NS):
                    used.add(v)
        for u in sorted(used):
            if u and u not in ids:
                problems.append(f"{n}: uses r:id {u} not in its relationships")
        # mc prefixes
        for el in tree.iter():
            ign = el.get("{%s}Ignorable" % NS["mc"])
            req = el.get("Requires") if el.tag == "{%s}Choice" % NS["mc"] else None
            for attr, val in (("Ignorable", ign), ("Requires", req)):
                if not val:
                    continue
                for pfx in val.split():
                    if pfx not in (el.nsmap or {}):
                        problems.append(f"{n}: mc:{attr} names undeclared prefix {pfx}")

    pres = trees.get("ppt/presentation.xml")
    slides = []
    if pres is not None:
        prels = rel_ids.get("ppt/presentation.xml", {})
        seen = set()
        for s in pres.findall("p:sldIdLst/p:sldId", NS):
            sid = int(s.get("id"))
            if sid < 256 or sid in seen:
                problems.append(f"presentation.xml: bad or duplicate sldId {sid}")
            seen.add(sid)
            rid = s.get("{%s}id" % R_NS)
            rel = prels.get(rid)
            slides.append((sid, resolve("ppt/presentation.xml", rel.get("Target")) if rel is not None else None))
        sec_ids = []
        for sec in pres.iter("{%s}section" % NS["p14"]):
            sec_ids += [int(x.get("id")) for x in sec.iter("{%s}sldId" % NS["p14"])]
        if sec_ids:
            if len(sec_ids) != len(set(sec_ids)):
                problems.append("sections: a slide is in two sections")
            if set(sec_ids) - seen:
                problems.append(f"sections: name slides that don't exist {sorted(set(sec_ids) - seen)}")
            if seen - set(sec_ids):
                problems.append(f"sections: slides in no section {sorted(seen - set(sec_ids))}")
            order = [sid for sid, _ in slides]
            if sec_ids != [x for x in order if x in set(sec_ids)]:
                problems.append("sections: slide order differs from the slide list")
    info["slides"] = len(slides)
    hidden = 0
    for _, part in slides:
        t = trees.get(part)
        if t is None:
            problems.append(f"slide part missing: {part}")
            continue
        if t.get("show") == "0":
            hidden += 1
        ids = [c.get("id") for c in t.iter("{%s}cNvPr" % NS["p"])]
        dup = sorted({i for i in ids if ids.count(i) > 1})
        if dup:
            problems.append(f"{part}: duplicate shape ids {dup}")
        # notes back-pointer
        for rid, r in rel_ids.get(part, {}).items():
            if r.get("Type", "").endswith("/notesSlide"):
                notes = resolve(part, r.get("Target"))
                back = [resolve(notes, x.get("Target")) for x in rel_ids.get(notes, {}).values()
                        if x.get("Type", "").endswith("/slide")]
                if back != [part]:
                    problems.append(f"{notes}: points back at {back}, not {part}")
    info["hidden"] = hidden

    # python-pptx
    try:
        from pptx import Presentation
        prs = Presentation(path)
        charts = 0
        for s in prs.slides:
            for sh in s.shapes:
                if getattr(sh, "has_chart", False) and sh.has_chart:
                    ch = sh.chart
                    _ = [list(p.categories) for p in ch.plots]
                    charts += 1
        info["charts"] = charts
    except Exception as e:  # noqa: BLE001
        problems.append(f"python-pptx: {type(e).__name__}: {e}")

    if libreoffice:
        with tempfile.TemporaryDirectory() as d:
            try:
                subprocess.run(["soffice", "--headless", "--convert-to", "pdf", "--outdir", d, path],
                               capture_output=True, timeout=240)
                pdf = os.path.join(d, os.path.splitext(os.path.basename(path))[0] + ".pdf")
                if not os.path.exists(pdf):
                    problems.append("LibreOffice: no PDF")
                else:
                    data = open(pdf, "rb").read()
                    info["libreofficePages"] = len(re.findall(rb"/Type\s*/Page[^s]", data))
            except subprocess.TimeoutExpired:
                problems.append("LibreOffice: timed out")

    info["problems"] = problems
    return info


if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    rep = check(args[0], "--libreoffice" in sys.argv)
    print(json.dumps(rep, indent=1))
    sys.exit(1 if rep["problems"] else 0)
