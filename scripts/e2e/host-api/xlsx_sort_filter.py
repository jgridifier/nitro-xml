#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""End-to-end Playwright test for Excel Sort & Filter (#577).

Catches: missing Data tab / Home > Editing Sort & Filter commands, Ctrl+Shift+L toggle,
missing AutoFilter arrows or dropdown menu controls, value/blanks/search filtering,
copy including hidden rows, multi-step undo, sort moving header or breaking formulas,
or saved autoFilter failing to round-trip / reopen cleanly.
"""
import functools
import http.server
import io
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import zipfile
from contextlib import contextmanager
from pathlib import Path
import xml.etree.ElementTree as ET

sys.dont_write_bytecode = True
from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common

CHROME_CANDIDATES = [
    os.environ.get("HOST_API_CHROME", ""),
    common.CHROME,
    "/home/box/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell",
    "/home/box/.cache/ms-playwright/chromium_headless_shell-1248/chrome-headless-shell-linux64/chrome-headless-shell",
]


def chrome_exe():
    for c in CHROME_CANDIDATES:
        if c and os.path.exists(c):
            return c
    return None


def make_fixture_xlsx() -> bytes:
    """Build a minimal valid xlsx with header row, distinct values, a blank cell, and formulas."""
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr(
            "[Content_Types].xml",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>'
            '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
            '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
            '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>'
            "</Types>",
        )
        z.writestr(
            "_rels/.rels",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>'
            "</Relationships>",
        )
        z.writestr(
            "xl/_rels/workbook.xml.rels",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>'
            '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>'
            "</Relationships>",
        )
        z.writestr(
            "xl/workbook.xml",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" '
            'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">'
            '<sheets><sheet name="Sales" sheetId="1" r:id="rId1"/></sheets>'
            "</workbook>",
        )
        z.writestr(
            "xl/styles.xml",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
            '<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts>'
            '<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>'
            '<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>'
            '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>'
            '<cellXfs count="2">'
            '<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>'
            '<xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>'
            "</cellXfs>"
            "</styleSheet>",
        )
        rows_data = [
            ("Item", "Category", "Qty", "Double"),
            ("Cherry", "Fruit", 30, "=C2*2"),
            ("Apple", "Fruit", 10, "=C3*2"),
            ("Carrot", "Veg", 20, "=C4*2"),
            ("", "Herb", 5, "=C5*2"),
            ("Banana", "Fruit", 40, "=C6*2"),
        ]
        row_xml = []
        for idx, (a, b, c, d) in enumerate(rows_data, start=1):
            st = ' s="1"' if idx == 1 else ""
            cells = []
            if a:
                cells.append(f'<c r="A{idx}"{st} t="inlineStr"><is><t>{a}</t></is></c>')
            cells.append(f'<c r="B{idx}"{st} t="inlineStr"><is><t>{b}</t></is></c>')
            if isinstance(c, str):
                cells.append(f'<c r="C{idx}"{st} t="inlineStr"><is><t>{c}</t></is></c>')
            else:
                cells.append(f'<c r="C{idx}"{st}><v>{c}</v></c>')
            if idx == 1:
                cells.append(f'<c r="D{idx}"{st} t="inlineStr"><is><t>{d}</t></is></c>')
            else:
                cells.append(f'<c r="D{idx}"><f>{d[1:]}</f><v>{c * 2}</v></c>')
            row_xml.append(f'<row r="{idx}">{"".join(cells)}</row>')
        z.writestr(
            "xl/worksheets/sheet1.xml",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
            '<dimension ref="A1:D6"/>'
            '<cols><col min="1" max="4" width="14" customWidth="1"/></cols>'
            f'<sheetData>{"".join(row_xml)}</sheetData>'
            "</worksheet>",
        )
    return buf.getvalue()


def wait_settled(page):
    page.wait_for_function(
        """() => {
            const el = document.querySelector('nitro-xlsx');
            const sr = el && el.shadowRoot;
            return !!(sr && el.document && sr.querySelector('.xg-c'));
        }""",
        timeout=30000,
    )
    page.wait_for_timeout(350)


def cell_text(page, ref: str) -> str:
    return page.evaluate(
        """(ref) => {
            const sr = document.querySelector('nitro-xlsx').shadowRoot;
            const c = sr.querySelector(`[data-testid="cell-${ref}"]`);
            return c ? c.textContent : '';
        }""",
        ref,
    )


def arrow_count(page) -> int:
    return page.evaluate(
        """() => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-af').length"""
    )


