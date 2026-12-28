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

Usage: office_visible_docx.py IN OUT. Prints "changed" (OUT written) or "unchanged".
       office_visible_docx.py --xml < part.xml   (unwraps one XML part, for tests)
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


def main(src: str, dst: str) -> None:
    with zipfile.ZipFile(src) as zin:
        parts = [(info, zin.read(info.filename)) for info in zin.infolist()]
    changed = False
    new_parts = []
    for info, data in parts:
        name = info.filename
        if name.startswith("word/") and name.endswith(".xml"):
            xml = data.decode("utf-8")
            fixed = unwrap(xml)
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
    else:
        main(sys.argv[1], sys.argv[2])
