#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# Catches: regressions in host highlights API (#620 phase 1: xlsx + API surface).
"""Run after assembling _site. Variants derive only from MIT demo/samples files."""
import functools
import http.server
import os
import pathlib
import sys
import threading
import zipfile
from playwright.sync_api import sync_playwright

ROOT = pathlib.Path(__file__).resolve().parents[3]
OUT = ROOT / "_site/demo/host-api"
OUT.mkdir(parents=True, exist_ok=True)


def chrome_path():
    env = os.environ.get("HOST_API_CHROME")
    if env:
        return env
    default = "/home/box/.cache/ms-playwright/chromium_headless_shell-1254/chrome-headless-shell-linux64/chrome-headless-shell"
    return default if os.path.exists(default) else None


def build_variants():
    with zipfile.ZipFile(ROOT / "demo/samples/sample.xlsx") as z:
        parts = {n: z.read(n) for n in z.namelist()}

    # 1. two_sheets.xlsx: Sheet1 + Sheet2
    two = dict(parts)
    two["xl/workbook.xml"] = two["xl/workbook.xml"].replace(
        b"</sheets>",
        b'<sheet name="Sheet2" sheetId="2" r:id="hostSheet2"/></sheets>',
    )
    two["xl/_rels/workbook.xml.rels"] = two["xl/_rels/workbook.xml.rels"].replace(
        b"</Relationships>",
        b'<Relationship Id="hostSheet2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/></Relationships>',
    )
    two["[Content_Types].xml"] = two["[Content_Types].xml"].replace(
        b"</Types>",
        b'<Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>',
    )
    two["xl/worksheets/sheet2.xml"] = two["xl/worksheets/sheet1.xml"]
    with zipfile.ZipFile(OUT / "hl-two-sheets.xlsx", "w", zipfile.ZIP_DEFLATED) as z:
        for n, data in two.items():
            z.writestr(n, data)

    # 2. one_sheet.xlsx: original single-sheet workbook (Sheet2 removed for reload test)
    with zipfile.ZipFile(OUT / "hl-one-sheet.xlsx", "w", zipfile.ZIP_DEFLATED) as z:
        for n, data in parts.items():
            z.writestr(n, data)

    # 3. frozen.xlsx: top row frozen (ySplit="1")
    frozen = dict(parts)
    s1 = frozen["xl/worksheets/sheet1.xml"].decode("utf-8")
    pane = '<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews>'
    if "<sheetViews>" in s1:
        import re
        s1 = re.sub(r"<sheetViews>.*?</sheetViews>", pane, s1, flags=re.S)
    else:
        s1 = s1.replace("<sheetFormatPr", pane + "<sheetFormatPr", 1)
    frozen["xl/worksheets/sheet1.xml"] = s1.encode("utf-8")
    with zipfile.ZipFile(OUT / "hl-frozen.xlsx", "w", zipfile.ZIP_DEFLATED) as z:
        for n, data in frozen.items():
            z.writestr(n, data)


class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def open_page(browser, port, fmt="xlsx", readonly=False):
    page = browser.new_page(viewport={"width": 1440, "height": 900})
    page.set_default_timeout(20000)
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    ro = "true" if readonly else "false"
    page.goto(f"http://127.0.0.1:{port}/demo/host-api/highlights.html?f={fmt}&readonly={ro}")
    page.wait_for_function("document.querySelector('#status').textContent === 'loaded'")
    if fmt == "xlsx":
        page.wait_for_function("el.shadowRoot.querySelectorAll('.xg-hdr-col .xg-hd').length > 0")
    return page, errors


def check_alignment(page, hl_id, c0, r0, c1, r1, label):
    diff = page.evaluate(
        """({ id, c0, r0, c1, r1 }) => {
          const sr = el.shadowRoot;
          const hl = sr.querySelector(`.xg-hl[data-hl-id="${id}"]`);
          const colA = sr.querySelector(`.xg-hdr-col .xg-hd[data-index="${c0}"]`);
          const colB = sr.querySelector(`.xg-hdr-col .xg-hd[data-index="${c1}"]`);
          const rowA = sr.querySelector(`.xg-hdr-row .xg-hd[data-index="${r0}"]`);
          const rowB = sr.querySelector(`.xg-hdr-row .xg-hd[data-index="${r1}"]`);
          if (!hl || !colA || !colB || !rowA || !rowB) return { missing: true };
          const hr = hl.getBoundingClientRect();
          const ca = colA.getBoundingClientRect();
          const cb = colB.getBoundingClientRect();
          const ra = rowA.getBoundingClientRect();
          const rb = rowB.getBoundingClientRect();
          const exp = { left: ca.left - 1, top: ra.top - 1, right: cb.right, bottom: rb.bottom };
          return {
            dl: Math.abs(hr.left - exp.left),
            dt: Math.abs(hr.top - exp.top),
            dr: Math.abs(hr.right - exp.right),
            db: Math.abs(hr.bottom - exp.bottom),
            hr: { l: hr.left, t: hr.top, r: hr.right, b: hr.bottom },
            exp,
          };
        }""",
        {"id": hl_id, "c0": c0, "r0": r0, "c1": c1, "r1": r1},
    )
    assert not diff.get("missing"), f"{label}: missing DOM nodes for alignment check: {diff}"
    for k in ("dl", "dt", "dr", "db"):
        assert diff[k] <= 2.0, f"{label}: {k}={diff[k]} > 2px ({diff})"