def verify_saved_xlsx_with_libreoffice(saved_bytes: bytes):
    soffice = shutil.which("soffice")
    if not soffice:
        print("  SKIP LibreOffice check (soffice not found)", flush=True)
        return
    with tempfile.TemporaryDirectory() as tmp:
        src = Path(tmp) / "filtered.xlsx"
        src.write_bytes(saved_bytes)
        res = subprocess.run(
            [soffice, "--headless", "--convert-to", "xlsx", "--outdir", tmp + "/out", str(src)],
            capture_output=True,
            text=True,
            timeout=60,
        )
        assert res.returncode == 0, f"LibreOffice failed: {res.stderr}\n{res.stdout}"
        out_file = Path(tmp) / "out" / "filtered.xlsx"
        assert out_file.exists(), "LibreOffice produced no output xlsx"
    print("  PASS LibreOffice reopened saved xlsx cleanly", flush=True)


def run_test(page, base: str, shots_dir: Path | None):
    page.goto(f"{base}/demo/xlsx-full.html", wait_until="domcontentloaded", timeout=60000)
    wait_settled(page)

    # Load our deterministic fixture table via the demo file input.
    fixture_bytes = make_fixture_xlsx()
    page.locator(".ox input[type=file]").set_input_files(
        {"name": "sales.xlsx", "mimeType": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "buffer": fixture_bytes}
    )
    page.wait_for_function(
        """() => {
            const sr = document.querySelector('nitro-xlsx')?.shadowRoot;
            const c = sr && sr.querySelector('[data-testid="cell-A2"]');
            return c && c.textContent === 'Cherry';
        }""",
        timeout=15000,
    )
    page.wait_for_timeout(300)

    # 1. Verify Home > Editing > Sort & Filter and Data tab.
    page.locator('.ox .rbn [data-testid="ribbon-command-sort-filter"]').wait_for(state="visible")
    page.locator('.ox [data-testid="ribbon-tab-data"]').click()
    for tid in [
        "ribbon-command-data.sort-asc",
        "ribbon-command-data.sort-desc",
        "ribbon-command-data.filter",
        "ribbon-command-data.filter-clear",
        "ribbon-command-data.filter-reapply",
    ]:
        page.locator(f'.ox .rbn [data-testid="{tid}"]').wait_for(state="visible")
    print("  PASS Data tab and Home > Editing Sort & Filter visible", flush=True)

    # 2. Toggle AutoFilter with Ctrl+Shift+L, then off, then on with Data > Filter.
    page.locator("nitro-xlsx .v").click()
    page.wait_for_timeout(150)
    page.keyboard.press("Control+Shift+L")
    page.wait_for_function(
        "() => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-af').length === 4",
        timeout=8000,
    )
    assert page.locator('.ox .rbn [data-testid="ribbon-command-data.filter"]').get_attribute("aria-pressed") == "true"

    page.locator('.ox .rbn [data-testid="ribbon-command-data.filter"]').click()
    page.wait_for_function(
        "() => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-af').length === 0",
        timeout=8000,
    )
    assert page.locator('.ox .rbn [data-testid="ribbon-command-data.filter"]').get_attribute("aria-pressed") == "false"

    page.locator('.ox [data-testid="ribbon-tab-home"]').click()
    page.locator('.ox .rbn [data-testid="ribbon-command-sort-filter"]').click()
    page.locator('.ox .dm [data-testid="ribbon-command-data.filter"]').click()
    page.wait_for_function(
        "() => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-af').length === 4",
        timeout=8000,
    )
    page.locator('.ox [data-testid="ribbon-tab-data"]').click()
    print("  PASS Ctrl+Shift+L, Home > Editing, and Data > Filter toggle", flush=True)

    # 3. Open AutoFilter dropdown menu on column A: verify Search, Sort, Select All, checkboxes, Blanks.
    page.locator('nitro-xlsx [data-testid="autofilter-arrow-0"]').click()
    menu = page.locator('nitro-xlsx [data-testid="autofilter-menu"]')
    menu.wait_for(state="visible", timeout=5000)
    menu.locator('[data-testid="autofilter-sort-asc"]').wait_for(state="visible")
    menu.locator('[data-testid="autofilter-sort-desc"]').wait_for(state="visible")
    menu.locator('[data-testid="autofilter-select-all"]').wait_for(state="visible")
    menu.locator('[data-testid="autofilter-blanks"]').wait_for(state="visible")

    # Test Search inside menu.
    search = menu.locator('[data-testid="autofilter-search"]')
    search.fill("Ban")
    assert menu.locator('[data-testid="autofilter-value"]').count() == 1
    assert menu.locator('[data-testid="autofilter-value"]').first.locator("xpath=..").inner_text().strip() == "Banana"
    search.fill("")
    assert menu.locator('[data-testid="autofilter-value"]').count() == 4

    # Filter to Apple + Blanks.
    menu.locator('[data-testid="autofilter-select-all"]').uncheck()
    menu.locator('label.xg-af-item', has_text="Apple").locator("input").check()
    menu.locator('[data-testid="autofilter-blanks"]').check()
    if shots_dir is not None:
        page.set_viewport_size({"width": 1280, "height": 800})
        page.wait_for_timeout(150)
        page.screenshot(path=str(shots_dir / "xlsx-filter-1280x800.png"), animations="disabled")
    menu.locator('[data-testid="autofilter-ok"]').click()
    menu.wait_for(state="hidden", timeout=5000)

    # Non-matching rows (Cherry row 2, Carrot row 4, Banana row 6) must be hidden.
    page.wait_for_function(
        """() => {
            const sr = document.querySelector('nitro-xlsx').shadowRoot;
            return !sr.querySelector('[data-testid="cell-A2"]')
                && !!sr.querySelector('[data-testid="cell-A3"]')
                && !sr.querySelector('[data-testid="cell-A4"]')
                && !!sr.querySelector('[data-testid="cell-B5"]')
                && !sr.querySelector('[data-testid="cell-A6"]');
        }""",
        timeout=8000,
    )
    assert "xg-af-on" in (page.locator('nitro-xlsx [data-testid="autofilter-arrow-0"]').get_attribute("class") or "")
    if shots_dir is not None:
        page.set_viewport_size({"width": 1440, "height": 900})
        page.wait_for_timeout(200)
        page.screenshot(path=str(shots_dir / "xlsx-filter-1440x900.png"), animations="disabled")
        page.set_viewport_size({"width": 1280, "height": 800})
        page.wait_for_timeout(150)
    print("  PASS AutoFilter menu value + Blanks filter hides non-matching rows", flush=True)

    # 4. Copy skips hidden rows.
    copied = page.evaluate(
        """async () => {
            const el = document.querySelector('nitro-xlsx');
            await el.shellAction('select', 'A1:C6');
            const r = await el.shellAction('copy');
            return r.c;
        }"""
    )
    assert copied == "Item\tCategory\tQty\nApple\tFruit\t10\n\tHerb\t5", f"copy got {copied!r}"
    print("  PASS Copy of visible region skips hidden rows", flush=True)

    # 5. Undo filter in one step, then check Data > Clear.
    page.locator('.ox .qat [data-testid="ribbon-command-edit.undo"]').click()
    page.wait_for_function(
        "() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=\"cell-A2\"]')",
        timeout=8000,
    )
    assert cell_text(page, "A2") == "Cherry"
    print("  PASS One Undo restores filtered rows", flush=True)

    # Filter again and clear via Data > Clear.
    page.locator('nitro-xlsx [data-testid="autofilter-arrow-0"]').click()
    menu.wait_for(state="visible", timeout=5000)
    menu.locator('[data-testid="autofilter-select-all"]').uncheck()
    menu.locator('label.xg-af-item', has_text="Apple").locator("input").check()
    menu.locator('[data-testid="autofilter-ok"]').click()
    menu.wait_for(state="hidden", timeout=5000)
    page.wait_for_function(
        "() => !document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=\"cell-A2\"]')",
        timeout=8000,
    )
    page.locator('.ox .rbn [data-testid="ribbon-command-data.filter-clear"]').click()
    page.wait_for_function(
        "() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=\"cell-A2\"]')",
        timeout=8000,
    )
    assert arrow_count(page) == 4
    print("  PASS Data > Clear restores hidden rows and keeps AutoFilter arrows", flush=True)

    # 6. Sort A to Z / Z to A keeps header row in place and translates formulas.
    page.evaluate("() => document.querySelector('nitro-xlsx').shellAction('select', 'A2')")
    page.locator('.ox .rbn [data-testid="ribbon-command-data.sort-asc"]').click()
    page.wait_for_function(
        "() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=\"cell-A2\"]')?.textContent === 'Apple'",
        timeout=8000,
    )
    assert cell_text(page, "A1") == "Item", "header row moved!"
    assert cell_text(page, "D2") == "20", f"formula double for Apple expected 20, got {cell_text(page, 'D2')!r}"
    assert cell_text(page, "A5") == "Cherry"
    assert cell_text(page, "B6") == "Herb", "blank sort key must sort last"

    # Undo sort in one step.
    page.locator('.ox .qat [data-testid="ribbon-command-edit.undo"]').click()
    page.wait_for_function(
        "() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=\"cell-A2\"]')?.textContent === 'Cherry'",
        timeout=8000,
    )

    # Sort Z to A.
    page.locator('.ox .rbn [data-testid="ribbon-command-data.sort-desc"]').click()
    page.wait_for_function(
        "() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=\"cell-A3\"]')?.textContent === 'Carrot'",
        timeout=8000,
    )
    assert cell_text(page, "A1") == "Item"
    assert cell_text(page, "A2") == "Cherry"
    assert cell_text(page, "A5") == "Apple"
    print("  PASS Sort A to Z / Z to A + one-step Undo", flush=True)

    # Filter one value before saving to test full autoFilter + hidden-row save round-trip.
    page.locator('nitro-xlsx [data-testid="autofilter-arrow-0"]').click()
    menu.wait_for(state="visible", timeout=5000)
    menu.locator('[data-testid="autofilter-select-all"]').uncheck()
    menu.locator('label.xg-af-item', has_text="Cherry").locator("input").check()
    menu.locator('label.xg-af-item', has_text="Apple").locator("input").check()
    menu.locator('[data-testid="autofilter-ok"]').click()
    menu.wait_for(state="hidden", timeout=5000)

    # 7. Save round-trip + XML + LibreOffice check.
    saved = bytes(page.evaluate("async () => Array.from(await document.querySelector('nitro-xlsx').save())"))
    with zipfile.ZipFile(io.BytesIO(saved)) as z:
        s1 = z.read("xl/worksheets/sheet1.xml").decode("utf-8")
    assert "<autoFilter" in s1, "saved sheet1.xml missing <autoFilter>"
    root = ET.fromstring(s1)
    ns = {"x": "http://schemas.openxmlformats.org/spreadsheetml/2006/main"}
    af = root.find("x:autoFilter", ns)
    assert af is not None and af.attrib.get("ref") == "A1:D6", s1
    hidden_rows = [r.attrib["r"] for r in root.findall(".//x:row", ns) if r.attrib.get("hidden") == "1"]
    assert len(hidden_rows) == 3, f"expected 3 hidden rows in saved XML, got {hidden_rows}"
    verify_saved_xlsx_with_libreoffice(saved)

    # Reopen saved bytes in the viewer and verify arrows & hidden rows survive.
    page.locator(".ox input[type=file]").set_input_files(
        {"name": "filtered.xlsx", "mimeType": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "buffer": saved}
    )
    page.wait_for_function(
        """() => {
            const sr = document.querySelector('nitro-xlsx')?.shadowRoot;
            return sr && sr.querySelectorAll('.xg-af-on').length === 1
                && sr.querySelector('[data-testid="cell-A2"]')?.textContent === 'Cherry'
                && !sr.querySelector('[data-testid="cell-A3"]');
        }""",
        timeout=15000,
    )
    print("  PASS Save round-trip preserves autoFilter, sort order, and hidden rows", flush=True)


class DemoHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


@contextmanager
def demo_server(port: int = 0):
    common.assemble()
    with http.server.ThreadingHTTPServer(
        ("127.0.0.1", port), functools.partial(DemoHandler, directory=str(common.SITE))
    ) as srv:
        thread = threading.Thread(target=srv.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{srv.server_port}"
        finally:
            srv.shutdown()
            thread.join()


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 and sys.argv[1].isdigit() else 0
    exe = chrome_exe()
    shots_raw = os.environ.get("XLSX_FILTER_SHOTS", "")
    shots_dir = Path(shots_raw) if shots_raw else None
    if shots_dir is not None:
        shots_dir.mkdir(parents=True, exist_ok=True)
    with demo_server(port) as base, sync_playwright() as p:
        launch_args = {"args": ["--no-sandbox", "--disable-dev-shm-usage"]}
        if exe:
            launch_args["executable_path"] = exe
        browser = p.chromium.launch(**launch_args)
        try:
            context = browser.new_context(viewport={"width": 1280, "height": 800})
            context.grant_permissions(["clipboard-read", "clipboard-write"])
            page = context.new_page()
            page.on("pageerror", lambda e: (_ for _ in ()).throw(AssertionError(f"pageerror: {e}")))
            run_test(page, base, shots_dir)
            context.close()
        finally:
            browser.close()
    print("PASS xlsx_sort_filter", flush=True)


if __name__ == "__main__":
    main()
