#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Oracle input fix for docx (#1390): unwrap the wrappers whose content Word displays in place.

Word shows the runs inside an inline content control (w:sdt in a paragraph, ECMA-376 Part 1
§17.5.2.31 sdtContent), a smart tag (§17.5.1.9 smartTag) and an inline custom XML element
(§17.5.1.3 customXml). The upstream TS reference drops them, so it is not a fair oracle for these
files. This script writes a copy of the package with those wrappers removed and their runs left
in place, which is what the Rust reader models, so every other part of the comparison still runs
exactly. Inline wrappers that sit directly in a w:p (or inside another such wrapper) are touched,
matching `inline_wrapper_content` in rs/crates/nitro-xml-docx/src/revisions.rs; so are block-level
content controls and custom XML around paragraphs and tables in a body, header, footer or note
(§17.5.2.30, §17.5.1.6), and around the rows, cells and cell paragraphs of a table (§17.5.2.32,
§17.5.2.33), matching rs/crates/nitro-xml-docx/src/body_blocks.rs.

With --layout the copy is for the layout comparison and also spells out one more thing Word does and the
reference does not: a table style's paragraph spacing (§17.7.6, §17.7.2) goes on every paragraph of the
table that has none of its own, directly or from its paragraph style. Matches `in_table_style` in
rs/crates/nitro-xml-docx/src/layout/adapt_table.rs. The model comparisons do not get it: in the model
the spacing stays where the file has it.

Usage: office_visible_docx.py [--layout] IN OUT. Prints "changed" (OUT written) or "unchanged".
       office_visible_docx.py --xml < part.xml   (unwraps one XML part, for tests)
       office_visible_docx.py --spacing styles.xml < document.xml   (the --layout step alone, for tests)
