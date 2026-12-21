# SPDX-License-Identifier: MIT
"""Product test: real-world decks and models through open, edit, save and reopen, checked against
LibreOffice and python-pptx / openpyxl.

    python3 -I tools/product-test/run.py [--build] [--pptx-only | --xlsx-only | --docx-only] [--out DIR]

Generates the large files (tools/product-test/*/make_*.py), runs each flow in tools/product-test/*/flows with the
Rust drivers (examples pptx_product_test and xlsx_product_test, release build), then:
  pptx  check_package.py on every saved deck (package integrity as PowerPoint's repair sees it, python-pptx reads
        it, LibreOffice renders it);
  xlsx  the saved workbook with its cached values stripped is recalculated by LibreOffice, and every formula value
        Nitro calculated after the edits is compared with LibreOffice's; openpyxl must load the saved file.
  docx  the flows run through the viewer's own entry points (example product_session: editorKey per typed
        character, shellAction, applyEdit, each followed by the frame, as the loader drives them), each key timed;
        the saved file is reopened and compared, python-docx must read it and LibreOffice must render it.
Writes DIR/report.json and prints a summary. Exit 1 when a flow step fails unexpectedly, a saved file has package
problems, or a value differs from LibreOffice outside the known differences listed in KNOWN below.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
TOOLS = os.path.join(ROOT, "tools", "product-test")
FIX = os.path.join(ROOT, "fixtures", "product-test")
EXAMPLES = os.path.join(ROOT, "rs", "target", "release", "examples")
SESSION_TARGET = os.path.join(ROOT, "rs", "target", "product-test")

# Cells where LibreOffice is not a fair reference, with the reason.
KNOWN = {
    "dcf.xlsx": [(r"^Sensitivity!((C|D|E|F|G)[4-8]|J[5-9])$",
                  "Excel data table (TABLE()): LibreOffice does not import it; the flow's invariants check it instead")],
    "large_model.xlsx": [(r"^Consolidated!", "3-D reference to a quoted sheet range ('BU01:BU30 Asia'!C3): LibreOffice's xlsx import gives #NAME?"),
                         (r"^BU01![C-L](3[1-9]|40)$", "Excel data table (TABLE()): LibreOffice does not import it")],
    "three_statement.xlsx": [(r"^(BS|CF|Debt|Income Statement|IS|Outputs)!", "circular interest: LibreOffice ignores the file's iterative-calc setting")],
}


def sh(cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, **kw)


def build():
    r = sh(["cargo", "build", "--release", "-q", "-p", "nitro-xml-pptx", "--example", "pptx_product_test",
            "-p", "nitro-xml-xlsx", "--example", "xlsx_product_test"], cwd=os.path.join(ROOT, "rs"))
    if r.returncode:
        sys.exit(r.stderr)
    # The session driver turns an engine refusal (a JsValue error, which panics off wasm) into a failed step, so
    # it needs unwinding panics: its own target dir, not the shipped release profile (panic = "abort", LTO).
    env = dict(os.environ, CARGO_TARGET_DIR=SESSION_TARGET, CARGO_PROFILE_RELEASE_PANIC="unwind",
               CARGO_PROFILE_RELEASE_LTO="false", CARGO_PROFILE_RELEASE_CODEGEN_UNITS="16")
    r = sh(["cargo", "build", "--release", "-q", "-p", "nitro-xml-wasm", "--example", "product_session"],
           cwd=os.path.join(ROOT, "rs"), env=env)
    if r.returncode:
        sys.exit(r.stderr)


def strip_cached(src, dst):
    """Copy an xlsx with every formula cell's cached <v> removed, so LibreOffice must calculate it."""
    with zipfile.ZipFile(src) as zin, zipfile.ZipFile(dst, "w", zipfile.ZIP_DEFLATED) as zout:
        for item in zin.infolist():
            data = zin.read(item.filename)
            if re.match(r"xl/worksheets/sheet\d+\.xml$", item.filename):
                s = data.decode()
                s = re.sub(r"(<c [^>]*>)(<f[^>]*/>|<f[^>]*>.*?</f>)<v>[^<]*</v>", r"\1\2", s)
                s = re.sub(r'(<c [^>]*?) t="(str|e|b|n)"([^>]*>)(<f)', r"\1\3\4", s)
                data = s.encode()
            zout.writestr(item, data)