def main():
    build_variants()
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 18050
    handler = functools.partial(Handler, directory=str(ROOT / "_site"))
    with http.server.ThreadingHTTPServer(("127.0.0.1", port), handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with sync_playwright() as p:
                chrome = chrome_path()
                browser = p.chromium.launch(
                    **({"executable_path": chrome} if chrome else {}),
                    args=["--no-sandbox", "--disable-dev-shm-usage"],
                )
                try:
                    # 1. Core xlsx tests
                    page, errors = open_page(browser, server.server_port, "xlsx")
                    page.evaluate("""async () => {
                      window.twoBytes = new Uint8Array(await (await fetch('hl-two-sheets.xlsx')).arrayBuffer());
                      window.oneBytes = new Uint8Array(await (await fetch('hl-one-sheet.xlsx')).arrayBuffer());
                      window.frozenBytes = new Uint8Array(await (await fetch('hl-frozen.xlsx')).arrayBuffer());
                      await el.loadBuffer(twoBytes.slice(), 'hl-two-sheets.xlsx');
                      await el.document.whenEditReady();
                      await el.document.tick();
                    }""")
                    page.wait_for_function("el.shadowRoot.querySelectorAll('.xg-hdr-col .xg-hd').length > 0")
                    page.wait_for_timeout(200)

                    before_save = bytes(page.evaluate("async () => Array.from(await el.save())"))
                    assert page.evaluate("el.dirty") is False

                    # Set two valid highlights + invalid addresses
                    res = page.evaluate("""async () => {
                      document.getElementById('chat').focus();
                      return el.setHighlights([
                        { id: 'h1', range: 'B3:C5', label: '1' },
                        { id: 'h2', range: 'Sheet2!E14:G14', color: '#0b6e4f', label: 'Variance' },
                        { id: 'badSheet', range: 'NoSuchSheet!A1' },
                        { id: 'badCell', range: 'XFE9999999' },
                        { id: 'badSyntax', range: 'not-a-range' },
                      ]);
                    }""")
                    assert res["applied"] == ["h1", "h2"], res
                    assert [d["id"] for d in res["dropped"]] == ["badSheet", "badCell", "badSyntax"], res
                    assert page.evaluate("document.activeElement.id") == "chat", "setHighlights stole focus"

                    # Active sheet only (h1 painted, h2 hidden on Sheet1) + stacking order (above cells, below selection)
                    dom_info = page.evaluate("""() => {
                      const sr = el.shadowRoot;
                      const h1 = sr.querySelector('.xg-hl[data-hl-id="h1"]');
                      const h2 = sr.querySelector('.xg-hl[data-hl-id="h2"]');
                      const overlay = sr.querySelector('.xg-q-main .xg-overlay');
                      const layer = overlay?.querySelector('.xg-hl-layer');
                      const outline = overlay?.querySelector('.xg-outline');
                      const children = overlay ? Array.from(overlay.children) : [];
                      return {
                        h1: !!h1,
                        h2: !!h2,
                        badge: h1?.querySelector('.xg-hl-badge')?.textContent,
                        layerBeforeSelection: children.indexOf(layer) >= 0 && children.indexOf(layer) < children.indexOf(outline),
                        borderColor: h1 ? getComputedStyle(h1).borderTopColor : null,
                      };
                    }""")
                    assert dom_info["h1"] and not dom_info["h2"], dom_info
                    assert dom_info["badge"] == "1", dom_info
                    assert dom_info["layerBeforeSelection"], dom_info

                    # Alignment at initial, scrolled, and zoomed states
                    check_alignment(page, "h1", 1, 2, 2, 4, "initial B3:C5")
                    page.evaluate("el.setPosition({ scrollLeft: 64, scrollTop: 20 })")
                    page.wait_for_timeout(150)
                    check_alignment(page, "h1", 1, 2, 2, 4, "scrolled B3:C5")
                    page.evaluate("el.setPosition({ scrollLeft: 0, scrollTop: 0, zoom: 150 })")
                    page.wait_for_timeout(150)
                    check_alignment(page, "h1", 1, 2, 2, 4, "zoom 150 B3:C5")
                    page.evaluate("el.setPosition({ zoom: 100 })")
                    page.wait_for_timeout(150)

                    # Sheet switch
                    page.evaluate("el.setPosition({ sheet: 'Sheet2' })")
                    page.wait_for_timeout(150)
                    assert page.evaluate("!!el.shadowRoot.querySelector('.xg-hl[data-hl-id=\"h2\"]')")
                    assert not page.evaluate("!!el.shadowRoot.querySelector('.xg-hl[data-hl-id=\"h1\"]')")
                    check_alignment(page, "h2", 4, 13, 6, 13, "Sheet2 E14:G14")

                    # Back to Sheet1, select A2, focus chat, reveal far offscreen highlight on Sheet1 & Sheet2
                    page.evaluate("el.setPosition({ sheet: 'Sheet1', scrollLeft: 0, scrollTop: 0 })")
                    page.wait_for_timeout(150)
                    a2 = page.evaluate("""() => {
                      const sr = el.shadowRoot;
                      const c = sr.querySelector('.xg-hdr-col .xg-hd[data-index="0"]').getBoundingClientRect();
                      const r = sr.querySelector('.xg-hdr-row .xg-hd[data-index="1"]').getBoundingClientRect();
                      return { x: c.left + c.width / 2, y: r.top + r.height / 2 };
                    }""")
                    page.mouse.click(a2["x"], a2["y"])
                    page.wait_for_timeout(150)
                    assert page.evaluate("el.getSelection()").get("range") == "A2"

                    page.evaluate("""async () => {
                      await el.addHighlights([{ id: 'far', range: 'Z80:AA82', label: 'Far' }]);
                      document.getElementById('chat').focus();
                      const ok = await el.revealHighlight('far');
                      if (!ok) throw new Error('revealHighlight returned false');
                    }""")
                    page.wait_for_timeout(150)
                    assert page.evaluate("el.getSelection()").get("range") == "A2", "revealHighlight changed selection"
                    assert page.evaluate("document.activeElement.id") == "chat", "revealHighlight stole focus"
                    far_visible = page.evaluate("""() => {
                      const sr = el.shadowRoot;
                      const q = sr.querySelector('.xg-q-main').getBoundingClientRect();
                      const hl = sr.querySelector('.xg-hl[data-hl-id="far"]')?.getBoundingClientRect();
                      return hl && hl.left >= q.left - 2 && hl.right <= q.right + 2 && hl.top >= q.top - 2 && hl.bottom <= q.bottom + 2;
                    }""")
                    assert far_visible, "far highlight was not scrolled into view"

                    # Reveal cross-sheet (h2 on Sheet2)
                    assert page.evaluate("el.revealHighlight('h2')") is True
                    page.wait_for_timeout(150)
                    assert page.evaluate("el.getPosition().sheetName") == "Sheet2"
                    assert page.evaluate("document.activeElement.id") == "chat"

                    # Click event + underlying Excel cell selection
                    assert page.evaluate("el.revealHighlight('h1')") is True
                    page.wait_for_timeout(150)
                    page.evaluate("window.hlClicks = []")
                    b4 = page.evaluate("""() => {
                      const sr = el.shadowRoot;
                      const c = sr.querySelector('.xg-hdr-col .xg-hd[data-index="1"]').getBoundingClientRect();
                      const r = sr.querySelector('.xg-hdr-row .xg-hd[data-index="3"]').getBoundingClientRect();
                      return { x: c.left + c.width / 2, y: r.top + r.height / 2 };
                    }""")
                    page.mouse.click(b4["x"], b4["y"])
                    page.wait_for_timeout(200)
                    clicks = page.evaluate("window.hlClicks")
                    assert clicks == [{"id": "h1", "range": "B3:C5"}], f"unexpected click events: {clicks}"
                    assert page.evaluate("el.getSelection()").get("range") == "B4", "plain click did not select cell underneath"

                    # Dirty stays false, zero nitro-change, save bytes identical
                    assert page.evaluate("el.dirty") is False
                    assert page.evaluate("window.hostChanges") == []
                    after_save = bytes(page.evaluate("async () => Array.from(await el.save())"))
                    assert before_save == after_save, "save() bytes changed after highlighting!"

                    # Reload keeps valid highlights, drops highlights on missing sheets
                    page.evaluate("async () => el.reload(oneBytes.slice())")
                    page.wait_for_timeout(250)
                    kept_ids = page.evaluate("el.getHighlights().map(h => h.id)")
                    assert kept_ids == ["h1", "far"], f"unexpected post-reload highlights: {kept_ids}"
                    assert page.evaluate("!!el.shadowRoot.querySelector('.xg-hl[data-hl-id=\"h1\"]')")

                    # removeHighlight + clearHighlights
                    assert page.evaluate("el.removeHighlight('far')") is True
                    assert page.evaluate("el.getHighlights().map(h => h.id)") == ["h1"]
                    page.evaluate("el.clearHighlights()")
                    assert page.evaluate("el.getHighlights()") == []
                    assert not page.evaluate("!!el.shadowRoot.querySelector('.xg-hl')")

                    # 2. Frozen panes (viewer mode renders xg-q-top freeze quadrant)
                    fpage, ferrors = open_page(browser, server.server_port, "xlsx", readonly=True)
                    fpage.evaluate("""async () => {
                      const frozenBytes = new Uint8Array(await (await fetch('hl-frozen.xlsx')).arrayBuffer());
                      await el.loadBuffer(frozenBytes, 'hl-frozen.xlsx');
                      await el.document.tick();
                      await el.setHighlights([
                        { id: 'hdr', range: 'B1:D1', label: 'Hdr' },
                        { id: 'body', range: 'B5:D6', label: 'Body' },
                      ]);
                    }""")
                    fpage.wait_for_timeout(200)
                    top_before = fpage.evaluate("el.shadowRoot.querySelector('.xg-q-top .xg-hl[data-hl-id=\"hdr\"]').getBoundingClientRect().top")
                    body_before = fpage.evaluate("el.shadowRoot.querySelector('.xg-q-main .xg-hl[data-hl-id=\"body\"]').getBoundingClientRect().top")
                    fpage.evaluate("el.setPosition({ scrollTop: 60 })")
                    fpage.wait_for_timeout(150)
                    top_after = fpage.evaluate("el.shadowRoot.querySelector('.xg-q-top .xg-hl[data-hl-id=\"hdr\"]').getBoundingClientRect().top")
                    body_after = fpage.evaluate("el.shadowRoot.querySelector('.xg-q-main .xg-hl[data-hl-id=\"body\"]').getBoundingClientRect().top")
                    assert abs(top_after - top_before) <= 1.0, (top_before, top_after)
                    assert body_before - body_after >= 50.0, (body_before, body_after)
                    assert not ferrors, f"frozen page errors: {ferrors}"
                    fpage.close()

                    # 3. Perf sanity: 200 highlights set + scroll repaint
                    perf = page.evaluate("""async () => {
                      const list = Array.from({ length: 200 }, (_, i) => {
                        const r = i + 1;
                        return { id: 'p' + i, range: `A${r}:C${r}`, label: String(i + 1) };
                      });
                      const longTasks = [];
                      const obs = new PerformanceObserver((entries) => {
                        for (const e of entries.getEntries()) longTasks.push(e.duration);
                      });
                      try { obs.observe({ entryTypes: ['longtask'] }); } catch {}
                      const t0 = performance.now();
                      await el.setHighlights(list);
                      const setMs = performance.now() - t0;
                      const scrollTimes = [];
                      for (let s = 1; s <= 5; s++) {
                        const ts = performance.now();
                        await el.setPosition({ scrollTop: s * 100 });
                        scrollTimes.push(performance.now() - ts);
                      }
                      await new Promise(r => setTimeout(r, 50));
                      obs.disconnect();
                      return { setMs, maxScrollMs: Math.max(...scrollTimes), longTasks };
                    }""")
                    print(f"perf(200 highlights): setMs={perf['setMs']:.1f} maxScrollMs={perf['maxScrollMs']:.1f} longTasks={perf['longTasks']}", flush=True)
                    assert not errors, f"xlsx page errors: {errors}"
                    page.close()

                    # 4. docx / pptx drop all with documented phase-2 reason
                    for fmt in ("docx", "pptx"):
                        page, errors = open_page(browser, server.server_port, fmt)
                        res = page.evaluate("el.setHighlights([{ id: 'x', range: 'A1:B2' }])")
                        assert res == {
                            "applied": [],
                            "dropped": [{"id": "x", "reason": "not supported yet (phase 2, #620)"}],
                        }, (fmt, res)
                        assert page.evaluate("el.getHighlights()") == []
                        assert page.evaluate("el.revealHighlight('x')") is False
                        assert not errors, (fmt, errors)
                        page.close()

                    print("PASS: highlights e2e (paint, scroll/zoom align, sheet switch, frozen panes, reveal, click, dirty/save, reload, invalid drop, docx/pptx, perf)")
                finally:
                    browser.close()
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    main()