"""

import re
import sys
import zipfile

W_NS = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
TOKEN = re.compile(r"<!--.*?-->|<\?.*?\?>|<!\[CDATA\[.*?\]\]>|<[^>]+>", re.S)
NAME = re.compile(r"</?\s*([^\s/>]+)")
WRAPPERS = {"smartTag", "customXml", "sdt"}
PROPS = {"smartTagPr", "customXmlPr", "sdtPr", "sdtEndPr"}
# Stories whose children are blocks: a w:sdt or w:customXml here wraps paragraphs and tables
# (§17.5.2.30, §17.5.1.6), which Word draws in place (#1390 part 2). So does one in a table around
# rows, cells or a cell's paragraphs. Matches rs/crates/nitro-xml-docx/src/body_blocks.rs.
BLOCK_PARENTS = {"body", "hdr", "ftr", "footnote", "endnote", "tbl", "tr", "tc"}


def w_prefix(xml: str):
    m = re.search(r'xmlns:([A-Za-z_][\w.-]*)="' + re.escape(W_NS) + '"', xml)
    return m.group(1) if m else None


def unwrap(xml: str) -> str:
    prefix = w_prefix(xml)
    if prefix is None:
        return xml
    p = prefix + ":"
    out = []
    # Stack entries: (local name or None for foreign, mode). Modes: keep, unwrap (tag dropped,
    # children are paragraph content), drop (tag and everything inside dropped).
    stack = []
    pos = 0
    changed = False
    for m in TOKEN.finditer(xml):
        text = xml[pos:m.start()]
        pos = m.end()
        dropping = any(mode == "drop" for _, mode in stack)
        if text and not dropping:
            out.append(text)
        tok = m.group(0)
        if tok.startswith(("<!--", "<?", "<![CDATA[")):
            if not dropping:
                out.append(tok)
            continue
        closing = tok.startswith("</")
        self_closing = tok.endswith("/>")
        qname = NAME.match(tok).group(1)
        local = qname[len(p):] if qname.startswith(p) else None
        if closing:
            _, mode = stack.pop()
            if mode == "keep" and not dropping:
                out.append(tok)
            elif mode != "keep":
                changed = True
            continue
        parent_local, parent_mode = stack[-1] if stack else (None, "keep")
        in_runs = (parent_local == "p" and parent_mode == "keep") or (
            parent_mode == "unwrap" and parent_local in ("smartTag", "customXml", "sdtContent")
        )
        in_blocks = (parent_local in BLOCK_PARENTS and parent_mode == "keep") or (
            parent_mode == "unwrap-blocks" and parent_local in ("customXml", "sdtContent")
        )
        if dropping:
            mode = "drop"
        elif local in ("sdt", "customXml") and in_blocks:
            mode = "unwrap-blocks"
        elif parent_mode == "unwrap-blocks" and parent_local == "sdt":
            mode = "unwrap-blocks" if local == "sdtContent" else "drop"
        elif parent_mode == "unwrap-blocks" and local in PROPS:
            mode = "drop"
        elif local in WRAPPERS and in_runs:
            mode = "unwrap"
        elif parent_mode == "unwrap" and parent_local == "sdt":
            mode = "unwrap" if local == "sdtContent" else "drop"
        elif parent_mode == "unwrap" and local in PROPS:
            mode = "drop"
        else:
            mode = "keep"
        if mode != "keep":
            changed = True
        elif not dropping:
            out.append(tok)
        if not self_closing:
            stack.append((local, mode))
    out.append(xml[pos:])
    return "".join(out) if changed else xml


def style_spacing(styles: str) -> tuple:
    """(own spacing element by table style id, ids of paragraph styles that set spacing, the default paragraph style)."""
    own, based, kind, default = {}, {}, {}, None
    for m in re.finditer(r"<w:style\b([^>]*)>(.*?)</w:style>", styles, re.S):
        attrs, body = m.group(1), m.group(2)
        ids = re.search(r'w:styleId="([^"]*)"', attrs)
        if not ids:
            continue
        sid = ids.group(1)
        kind[sid] = (re.search(r'w:type="([^"]*)"', attrs) or [None, ""])[1]
        if kind[sid] == "paragraph" and re.search(r'w:default="(1|true)"', attrs):
            default = sid
        parent = re.search(r'<w:basedOn w:val="([^"]*)"', body)
        based[sid] = parent.group(1) if parent else None
        # The style's own properties, not those of its conditional formats (header row and so on).
        whole = re.sub(r"<w:tblStylePr\b.*?</w:tblStylePr>", "", body, flags=re.S)
        ppr = re.search(r"<w:pPr>(.*?)</w:pPr>", whole, re.S)
        spacing = re.search(r"<w:spacing\b[^>]*/>", ppr.group(1)) if ppr else None
        if spacing:
            own[sid] = spacing.group(0)

    def inherited(sid):
        seen = set()
        while sid and sid not in seen:
            seen.add(sid)
            if sid in own:
                return own[sid]
            sid = based.get(sid)
        return None

    of_table = {s: inherited(s) for s in kind if kind[s] == "table" and inherited(s)}
    return of_table, {s for s in kind if kind[s] == "paragraph" and inherited(s)}, default


def spell_table_spacing(xml: str, styles: str) -> str:
    if w_prefix(xml) != "w" or w_prefix(styles) != "w":
        return xml
    of_table, spaced, default = style_spacing(styles)
    if not of_table:
        return xml
    out, tables, pos, skip = [], [], 0, -1
    for m in TOKEN.finditer(xml):
        if m.start() < skip:
            continue
        tok = m.group(0)
        if tok == "</w:tbl>":
            tables.pop()
        elif re.match(r"<w:tbl[ >]", tok):
            tables.append(None)
        elif tables and tok.startswith("<w:tblStyle "):
            tables[-1] = of_table.get(re.search(r'w:val="([^"]*)"', tok).group(1))
        elif tables and tables[-1] and re.match(r"<w:p[ />]", tok):
            after = xml[m.end():]
            ppr = re.match(r"\s*<w:pPr>(.*?)</w:pPr>", after, re.S) if not tok.endswith("/>") else None
            inside = ppr.group(1) if ppr else ""
            named = re.search(r'<w:pStyle w:val="([^"]*)"', inside)
            if "<w:spacing " in re.sub(r"<w:rPr>.*?</w:rPr>", "", inside, flags=re.S):
                continue
            if (named.group(1) if named else default) in spaced:
                continue
            out.append(xml[pos:m.start()])
            if tok.endswith("/>"):
                out.append(tok[:-2].rstrip() + f"><w:pPr>{tables[-1]}</w:pPr></w:p>")
                pos = m.end()
            elif ppr:
                out.append(tok + f"<w:pPr>{inside}{tables[-1]}</w:pPr>")
                pos = skip = m.end() + ppr.end()
            else:
                out.append(tok + f"<w:pPr>{tables[-1]}</w:pPr>")
                pos = m.end()
    out.append(xml[pos:])
    return "".join(out)


def main(src: str, dst: str, layout: bool) -> None:
    with zipfile.ZipFile(src) as zin:
        parts = [(info, zin.read(info.filename)) for info in zin.infolist()]
    styles = next((d.decode("utf-8") for i, d in parts if i.filename == "word/styles.xml"), "") if layout else ""
    changed = False
    new_parts = []
    for info, data in parts:
        name = info.filename
        if name.startswith("word/") and name.endswith(".xml"):
            xml = data.decode("utf-8")
            fixed = unwrap(xml)
            if styles and name == "word/document.xml":
                fixed = spell_table_spacing(fixed, styles)
            if fixed != xml:
                changed = True
                data = fixed.encode("utf-8")
        new_parts.append((info, data))
    if not changed:
        print("unchanged")
        return
    with zipfile.ZipFile(dst, "w", zipfile.ZIP_DEFLATED) as zout:
        for info, data in new_parts:
            zout.writestr(info, data)
    print("changed")


if __name__ == "__main__":
    if sys.argv[1:] == ["--xml"]:
        sys.stdout.write(unwrap(sys.stdin.read()))
    elif sys.argv[1:2] == ["--spacing"]:
        with open(sys.argv[2], encoding="utf-8") as f:
            sys.stdout.write(spell_table_spacing(sys.stdin.read(), f.read()))
    else:
        args = [a for a in sys.argv[1:] if a != "--layout"]
        main(args[0], args[1], len(args) < len(sys.argv) - 1)