def libreoffice_values(path):
    import openpyxl
    with tempfile.TemporaryDirectory() as d:
        stripped = os.path.join(d, "in.xlsx")
        strip_cached(path, stripped)
        sh(["soffice", "--headless", "--convert-to", "xlsx:Calc MS Excel 2007 XML", "--outdir",
            os.path.join(d, "out"), stripped], timeout=600)
        out = os.path.join(d, "out", "in.xlsx")
        if not os.path.exists(out):
            return None
        wb = openpyxl.load_workbook(out, data_only=True)
        return {f"{ws.title}!{c.coordinate}": c.value for ws in wb.worksheets for row in ws.iter_rows() for c in row
                if c.value is not None}


def close(a, b):
    import datetime
    if isinstance(b, datetime.datetime):  # openpyxl reads a date-formatted number as a datetime
        b = (b - datetime.datetime(1899, 12, 30)).total_seconds() / 86400
    if isinstance(a, dict) and "error" in a:  # Nitro writes an error value as {"error": "#N/A"}
        a = a["error"]
    if isinstance(a, bool) or isinstance(b, bool):
        return a == b
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(a - b) <= 1e-6 * max(abs(a), abs(b), 1.0)
    if isinstance(a, str) and isinstance(b, str):
        return a == b or (a.startswith("#") and b.startswith("#"))
    if a in (None, "") and b in (None, "", 0):
        return True
    return a == b


MARKER = re.compile(r"(^|\n)(\d+\.|[a-zA-Z]\.|[ivxIVX]+\.|•|–|-)\s")


def marker_only(diff):
    """A round-trip difference that is only list markers spelled out in the reopened text summary."""
    m = re.match(r'slide \d+ element \d+: (\[.*\]) -> (\[.*\])$', diff)
    if not m:
        return False
    a, b = json.loads(m.group(1)), json.loads(m.group(2))
    return a[0] == b[0] and MARKER.sub(r"\1", a[1]) == MARKER.sub(r"\1", b[1])


def gaps_of(flow_path):
    return {s["name"]: s["gap"] for s in json.load(open(flow_path))["steps"] if "gap" in s}


def run_pptx(out):
    sys.path.insert(0, os.path.join(TOOLS, "pptx"))
    from check_package import check
    results = []
    for flow in sorted(os.listdir(os.path.join(TOOLS, "pptx", "flows"))):
        spec = json.load(open(os.path.join(TOOLS, "pptx", "flows", flow)))
        deck = os.path.join(FIX, "pptx", spec["deck"]) if os.path.exists(os.path.join(FIX, "pptx", spec["deck"])) \
            else os.path.join(out, spec["deck"])
        saved = os.path.join(out, "saved_" + spec["deck"])
        r = sh([os.path.join(EXAMPLES, "pptx_product_test"), deck, os.path.join(TOOLS, "pptx", "flows", flow), saved])
        if r.returncode:
            results.append({"flow": flow, "fatal": r.stdout + r.stderr})
            continue
        rep = json.loads(r.stdout)
        rep["package"] = check(saved, libreoffice=True)
        rep["flow"] = flow
        rep["gaps"] = gaps_of(os.path.join(TOOLS, "pptx", "flows", flow))
        rep["markerOnlyDiffs"] = [d for d in rep["roundTripDiffs"] if marker_only(d)]
        rep["roundTripDiffs"] = [d for d in rep["roundTripDiffs"] if not marker_only(d)]
        results.append(rep)
    return results


