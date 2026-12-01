#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""
E2E: the PPTX thumbnail rail follows New Slide / Duplicate / Delete (#516).

Catches: the hidden thumbnail renderer stayed on the original bytes outside Slide Sorter, so after
New Slide the rail kept the old order, rendered stale slides and threw "slide index N out of range".

Usage: python scripts/e2e/host-api/pptx_thumb_rail.py [port] [shots-dir]
Exit 0 = pass, 1 = fail.
"""
import sys, os, threading, time, http.server

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 4560
SHOTS = sys.argv[2] if len(sys.argv) > 2 else None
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

CHROME = os.environ.get("HOST_API_CHROME")
failures = []


def check(cond, m):
    print(("  PASS: " if cond else "  FAIL: ") + m, flush=True)
    if not cond:
        failures.append(m)


def rail(pg):
    return pg.evaluate(
        "[...document.querySelectorAll('.pl > button')].map(b=>({t:b.querySelector('.tt').textContent,live:!!b.querySelector('.th').dataset.live,txt:(b.querySelector('.th').shadowRoot||{}).textContent||'',cur:b.hasAttribute('aria-current')}))"
    )


def settle(pg):
    # Thumbnails render one at a time, lazily.
    pg.wait_for_timeout(6000)


with sync_playwright() as p:
    b = p.chromium.launch(**({"executable_path": CHROME} if CHROME else {}), args=["--no-sandbox"])
    for w, h in ((1280, 800), (1440, 900)):
        print(f"\n=== {w}x{h} ===", flush=True)
        pg = b.new_context(viewport={"width": w, "height": h}).new_page()
        errors = []
        pg.on("pageerror", lambda e: errors.append(str(e)))
        pg.goto(f"http://127.0.0.1:{PORT}/demo/pptx-full.html")
        pg.wait_for_selector(".pl > button", timeout=30000)
        settle(pg)
        before = rail(pg)
        n = len(before)
        pg.click("#app [role=tab]:has-text('Home')")
        pg.click("button:has-text('New Slide')")
        settle(pg)
        after = rail(pg)
        check(len(after) == n + 1, f"rail has {n + 1} slides after New Slide (got {len(after)})")
        check(after[1]["cur"], "new slide is thumbnail 2 and selected")
        check(after[0]["txt"] == before[0]["txt"], "slide 1 unchanged")
        check([a["txt"] for a in after[2:]] == [x["txt"] for x in before[1:]], "old slides 2.. follow the new one in order")
        check(all(a["live"] for a in after), "every thumbnail rendered its own slide")
        check(not errors, f"no page errors ({errors})")
        if SHOTS:
            os.makedirs(SHOTS, exist_ok=True)
            pg.screenshot(path=os.path.join(SHOTS, f"after-{w}x{h}.png"))
        pg.context.close()
    b.close()

httpd.shutdown()
sys.exit(1 if failures else 0)
