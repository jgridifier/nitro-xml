#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""
E2E: pptx slide rail keyboard navigation and resize (#767).

Asserts ArrowDown/ArrowUp/Home/End on a focused rail thumbnail move the active slide and the
canvas follows (status "Slide N of M"), that the rail stays in sync after a canvas slide change
(PageDown on the canvas, #516), and that the rail separator resizes the pane.

Usage: python scripts/e2e/ui/pptx-rail.spec.py [port] [--shots DIR]
Exit 0 = pass, 1 = fail.
"""
import sys, os, re, threading, time, http.server

args = [a for a in sys.argv[1:] if not a.startswith("--")]
PORT = int(args[0]) if args else 4560
SHOTS = sys.argv[sys.argv.index("--shots") + 1] if "--shots" in sys.argv else None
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


with sync_playwright() as p:
    b = p.chromium.launch(**({"executable_path": CHROME} if CHROME else {}), args=["--no-sandbox"])
    for scheme, (w, h) in (("light", (1280, 800)), ("dark", (1280, 800)), ("light", (1440, 900)), ("dark", (1440, 900))):
        print(f"\n=== {scheme} {w}x{h} ===", flush=True)
        ctx = b.new_context(viewport={"width": w, "height": h}, color_scheme=scheme)
        pg = ctx.new_page()
        pg.goto(f"http://127.0.0.1:{PORT}/demo/pptx-full.html?theme={'dark' if scheme == 'dark' else 'quiet'}")
        pg.wait_for_selector("#app .pl button[data-g]", timeout=30000, state="attached")
        pg.wait_for_timeout(3000)

        def pos():
            t = pg.inner_text("#app [data-pos]")
            m = re.search(r"(\d+) of (\d+)", t)
            return (int(m.group(1)), int(m.group(2))) if m else (0, 0)

        def active():
            return pg.evaluate("[...document.querySelectorAll('#app .pl button')].findIndex(b=>b.getAttribute('aria-current')==='true')+1")

        n = pos()[1]
        check(n >= 3, f"deck has {n} slides")
        first = pg.locator("#app .pl button").first
        first.click()
        pg.wait_for_timeout(500)
        check(pos()[0] == 1 and active() == 1, "click first thumbnail -> slide 1 active")
        pg.keyboard.press("ArrowDown")
        pg.wait_for_timeout(600)
        check(pos()[0] == 2 and active() == 2, f"ArrowDown in rail -> slide 2 (status {pos()}, rail {active()})")
        pg.keyboard.press("ArrowDown")
        pg.wait_for_timeout(600)
        check(pos()[0] == 3 and active() == 3, "ArrowDown again -> slide 3")
        pg.keyboard.press("ArrowUp")
        pg.wait_for_timeout(600)
        check(pos()[0] == 2 and active() == 2, "ArrowUp -> slide 2")
        pg.keyboard.press("End")
        pg.wait_for_timeout(600)
        check(pos()[0] == n and active() == n, "End -> last slide")
        pg.keyboard.press("Home")
        pg.wait_for_timeout(600)
        check(pos()[0] == 1 and active() == 1, "Home -> first slide")

        if SHOTS:
            os.makedirs(SHOTS, exist_ok=True)
            pg.mouse.move(w // 2, h - 20)
            pg.screenshot(path=os.path.join(SHOTS, f"after-{scheme}-{w}x{h}.png"))

        # canvas -> rail sync (#516)
        pg.mouse.click(w // 2 + 60, h // 2)
        pg.keyboard.press("PageDown")
        pg.wait_for_timeout(600)
        check(pos()[0] > 1 and active() == pos()[0], f"rail follows canvas slide change (status {pos()}, rail {active()})")

        # resize
        w0 = pg.evaluate("document.querySelector('#app .pane').getBoundingClientRect().width")
        sep = pg.locator("#app .prs")
        bb = sep.bounding_box()
        check(bb is not None, "rail separator is visible")
        if bb:
            pg.mouse.move(bb["x"] + bb["width"] / 2, bb["y"] + 40)
            pg.mouse.down()
            pg.mouse.move(bb["x"] + 80, bb["y"] + 40, steps=5)
            pg.mouse.up()
            w1 = pg.evaluate("document.querySelector('#app .pane').getBoundingClientRect().width")
            check(w1 > w0 + 40, f"dragging separator widens rail ({w0:.0f} -> {w1:.0f})")
            sep.focus()
            pg.keyboard.press("Home")
            check(abs(pg.evaluate("document.querySelector('#app .pane').getBoundingClientRect().width") - 120) < 2, "Home on separator -> min width")
    b.close()

httpd.shutdown()
print("\nFAILED" if failures else "\nALL PASS")
sys.exit(1 if failures else 0)