def run_xlsx(out):
    import openpyxl
    results = []
    for flow in sorted(os.listdir(os.path.join(TOOLS, "xlsx", "flows"))):
        spec = json.load(open(os.path.join(TOOLS, "xlsx", "flows", flow)))
        model = os.path.join(FIX, "xlsx", spec["model"])
        if not os.path.exists(model):
            model = os.path.join(out, spec["model"])
        saved = os.path.join(out, "saved_" + spec["model"])
        vals = os.path.join(out, spec["model"] + ".values.json")
        r = sh([os.path.join(EXAMPLES, "xlsx_product_test"), model, os.path.join(TOOLS, "xlsx", "flows", flow), saved,
                vals], timeout=900)
        if r.returncode:
            results.append({"flow": flow, "fatal": r.stdout + r.stderr})
            continue
        rep = json.loads(r.stdout)
        rep["flow"] = flow
        rep["gaps"] = gaps_of(os.path.join(TOOLS, "xlsx", "flows", flow))
        try:
            openpyxl.load_workbook(saved)
            rep["openpyxl"] = "ok"
        except Exception as e:  # noqa: BLE001
            rep["openpyxl"] = f"{type(e).__name__}: {e}"
        ours = json.load(open(vals))
        rep["invariants"] = []
        for inv in spec.get("invariants", []):
            sheet, rng = inv["cells"].split("!")
            a, b = rng.split(":")
            ca, ra = re.match(r"([A-Z]+)(\d+)", a).groups()
            cb, rb = re.match(r"([A-Z]+)(\d+)", b).groups()
            from openpyxl.utils import column_index_from_string as ci, get_column_letter as gl
            if "matches" in inv:  # same-shaped range elsewhere that must hold the same values
                msheet, mstart = inv["matches"].split("!")
                cm, rm = re.match(r"([A-Z]+)(\d+)", mstart).groups()
                dc, dr = ci(cm) - ci(ca), int(rm) - int(ra)
            for c in range(ci(ca), ci(cb) + 1):
                for r_ in range(int(ra), int(rb) + 1):
                    key = f"{sheet}!{gl(c)}{r_}"
                    if "matches" in inv:
                        other = f"{msheet}!{gl(c + dc)}{r_ + dr}"
                        if not isinstance(ours.get(key), (int, float)) or not close(ours.get(key), ours.get(other)):
                            rep["invariants"].append(f"{key} = {ours.get(key)!r}, {other} = {ours.get(other)!r} ({inv['why']})")
                    elif not close(ours.get(key), inv["equals"]):
                        rep["invariants"].append(f"{key} = {ours.get(key)!r}, expected {inv['equals']} ({inv['why']})")
        lo = libreoffice_values(saved)
        known = KNOWN.get(spec["model"], [])
        mism, skipped = [], 0
        if lo is None:
            rep["libreoffice"] = "did not convert"
        else:
            for k, v in ours.items():
                if any(re.search(p, k) for p, _ in known):
                    skipped += 1
                    continue
                if not close(v, lo.get(k)):
                    mism.append(f"{k}: nitro {v!r}, LibreOffice {lo.get(k)!r}")
            rep["libreoffice"] = {"compared": len(ours) - skipped, "skipped": skipped, "mismatches": mism[:40],
                                  "mismatchCount": len(mism)}
        results.append(rep)
    return results


# A typing step whose median key takes longer than this (native release build; the browser's WebAssembly is
# slower) is listed as slow. Steps with a "slow" note are known and only reported.
SLOW_KEY_MS = 16.0


def run_docx(out):
    from docx import Document
    results = []
    for flow in sorted(os.listdir(os.path.join(TOOLS, "docx", "flows"))):
        path = os.path.join(TOOLS, "docx", "flows", flow)
        spec = json.load(open(path))
        doc = os.path.join(FIX, "docx", spec["doc"])
        if not os.path.exists(doc):
            doc = os.path.join(out, spec["doc"])
        saved = os.path.join(out, "saved_" + spec["doc"])
        r = sh([os.path.join(SESSION_TARGET, "release", "examples", "product_session"), doc, path, saved], timeout=900)
        try:
            rep = json.loads(r.stdout)
        except json.JSONDecodeError:
            results.append({"flow": flow, "fatal": r.stdout + r.stderr})
            continue
        rep["flow"] = flow
        rep["gaps"] = gaps_of(path)
        notes = {s["name"]: s["slow"] for s in spec["steps"] if "slow" in s}
        rep["slow"] = [f"{s['name']}: median key {s['keys']['medianMs']} ms" for s in rep["steps"]
                       if s.get("keys") and s["keys"]["medianMs"] > SLOW_KEY_MS and s["name"] not in notes]
        rep["knownSlow"] = [f"{s['name']}: median key {s['keys']['medianMs']} ms ({notes[s['name']]})"
                            for s in rep["steps"] if s.get("keys") and s["name"] in notes]
        if os.path.exists(saved):
            try:
                Document(saved)
                rep["pythonDocx"] = "ok"
            except Exception as e:  # noqa: BLE001
                rep["pythonDocx"] = f"{type(e).__name__}: {e}"
            with tempfile.TemporaryDirectory() as d:
                sh(["soffice", "--headless", "--convert-to", "pdf", "--outdir", d, saved], timeout=600)
                rep["libreoffice"] = "ok" if os.listdir(d) else "did not convert"
        results.append(rep)
    return results


