#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Format Painter and Clear All Formatting in Excel, Word and PowerPoint (#589).

Real clicks on the full Office frame; every result is read back from the bytes the element saves.
Per app: paint once, sticky paint, Esc, clear, undo and a save -> reopen round trip.
"""
import io
import os
import re
import sys
import zipfile
from pathlib import Path

from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
import functools
import http.server
import threading
from contextlib import contextmanager

from common import CHROME, ROOT, SITE, assemble  # noqa: E402


class _Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


@contextmanager
def server():
    # The Office demo pages boot from an inline module, so this uses no CSP (csp.py covers that).
    assemble()
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(_Quiet, directory=str(SITE))) as srv:
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            yield f"http://127.0.0.1:{srv.server_port}"
        finally:
            srv.shutdown()


SHOTS = ROOT / "docs" / "pr-shots"
VIEWPORTS = [(1280, 800), (1440, 900)]
TAGS = {"xlsx": "nitro-xlsx", "docx": "nitro-docx", "pptx": "nitro-pptx"}


def expect(actual, expected, message):
    assert actual == expected, f"{message}: expected {expected!r}, got {actual!r}"


def open_app(browser, base, fmt, size=(1440, 900)):
    page = browser.new_page(viewport={"width": size[0], "height": size[1]}, accept_downloads=True)
    page.on("pageerror", lambda e: (_ for _ in ()).throw(AssertionError(f"page error: {e}")))
    page.goto(f"{base}/demo/{fmt}-full.html")
    page.wait_for_function(
        "(tag) => { const el = document.querySelector(tag); return !!(el && el.document && el.shadowRoot && "
        "el.shadowRoot.querySelector('.dve-print-line, .xg-c, [aria-roledescription=slide], .pptxv-text')); }",
        arg=TAGS[fmt], timeout=60000)
    page.evaluate("(tag) => document.querySelector(tag).document.whenEditReady()", TAGS[fmt])
    page.wait_for_timeout(600)
    return page


def saved(page, fmt):
    data = page.evaluate("async (tag) => Array.from(await document.querySelector(tag).save())", TAGS[fmt])
    return zipfile.ZipFile(io.BytesIO(bytes(data)))


def ribbon(page, cmd):
    page.locator(f'.rb[data-testid="ribbon-command-{cmd}"]').click()
    page.wait_for_timeout(350)


def undo(page):
    page.locator('.ib[data-testid="ribbon-command-edit.undo"]').click()
    page.wait_for_timeout(500)


def painter_on(page, fmt):
    return page.evaluate("(tag) => document.querySelector(tag).hasAttribute('data-painter')", TAGS[fmt])


def doc_focused(page, fmt):
    return page.evaluate(
        "(tag) => { const el = document.querySelector(tag); return document.activeElement === el || "
        "!!(el.shadowRoot && el.shadowRoot.activeElement); }", TAGS[fmt])


def shot(page, name, size):
    out = SHOTS / os.environ.get("PR_NUMBER", "wip")
    out.mkdir(parents=True, exist_ok=True)
    page.screenshot(path=str(out / f"{name}-{size[0]}x{size[1]}.png"))


# ---- xlsx -------------------------------------------------------------------------------------
def cell_point(page, row, col):
    box = page.evaluate("""() => {
        const sr = document.querySelector('nitro-xlsx').shadowRoot;
        const g = sr.querySelector('.xg-root');
        const r = g && g.getBoundingClientRect();
        return r && r.width ? {x: r.x, y: r.y} : null;
    }""")
    assert box, "grid missing"
    return box["x"] + 33 + col * 64 + 32, box["y"] + 20 + row * 20 + 10


def click_cell(page, row, col, dbl=False):
    x, y = cell_point(page, row, col)
    (page.mouse.dblclick if dbl else page.mouse.click)(x, y)
    page.wait_for_timeout(250)


def xlsx_cell_styles(zf, sheet="xl/worksheets/sheet1.xml"):
    """cell ref -> (bold, fill rgb or None) from the saved package."""
    styles = zf.read("xl/styles.xml").decode()
    fonts = re.findall(r"<font\b.*?</font>|<font/>", re.search(r"<fonts\b.*?</fonts>", styles, re.S).group(0), re.S)
    fills = re.findall(r"<fill>.*?</fill>", re.search(r"<fills\b.*?</fills>", styles, re.S).group(0), re.S)
    xfs = re.findall(r"<xf\b[^>]*?(?:/>|>.*?</xf>)", re.search(r"<cellXfs\b.*?</cellXfs>", styles, re.S).group(0), re.S)
    out = {}
    for ref, attrs in re.findall(r'<c r="([A-Z]+\d+)"([^>]*)', zf.read(sheet).decode()):
        m = re.search(r's="(\d+)"', attrs)
        if not m:
            out[ref] = (False, None)
            continue
        xf = xfs[int(m.group(1))]
        font = fonts[int(re.search(r'fontId="(\d+)"', xf).group(1))]
        fill = fills[int(re.search(r'fillId="(\d+)"', xf).group(1))]
        rgb = re.search(r'fgColor rgb="([0-9A-Fa-f]+)"', fill)
        out[ref] = ("<b/>" in font or "<b " in font, rgb.group(1) if rgb else None)
    return out


def xlsx_flow(browser, base):
    page = open_app(browser, base, "xlsx")
    click_cell(page, 1, 1)  # B2 is the source: bold, then Format Painter
    ribbon(page, "home.bold")
    expect(xlsx_cell_styles(saved(page, "xlsx")).get("B2", (False,))[0], True, "xlsx source is bold")

    # paint once: one click on the brush, one click on the target
    ribbon(page, "home.format-painter")
    expect(painter_on(page, "xlsx"), True, "xlsx brush armed after one click")
    click_cell(page, 4, 4)
    expect(painter_on(page, "xlsx"), False, "xlsx single paint disarms the brush")
    expect(xlsx_cell_styles(saved(page, "xlsx")).get("E5", (False,))[0], True, "xlsx E5 painted bold")
    click_cell(page, 5, 4)
    expect(xlsx_cell_styles(saved(page, "xlsx")).get("E6", (False,))[0], False, "xlsx second click paints nothing")

    # one undo step reverts the paint
    undo(page)
    expect(xlsx_cell_styles(saved(page, "xlsx")).get("E5", (False,))[0], False, "xlsx undo reverts the paint")

    # sticky: double click, paint two cells, Esc
    click_cell(page, 1, 1)
    page.locator('.rb[data-testid="ribbon-command-home.format-painter"]').dblclick()
    page.wait_for_timeout(500)
    expect(painter_on(page, "xlsx"), True, "xlsx brush sticky after double click")
    click_cell(page, 6, 2)
    click_cell(page, 7, 3)
    expect(painter_on(page, "xlsx"), True, "xlsx brush stays on while sticky")
    styles = xlsx_cell_styles(saved(page, "xlsx"))
    expect((styles.get("C7", (False,))[0], styles.get("D8", (False,))[0]), (True, True), "xlsx sticky painted both")
    page.keyboard.press("Escape")
    page.wait_for_timeout(250)
    expect(painter_on(page, "xlsx"), False, "xlsx Esc ends sticky mode")
    expect(doc_focused(page, "xlsx"), True, "xlsx focus returns to the document")
    click_cell(page, 9, 5)
    expect(xlsx_cell_styles(saved(page, "xlsx")).get("F10", (False,))[0], False, "xlsx nothing is painted after Esc")

    # clear
    click_cell(page, 6, 2)
    ribbon(page, "home.clear-formats")
    expect(xlsx_cell_styles(saved(page, "xlsx")).get("C7", (False,))[0], False, "xlsx clear formats")
    undo(page)
    expect(xlsx_cell_styles(saved(page, "xlsx")).get("C7", (False,))[0], True, "xlsx undo restores cleared format")

    # keyboard: Ctrl+Shift+C / Ctrl+Shift+V
    click_cell(page, 1, 1)
    page.keyboard.press("Control+Shift+C")
    page.wait_for_timeout(250)
    click_cell(page, 12, 6)
    page.keyboard.press("Control+Shift+V")
    page.wait_for_timeout(400)
    expect(xlsx_cell_styles(saved(page, "xlsx")).get("G13", (False,))[0], True, "xlsx Ctrl+Shift+C/V paints")
    for size in VIEWPORTS:
        page.set_viewport_size({"width": size[0], "height": size[1]})
        page.wait_for_timeout(300)
        shot(page, "xlsx-format-painter", size)
    page.close()


# ---- docx -------------------------------------------------------------------------------------
def docx_runs(zf):
    xml = zf.read("word/document.xml").decode()
    paras = re.findall(r"<w:p[ >].*?</w:p>", xml, re.S)
    return [(re.sub(r"<[^>]+>", "", p), p) for p in paras]


def docx_para(zf, text):
    for t, p in docx_runs(zf):
        if text in t:
            return p
    raise AssertionError(f"paragraph {text!r} missing")


def line_point(page, index):
    return page.evaluate("""(i) => {
        const lines = [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-line')];
        const r = lines[i].getBoundingClientRect();
        return {x: r.x + Math.min(60, r.width / 2), y: r.y + r.height / 2, text: lines[i].textContent};
    }""", index)


def docx_flow(browser, base):
    page = open_app(browser, base, "docx")
    src = line_point(page, 0)
    dst = line_point(page, 3)
    other = line_point(page, 5)
    page.mouse.click(src["x"], src["y"])
    page.wait_for_timeout(300)
    ribbon(page, "home.bold")
    ribbon(page, "home.align-center")
    p = docx_para(saved(page, "docx"), src["text"].lstrip("•‣◦ \u2022\t").strip()[:12])
    assert "<w:b/>" in p and 'w:jc w:val="center"' in p, p
    ribbon(page, "home.format-painter")
    expect(painter_on(page, "docx"), True, "docx brush armed")
    page.mouse.click(dst["x"], dst["y"])
    page.wait_for_timeout(600)
    expect(painter_on(page, "docx"), False, "docx single paint disarms")
    q = docx_para(saved(page, "docx"), dst["text"].lstrip("•‣◦ \u2022\t").strip()[:12])
    assert "<w:b/>" in q and 'w:jc w:val="center"' in q, q
    undo(page)
    q = docx_para(saved(page, "docx"), dst["text"].lstrip("•‣◦ \u2022\t").strip()[:12])
    assert "<w:b/>" not in q, "docx undo reverts the paint"

    # sticky + Esc
    page.mouse.click(src["x"], src["y"])
    page.wait_for_timeout(300)
    page.locator('.rb[data-testid="ribbon-command-home.format-painter"]').dblclick()
    page.wait_for_timeout(500)
    expect(painter_on(page, "docx"), True, "docx sticky")
    page.mouse.click(dst["x"], dst["y"])
    page.wait_for_timeout(500)
    expect(painter_on(page, "docx"), True, "docx still sticky after one paint")
    page.keyboard.press("Escape")
    page.wait_for_timeout(250)
    expect(painter_on(page, "docx"), False, "docx Esc ends sticky mode")
    expect(doc_focused(page, "docx"), True, "docx focus stays in the document")
    page.mouse.click(other["x"], other["y"])
    page.wait_for_timeout(400)
    assert "<w:b/>" not in docx_para(saved(page, "docx"), other["text"].lstrip("•‣◦ \u2022\t").strip()[:12]), "docx nothing painted after Esc"

    # clear
    page.mouse.click(dst["x"], dst["y"])
    page.wait_for_timeout(300)
    ribbon(page, "home.clear-formats")
    q = docx_para(saved(page, "docx"), dst["text"].lstrip("•‣◦ \u2022\t").strip()[:12])
    assert "<w:b/>" not in q and "w:jc" not in q, q
    undo(page)
    assert "<w:b/>" in docx_para(saved(page, "docx"), dst["text"].lstrip("•‣◦ \u2022\t").strip()[:12]), "docx undo restores"

    # save -> reopen
    data = page.evaluate("async () => Array.from(await document.querySelector('nitro-docx').save())")
    page.locator("input[type=file]").set_input_files(
        files=[{"name": "painted.docx", "mimeType": "application/octet-stream", "buffer": bytes(data)}])
    page.wait_for_timeout(1500)
    assert "<w:b/>" in docx_para(saved(page, "docx"), dst["text"].lstrip("•‣◦ \u2022\t").strip()[:12]), "docx painted run survives reopen"
    for size in VIEWPORTS:
        page.set_viewport_size({"width": size[0], "height": size[1]})
        page.wait_for_timeout(300)
        shot(page, "docx-format-painter", size)
    page.close()


# ---- pptx -------------------------------------------------------------------------------------
def text_point(page, index):
    return page.evaluate("""(i) => {
        const nodes = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-text')];
        const r = nodes[i].getBoundingClientRect();
        return {x: r.x + r.width / 2, y: r.y + r.height / 2, text: nodes[i].textContent};
    }""", index)


def slide_xml(zf):
    return zf.read("ppt/slides/slide1.xml").decode()


def shape_xml(zf, text):
    for sp in re.findall(r"<p:sp>.*?</p:sp>", slide_xml(zf), re.S):
        if text in re.sub(r"<[^>]+>", "", sp):
            return sp
    raise AssertionError(f"shape {text!r} missing")


def pptx_flow(browser, base):
    page = open_app(browser, base, "pptx")
    src = text_point(page, 0)
    dst = text_point(page, 1)
    page.mouse.click(src["x"], src["y"])
    page.wait_for_timeout(300)
    ribbon(page, "home.italic")
    ribbon(page, "home.underline")
    s = shape_xml(saved(page, "pptx"), src["text"][:8])
    assert 'u="sng"' in s and 'i="1"' in s, s
    ribbon(page, "home.format-painter")
    expect(painter_on(page, "pptx"), True, "pptx brush armed")
    page.mouse.click(dst["x"], dst["y"])
    page.wait_for_timeout(600)
    expect(painter_on(page, "pptx"), False, "pptx single paint disarms")
    t = shape_xml(saved(page, "pptx"), dst["text"][:8])
    assert 'u="sng"' in t and 'i="1"' in t, t
    undo(page)
    assert 'i="1"' not in shape_xml(saved(page, "pptx"), dst["text"][:8]), "pptx undo reverts the paint"

    page.mouse.click(src["x"], src["y"])
    page.wait_for_timeout(300)
    page.locator('.rb[data-testid="ribbon-command-home.format-painter"]').dblclick()
    page.wait_for_timeout(500)
    expect(painter_on(page, "pptx"), True, "pptx sticky")
    page.mouse.click(dst["x"], dst["y"])
    page.wait_for_timeout(500)
    expect(painter_on(page, "pptx"), True, "pptx still sticky after one paint")
    page.keyboard.press("Escape")
    page.wait_for_timeout(250)
    expect(painter_on(page, "pptx"), False, "pptx Esc ends sticky mode")
    expect(doc_focused(page, "pptx"), True, "pptx focus stays in the document")

    page.mouse.click(dst["x"], dst["y"])
    page.wait_for_timeout(300)
    ribbon(page, "home.clear-formats")
    t = shape_xml(saved(page, "pptx"), dst["text"][:8])
    assert 'u="sng"' not in t and 'i="1"' not in t, t
    undo(page)
    assert 'i="1"' in shape_xml(saved(page, "pptx"), dst["text"][:8]), "pptx undo restores"

    data = page.evaluate("async () => Array.from(await document.querySelector('nitro-pptx').save())")
    page.locator("input[type=file]").set_input_files(
        files=[{"name": "painted.pptx", "mimeType": "application/octet-stream", "buffer": bytes(data)}])
    page.wait_for_timeout(1500)
    assert 'i="1"' in shape_xml(saved(page, "pptx"), dst["text"][:8]), "pptx painted text survives reopen"
    for size in VIEWPORTS:
        page.set_viewport_size({"width": size[0], "height": size[1]})
        page.wait_for_timeout(300)
        shot(page, "pptx-format-painter", size)
    page.close()


def main():
    only = sys.argv[1:] or ["xlsx", "docx", "pptx"]
    flows = {"xlsx": xlsx_flow, "docx": docx_flow, "pptx": pptx_flow}
    with server() as base, sync_playwright() as p:
        browser = p.chromium.launch(executable_path=CHROME if CHROME and os.path.exists(CHROME) else None)
        for fmt in only:
            flows[fmt](browser, base)
            print(f"ok format painter {fmt}")
        browser.close()


if __name__ == "__main__":
    main()
