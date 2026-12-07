#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Regenerates the audit block of docs/formula-coverage.md.

    python3 scripts/formula_coverage/generate.py --names rust-names.tsv [--check]

`rust-names.tsv` is `xlsx_editor_recalc --names` (name<TAB>category). The block between the
GENERATED markers is rewritten; with --check the script fails when the file would change.
"""
import argparse
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
DOC = os.path.join(HERE, "..", "..", "docs", "formula-coverage.md")
BEGIN = "<!-- BEGIN GENERATED: scripts/formula_coverage/generate.py -->"
END = "<!-- END GENERATED -->"
CATEGORIES = [
    "Math & Trig", "Statistical", "Lookup & Reference", "Text", "Logical", "Date & Time",
    "Financial", "Information", "Engineering", "Database",
]
DYNAMIC = (
    "FILTER SORT SORTBY UNIQUE SEQUENCE RANDARRAY XLOOKUP XMATCH LET LAMBDA MAP REDUCE SCAN "
    "BYROW BYCOL MAKEARRAY VSTACK HSTACK TAKE DROP CHOOSECOLS CHOOSEROWS TOCOL TOROW WRAPCOLS "
    "WRAPROWS EXPAND TEXTSPLIT TEXTBEFORE TEXTAFTER ARRAYTOTEXT GROUPBY PIVOTBY"
).split()


def read_tsv(path):
    rows = []
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            line = line.rstrip("\n")
            if line and not line.startswith("#"):
                rows.append(line.split("\t"))
    return rows


def read_words(path):
    out = []
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            if not line.startswith("#"):
                out.extend(line.split())
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--names", required=True)
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args()

    registry = {row[0].upper() for row in read_tsv(args.names)}
    excel = {}
    excluded = []
    for name, cat in read_tsv(os.path.join(HERE, "excel_functions.tsv")):
        if name.endswith("*"):
            excluded.append(name.rstrip("*"))
        else:
            excel[name] = cat
    extensions = set(read_words(os.path.join(HERE, "rust_extensions.txt")))
    partial = {r[0]: r[1] for r in read_tsv(os.path.join(HERE, "partial.tsv"))}
    notes = {r[0]: r[1] for r in read_tsv(os.path.join(HERE, "missing_notes.tsv"))}
    before = registry - extensions

    def state(name, have):
        if name not in have:
            return "missing"
        return "partial" if name in partial and have is registry else "implemented"

    lines = [BEGIN, "", "## Excel coverage audit", ""]
    lines.append(
        "Reference: Microsoft's \"Excel functions by category\" list (%d functions; web, cloud and "
        "add-in functions such as STOCKHISTORY, IMAGE, WEBSERVICE, CUBE*, RTD are excluded)."
        % len(excel)
    )
    lines.append("")
    lines.append("| Category | Excel | Implemented | Partial | Missing | Implemented before extra.rs |")
    lines.append("|---|---:|---:|---:|---:|---:|")
    totals = [0, 0, 0, 0, 0]
    for cat in CATEGORIES:
        names = sorted(n for n, c in excel.items() if c == cat)
        full = sum(1 for n in names if n in registry and n not in partial)
        part = sum(1 for n in names if n in registry and n in partial)
        miss = len(names) - full - part
        prior = sum(1 for n in names if n in before)
        for i, v in enumerate((len(names), full, part, miss, prior)):
            totals[i] += v
        lines.append(f"| {cat} | {len(names)} | {full} | {part} | {miss} | {prior} |")
    lines.append("| **Total** | **%d** | **%d** | **%d** | **%d** | **%d** |" % tuple(totals))
    lines.append("")
    total, full, part, miss, prior = totals
    lines.append(
        f"Callable (implemented + partial): {full + part} of {total} "
        f"({100.0 * (full + part) / total:.1f}%), up from {prior} ({100.0 * prior / total:.1f}%)."
    )
    lines.append("")

    dyn = [n for n in DYNAMIC]
    dyn_have = [n for n in dyn if n in registry]
    lines.append("### Dynamic array family")
    lines.append("")
    lines.append(
        f"{len(dyn_have)} of {len(dyn)} implemented"
        + (": missing " + ", ".join(sorted(set(dyn) - set(dyn_have))) if len(dyn_have) < len(dyn) else "")
        + ". Spill, `#SPILL!` on obstruction, spill references (`A1#`), `_xlfn.`/`_xlws.` prefixes and "
        "the `cm` / XLDAPR metadata are covered in the next section."
    )
    lines.append("")

    lines.append("### Missing")
    lines.append("")
    lines.append("| Function | Category | Why |")
    lines.append("|---|---|---|")
    missing = sorted(n for n in excel if n not in registry)
    for n in missing:
        lines.append(f"| {n} | {excel[n]} | {notes.get(n, '')} |")
    if not missing:
        lines.append("| none | | |")
    lines.append("")
    lines.append("### Partial")
    lines.append("")
    lines.append("| Function | Gap |")
    lines.append("|---|---|")
    for n in sorted(partial):
        if n in registry:
            lines.append(f"| {n} | {partial[n]} |")
    lines.append("")

    prio = read_words(os.path.join(HERE, "priority.txt"))
    lines.append("### Usage-weighted priority list")
    lines.append("")
    ok = [n for n in prio if n in registry and n not in partial]
    lines.append(
        f"{len(ok)} of {len(prio)} implemented in full: " + ", ".join(ok) + "."
    )
    bad = [n for n in prio if n not in ok]
    if bad:
        lines.append("")
        lines.append("Not fully implemented: " + ", ".join(bad) + ".")
    lines.append("")
    lines.append("### Registry extensions beyond upstream")
    lines.append("")
    lines.append(
        "Upstream `FUNCTION_CATALOG` has 481 functions. The Rust registry has %d: the 481 plus %d in "
        "`fns/extra.rs`: %s." % (len(registry), len(extensions), ", ".join(sorted(extensions)))
    )
    lines.append("")
    lines.append(END)
    block = "\n".join(lines)

    with open(DOC, encoding="utf-8") as fh:
        doc = fh.read()
    if BEGIN in doc and END in doc:
        head = doc[: doc.index(BEGIN)]
        tail = doc[doc.index(END) + len(END):]
        new = head + block + tail
    else:
        marker = "## Ported families"
        at = doc.index(marker)
        new = doc[:at] + block + "\n\n" + doc[at:]
    if args.check:
        if new != doc:
            print("formula-coverage: docs/formula-coverage.md is stale; run scripts/formula_coverage/generate.py", file=sys.stderr)
            return 1
        print("formula-coverage: audit block is current")
        return 0
    with open(DOC, "w", encoding="utf-8") as fh:
        fh.write(new)
    print(f"formula-coverage: wrote {DOC}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