def main():
    args = sys.argv[1:]
    out = args[args.index("--out") + 1] if "--out" in args else tempfile.mkdtemp(prefix="nitro-product-test-")
    os.makedirs(out, exist_ok=True)
    if "--build" in args:
        build()
    report = {}
    only = [a for a in args if a.endswith("-only")]
    if not only or "--docx-only" in only:
        sh([sys.executable, "-I", os.path.join(TOOLS, "docx", "make_docs.py"), out, "--large-only"])
        report["docx"] = run_docx(out)
    if not only or "--pptx-only" in only:
        # The committed decks are used as they are; the 324-slide deck is generated, not committed.
        gen = os.path.join(out, "gen-pptx")
        sh([sys.executable, "-I", os.path.join(TOOLS, "pptx", "make_decks.py"), gen])
        shutil.move(os.path.join(gen, "large_analytics.pptx"), os.path.join(out, "large_analytics.pptx"))
        report["pptx"] = run_pptx(out)
    if not only or "--xlsx-only" in only:
        gen = os.path.join(out, "gen-xlsx")
        sh([sys.executable, "-I", os.path.join(TOOLS, "xlsx", "make_models.py"), gen])
        shutil.move(os.path.join(gen, "large_model.xlsx"), os.path.join(out, "large_model.xlsx"))
        report["xlsx"] = run_xlsx(out)
    json.dump(report, open(os.path.join(out, "report.json"), "w"), indent=1)

    bad = 0
    for fmt, rows in report.items():
        for r in rows:
            if "fatal" in r:
                bad += 1
                print(f"[{fmt}] {r['flow']}: FATAL {r['fatal'][:300]}")
                continue
            gaps = r.get("gaps", {})
            fails = [s for s in r["steps"] if not s["ok"] and s["name"] not in gaps]
            known = [s for s in r["steps"] if not s["ok"] and s["name"] in gaps]
            line = f"[{fmt}] {r['flow']}: {len(r['steps'])} steps, {len(fails)} failed, {len(known)} known gaps"
            if fmt == "docx":
                problems = [x for x in (r.get("pythonDocx"), r.get("libreoffice")) if x != "ok"]
                line += (f"; open {r['openMs']} ms, save {r['saveMs']} ms; round-trip diffs "
                         f"{len(r.get('roundTripDiffs', []))}; slow typing {len(r['slow'])}; reader problems "
                         f"{len(problems)}")
                bad += len(fails) + len(r.get("roundTripDiffs", [])) + len(problems) + len(r["slow"])
                if "saveError" in r or "reopenError" in r:
                    bad += 1
                    line += f"; {r.get('saveError') or r.get('reopenError')}"
                for msg in r["slow"]:
                    print(f"    slow: {msg}")
                for msg in r["knownSlow"]:
                    print(f"    known slow: {msg}")
            elif fmt == "pptx":
                pk = r["package"]["problems"]
                line += (f"; open {r['editorOpenMs']} ms, save {r['saveMs']} ms; round-trip diffs "
                         f"{len(r['roundTripDiffs'])}; package problems {len(pk)}")
                bad += len(fails) + len(pk) + len(r["roundTripDiffs"])
            else:
                lo = r.get("libreoffice", {})
                mc = lo.get("mismatchCount", "?") if isinstance(lo, dict) else lo
                line += (f"; {r['formulas']} formulas, open {r['openMs']} ms, first calc {r['firstCalcMs']} ms, "
                         f"save {r['saveMs']} ms; round-trip diffs {len(r['roundTripDiffs'])}; "
                         f"vs LibreOffice mismatches {mc}")
                bad += len(fails) + (mc if isinstance(mc, int) else 1) + len(r["roundTripDiffs"]) + len(r["invariants"])
                for msg in r["invariants"]:
                    print(f"    invariant: {msg}")
            print(line)
            for s in fails:
                print(f"    step '{s['name']}' ({s.get('cmd', '')}): {s.get('error', '')}")
            for s in known:
                print(f"    known gap '{s['name']}': {gaps[s['name']]}")
            for d in r["roundTripDiffs"][:10]:
                print(f"    round trip: {d}")
    print(f"report: {os.path.join(out, 'report.json')}")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
