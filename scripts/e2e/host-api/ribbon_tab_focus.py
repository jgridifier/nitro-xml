#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""
E2E: clicking a ribbon tab keeps focus in the editor, so Ctrl+S still saves (#611).

For docx/xlsx/pptx full demos: click the document, click the View tab, assert focus
is not on the tab button, press Ctrl+S and expect a download. Then check that
arrow-key tab navigation still works for keyboard users.

Usage: python scripts/e2e/host-api/ribbon_tab_focus.py [port]
Exit 0 = pass, 1 = fail.
"""
import sys, os, threading, time, http.server

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 4560
SITE = os.path.join(os.path.dirname(__file__), "..", "..", "..", "_site")


class _Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **kw):
        super().__init__(*a, directory=SITE, **kw)

    def log_message(self, *_):
        pass


httpd = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), _Handler)
threading.Thread(target=httpd.serve_forever, daemon=True).start()
time.sleep(0.3)

from playwright.sync_api import sync_playwright



def _chrome_path():
    """HOST_API_CHROME, else Playwright's own build, else the newest cached headless shell (#829)."""
    env = os.environ.get("HOST_API_CHROME")
    if env:
        return env
    with sync_playwright() as pw:
        if os.path.exists(pw.chromium.executable_path):
            return None
    import glob
    cache = os.path.expanduser("~/.cache/ms-playwright")
    found = glob.glob(f"{cache}/chromium_headless_shell-*/chrome-headless-shell-linux64/chrome-headless-shell")
    found.sort(key=lambda f: int(f.split("chromium_headless_shell-")[1].split("/")[0]))
    return found[-1] if found else None


CHROME = _chrome_path()
failures = []


def fail(m):
    failures.append(m)
    print("  FAIL:", m, flush=True)


def ok(m):
    print("  PASS:", m, flush=True)


with sync_playwright() as p:
    for name in ("docx", "xlsx", "pptx"):
        print(f"\n=== {name} ===", flush=True)
        b = p.chromium.launch(**({"executable_path": CHROME} if CHROME else {}), args=["--no-sandbox"])
        pg = b.new_context(viewport={"width": 1440, "height": 900}, accept_downloads=True).new_page()
        pg.goto(f"http://127.0.0.1:{PORT}/demo/{name}-full.html")
        pg.wait_for_selector("#app [role=tab]", timeout=30000)
        pg.wait_for_timeout(4000)
        pg.mouse.click(700, 450)
        pg.wait_for_timeout(300)
        pg.click("#app [role=tab]:has-text('View')")
        pg.wait_for_timeout(300)
        tag = pg.evaluate("document.activeElement.tagName")
        if tag.startswith("NITRO-"):
            ok(f"{name}: focus stays on {tag} after clicking View tab")
        else:
            fail(f"{name}: focus is on {tag} after clicking View tab")
        try:
            with pg.expect_download(timeout=5000):
                pg.keyboard.press("Control+s")
            ok(f"{name}: Ctrl+S downloads after tab click")
        except Exception as e:
            fail(f"{name}: Ctrl+S did not download after tab click ({type(e).__name__})")
        # keyboard users: Tab into the tablist, ArrowRight moves selection
        sel = lambda: pg.evaluate(
            "document.querySelector('#app').querySelector('[role=tab][aria-selected=true]')?.textContent"
            " ?? [...document.querySelectorAll('*')].map(e=>e.shadowRoot?.querySelector('[role=tab][aria-selected=true]')).find(Boolean)?.textContent"
        )
        before = sel()
        pg.evaluate(
            "(() => { const f = r => r.querySelector('[role=tab][aria-selected=true]') || [...r.querySelectorAll('*')].map(e => e.shadowRoot && f(e.shadowRoot)).find(Boolean); f(document).focus(); })()"
        )
        pg.keyboard.press("ArrowRight")
        pg.wait_for_timeout(200)
        after = sel()
        if before != after:
            ok(f"{name}: ArrowRight moves tab {before!r} -> {after!r}")
        else:
            fail(f"{name}: ArrowRight did not change tab (still {before!r})")
        b.close()

httpd.shutdown()
sys.exit(1 if failures else 0)
