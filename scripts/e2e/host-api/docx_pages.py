#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Docx page view: fit-width / fit-page zoom and per-section page size (#766).

Catches: fit-width zoom leaving the page narrower or wider than the viewport minus
margins (page width must equal the surface width minus 2 x 24 px), a resize not
re-fitting a sticky fit, and a landscape section being laid out at portrait size.

Fixture is built in memory (portrait section, then landscape section) so no sample
bytes change. Run at 1280x800 and 1440x900. Optional preferred positional port;
by default the OS allocates a free port, also used if the preferred port is busy.
set DOCX_PAGES_SHOTS=<dir> to also write screenshots there (PR evidence).
"""
import errno
import functools
import http.server
import io
import os
import sys
import threading
import zipfile
from pathlib import Path

from playwright.sync_api import sync_playwright

SITE = Path(__file__).resolve().parents[3] / "_site"
SIZES = [(1280, 800), (1440, 900)]
MARGIN = 24  # px per side; mirrors FIT_MARGIN_PX in rs/crates/nitro-xml-wasm/src/docx.rs


def _chrome_path():
    env = os.environ.get("HOST_API_CHROME")
    if env:
        return env
    default = "/home/box/.cache/ms-playwright/chromium_headless_shell-1254/chrome-headless-shell-linux64/chrome-headless-shell"
    return default if os.path.exists(default) else None


CHROME = _chrome_path()


class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def mixed_docx():
    """Portrait Letter section followed by a landscape Letter section."""
    ns = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'
    portrait = '<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>'
    landscape = '<w:sectPr><w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>'
    body = (
        '<w:p><w:r><w:t>Portrait section</w:t></w:r></w:p>'
        f'<w:p><w:pPr>{portrait}</w:pPr></w:p>'
        '<w:p><w:r><w:t>Landscape section</w:t></w:r></w:p>'
        f'{landscape}'
    )
    files = {
        '[Content_Types].xml': '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>',
        '_rels/.rels': '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>',
        'word/document.xml': f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {ns}><w:body>{body}</w:body></w:document>',
    }
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, 'w', zipfile.ZIP_DEFLATED) as z:
        for name, data in files.items():
            z.writestr(name, data)
    return list(buf.getvalue())


MEASURE = """() => {
    const el = document.querySelector('#viewer');
    const root = el.shadowRoot;
    const v = root.querySelector('.v');
    const pages = [...root.querySelectorAll('.dve-print-page')].map(p => {
        const r = p.getBoundingClientRect();
        return { w: r.width, h: r.height, left: r.left - v.getBoundingClientRect().left };
    });
    return { vw: v.clientWidth, vh: v.clientHeight, sw: v.scrollWidth, pages };
}"""


def open_page(browser, port, size):
    page = browser.new_page(viewport={"width": size[0], "height": size[1]})
    page.goto(f"http://127.0.0.1:{port}/demo/host-api/docx-repaint.html")
    page.wait_for_function("document.querySelector('#log').textContent.includes('loaded')", timeout=45000)
    page.wait_for_function("typeof document.querySelector('#viewer').document.whenEditReady === 'function'", timeout=15000)
    page.evaluate("document.querySelector('#viewer').document.whenEditReady()")
    page.evaluate("""async (bytes) => {
        const el = document.querySelector('#viewer');
        await el.loadBuffer(new Uint8Array(bytes).buffer, 'mixed.docx');
        for (let i = 0; i < 20; i++) await el.document.tick();
    }""", mixed_docx())
    page.wait_for_function(
        "() => document.querySelector('#viewer').shadowRoot.querySelectorAll('.dve-print-page').length >= 2",
        timeout=15000,
    )
    return page


def settle(page):
    page.evaluate("async () => { for (let i = 0; i < 5; i++) await document.querySelector('#viewer').document.tick(); }")
    page.wait_for_timeout(300)


def check(browser, port, size):
    page = open_page(browser, port, size)
    shots = os.environ.get("DOCX_PAGES_SHOTS")
    tag = f"{size[0]}x{size[1]}"
    try:
        # Mixed orientation: page 1 portrait, page 2 landscape, at the same zoom.
        m = page.evaluate(MEASURE)
        assert len(m['pages']) == 2, f"expected 2 pages (portrait + landscape), got {m['pages']}"
        p, l = m['pages']
        assert p['h'] > p['w'], f"section 1 must be portrait, got {p}"
        assert l['w'] > l['h'], f"section 2 must be landscape, got {l}"
        assert abs(p['w'] - l['h']) < 1 and abs(p['h'] - l['w']) < 1, f"landscape must swap the portrait size: {p} vs {l}"
        print(f"  PASS {tag} mixed orientation: portrait {p['w']:.0f}x{p['h']:.0f}, landscape {l['w']:.0f}x{l['h']:.0f}", flush=True)

        # Fit width: widest page (landscape) == surface width - 2 x MARGIN.
        page.evaluate("document.querySelector('#viewer').shellAction('zoom-fit-width')")
        settle(page)
        m = page.evaluate(MEASURE)
        widest = max(pg['w'] for pg in m['pages'])
        want = m['vw'] - 2 * MARGIN
        assert abs(widest - want) <= 1.0, f"fit-width: page {widest:.1f}px != viewport {m['vw']} - {2 * MARGIN}"
        assert abs(m['pages'][0]['w'] - m['pages'][1]['h']) < 1, "pages must scale uniformly"
        wide = max(m['pages'], key=lambda pg: pg['w'])
        assert abs(wide['left'] - MARGIN) <= 1.0, f"fit-width: page must sit {MARGIN}px from the left edge (centred), got {wide['left']:.1f}"
        assert m['sw'] <= m['vw'] + 1, f"fit-width must not overflow horizontally: scrollWidth {m['sw']} > {m['vw']}"
        print(f"  PASS {tag} fit-width: widest page {widest:.1f}px == {m['vw']} - {2 * MARGIN}", flush=True)
        if shots:
            page.screenshot(path=f"{shots}/docx_fit_width_{tag}.png")

        # Sticky fit: narrowing the window re-fits without another command.
        page.set_viewport_size({"width": size[0] - 240, "height": size[1]})
        page.wait_for_timeout(500)
        settle(page)
        m = page.evaluate(MEASURE)
        widest = max(pg['w'] for pg in m['pages'])
        assert abs(widest - (m['vw'] - 2 * MARGIN)) <= 1.0, f"resize did not re-fit: page {widest:.1f}px, surface {m['vw']}"
        print(f"  PASS {tag} resize re-fits width ({m['vw']}px surface)", flush=True)
        page.set_viewport_size({"width": size[0], "height": size[1]})
        page.wait_for_timeout(500)

        # Fit page: the active page (portrait) fits whole inside viewport - margins.
        page.evaluate("document.querySelector('#viewer').shellAction('zoom-fit-page')")
        settle(page)
        m = page.evaluate(MEASURE)
        first = m['pages'][0]
        aw, ah = m['vw'] - 2 * MARGIN, m['vh'] - 2 * MARGIN
        assert first['w'] <= aw + 1 and first['h'] <= ah + 1, f"fit-page overflows: {first} vs {aw}x{ah}"
        assert abs(first['w'] - aw) <= 1 or abs(first['h'] - ah) <= 1, f"fit-page not tight: {first} vs {aw}x{ah}"
        print(f"  PASS {tag} fit-page: {first['w']:.0f}x{first['h']:.0f} within {aw:.0f}x{ah:.0f}", flush=True)
        if shots:
            page.screenshot(path=f"{shots}/docx_fit_page_{tag}.png")

        # An explicit zoom leaves fit mode (a later resize must not re-fit).
        page.evaluate("document.querySelector('#viewer').shellAction('zoom-set', '100')")
        settle(page)
        page.set_viewport_size({"width": size[0] - 240, "height": size[1]})
        page.wait_for_timeout(500)
        settle(page)
        m = page.evaluate(MEASURE)
        assert abs(m['pages'][0]['w'] - 816) <= 1, f"zoom-set 100 must be sticky after fit: {m['pages'][0]}"
        print(f"  PASS {tag} explicit zoom clears fit mode", flush=True)
    finally:
        page.close()


def check_ribbon(browser, port, size):
    # Catches: the ribbon canvas padding (scaled by CSS zoom) pushing a fitted page off-centre and
    # overflowing the surface horizontally, so fit-width could not match the viewport minus margins.
    page = browser.new_page(viewport={"width": size[0], "height": size[1]})
    tag = f"{size[0]}x{size[1]}"
    try:
        page.goto(f"http://127.0.0.1:{port}/demo/docx-full.html")
        page.wait_for_function(
            "() => document.querySelector('nitro-docx')?.shadowRoot?.querySelector('.dve-print-page')", timeout=45000)
        page.locator('[data-testid="ribbon-tab-view"]').click()
        page.locator('[data-testid="ribbon-command-zoom-fit-width"]').click()
        page.wait_for_timeout(1000)
        m = page.evaluate(MEASURE.replace("'#viewer'", "'nitro-docx'"))
        pg = m['pages'][0]
        assert abs(pg['w'] - (m['vw'] - 2 * MARGIN)) <= 1.0, f"ribbon fit-width: page {pg['w']:.1f}px vs surface {m['vw']}"
        assert abs(pg['left'] - MARGIN) <= 1.0, f"ribbon fit-width: page left {pg['left']:.1f}px, want {MARGIN}"
        assert m['sw'] <= m['vw'] + 1, f"ribbon fit-width overflows: scrollWidth {m['sw']} > {m['vw']}"
        print(f"  PASS {tag} ribbon Page width button: page {pg['w']:.0f}px centred in {m['vw']}px", flush=True)

        # Zoom anchoring: zooming in from a scrolled position keeps the viewport centre's
        # fractional place in the document (scrolled to the middle, centre stays the middle).
        centre = "() => { const r = document.querySelector('nitro-docx')._r; return (r.scrollTop + r.clientHeight / 2) / r.scrollHeight; }"
        page.evaluate("() => { const r = document.querySelector('nitro-docx')._r; r.scrollTop = (r.scrollHeight - r.clientHeight) / 2; }")
        before = page.evaluate(centre)
        page.locator('[data-testid="ribbon-command-zoom-in"]').click()
        page.wait_for_timeout(1000)
        after = page.evaluate(centre)
        assert abs(before - after) < 0.02, f"zoom-in must keep the viewport centre anchored: {before:.3f} -> {after:.3f}"
        print(f"  PASS {tag} zoom anchors viewport centre ({before:.3f} -> {after:.3f})", flush=True)
    finally:
        page.close()


def bind_server(port, handler):
    """Bind atomically; a busy batch port must not prevent browser assertions."""
    try:
        return http.server.ThreadingHTTPServer(('127.0.0.1', port), handler)
    except OSError as error:
        if error.errno != errno.EADDRINUSE or port == 0:
            raise
        print(f'Port {port} is occupied; allocating a free port.', flush=True)
        return http.server.ThreadingHTTPServer(('127.0.0.1', 0), handler)


def main():
    failures = []
    handler = functools.partial(Handler, directory=str(SITE))
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 0
    with bind_server(port, handler) as server:
        print(f'Serving DOCX pages test at http://127.0.0.1:{server.server_port}', flush=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with sync_playwright() as p:
                browser = p.chromium.launch(
                    **({} if not CHROME else {"executable_path": CHROME}),
                    args=['--no-sandbox', '--disable-dev-shm-usage'],
                )
                try:
                    for size in SIZES:
                        try:
                            check(browser, server.server_port, size)
                            check_ribbon(browser, server.server_port, size)
                        except Exception as error:
                            failures.append(f"{size[0]}x{size[1]}: {error}")
                            print(f"  FAIL {size[0]}x{size[1]}: {error}", flush=True)
                finally:
                    browser.close()
        finally:
            server.shutdown()
            thread.join()
    print(f"\nfailures: {len(failures)}", flush=True)
    return 1 if failures else 0


if __name__ == '__main__':
    sys.exit(main())
