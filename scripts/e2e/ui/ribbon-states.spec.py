#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""
E2E: the ribbon's Bold toggle reflects the selection in docx, xlsx and pptx (#762, #610).

Catches: Bold never showed aria-pressed (docx/pptx emitted no state, xlsx and the shell
ribbon never mirrored it), so users could not tell whether the selection was bold.

For each full demo: select plain text, assert Bold is unpressed, press Bold with a real
click, assert aria-pressed='true'; move the selection to other plain content and assert it
clears; move back and assert it returns. Real mouse input only.

Usage: python scripts/e2e/ui/ribbon-states.spec.py [port]
Exit 0 = pass, 1 = fail.
"""
import sys, os, threading, time, http.server, functools

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 0  # 0: OS-assigned, so parallel suites never collide (#1323)
SITE = os.path.join(os.path.dirname(__file__), "..", "..", "..", "_site")


class _Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


httpd = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), functools.partial(_Handler, directory=SITE))
PORT = httpd.server_port
threading.Thread(target=httpd.serve_forever, daemon=True).start()
time.sleep(0.3)

from playwright.sync_api import sync_playwright

CHROME = os.environ.get("HOST_API_CHROME")
failures = []


def fail(m):
    failures.append(m)
    print("  FAIL:", m, flush=True)


def ok(m):
    print("  PASS:", m, flush=True)


def span_center(pg, tag, text):
    return pg.evaluate(
        """([tag, text]) => {
          const r = document.querySelector(tag).shadowRoot;
          const s = [...r.querySelectorAll('span')].find(e => e.textContent.trim() === text);
          if (!s) return null;
          s.scrollIntoView({block: 'center'});
          const b = s.getBoundingClientRect();
          return [b.x + b.width / 2, b.y + b.height / 2];
        }""",
        [tag, text],
    )


def pressed(pg, mode):
    sel = ".rb[aria-label='Bold']" if mode == "full" else ".nx-b[aria-label='Bold']"
    return pg.locator(sel).first.get_attribute("aria-pressed")


def docx_a(pg):
    x, y = span_center(pg, "nitro-docx", "document")
    pg.mouse.dblclick(x, y)


def docx_b(pg):
    x, y = span_center(pg, "nitro-docx", "Embedded")
    pg.mouse.dblclick(x, y)


# name -> (select A, select B, B's expected aria-pressed). A starts plain and is made bold with
# a real click. B is a different selection: plain in docx/xlsx, and the deck's title in pptx,
# which the file authors as bold, so selecting it must read pressed with no click at all.
STEPS = {
    "docx": (docx_a, docx_b, "false"),
    "xlsx": (lambda pg: pg.mouse.click(128, 251), lambda pg: pg.mouse.click(192, 291), "false"),
    "pptx": (lambda pg: pg.mouse.click(500, 565), lambda pg: pg.mouse.click(450, 445), "true"),
}


def settle(pg):
    pg.wait_for_timeout(700)


with sync_playwright() as p:
    b = p.chromium.launch(**({"executable_path": CHROME} if CHROME else {}), args=["--no-sandbox"])
    for name, (first, second, second_want) in STEPS.items():
        print(f"\n=== {name} ===", flush=True)
        pg = b.new_context(viewport={"width": 1440, "height": 900}).new_page()
        pg.goto(f"http://127.0.0.1:{PORT}/demo/{name}-full.html")
        pg.wait_for_selector(".rb[aria-label='Bold']", timeout=45000)
        pg.wait_for_timeout(4000)
        first(pg)
        settle(pg)
        v = pressed(pg, "full")
        if v == "false":
            ok(f"{name}: Bold unpressed on plain selection")
        else:
            fail(f"{name}: Bold aria-pressed={v!r} on plain selection (want 'false')")
        pg.locator(".rb[aria-label='Bold']").first.click()
        settle(pg)
        v = pressed(pg, "full")
        if v == "true":
            ok(f"{name}: Bold pressed after applying bold")
        else:
            fail(f"{name}: Bold aria-pressed={v!r} after applying bold (want 'true')")
        second(pg)
        settle(pg)
        v = pressed(pg, "full")
        if v == second_want:
            ok(f"{name}: Bold follows the selection elsewhere ({v})")
        else:
            fail(f"{name}: Bold aria-pressed={v!r} on other selection (want {second_want!r})")
        first(pg)
        settle(pg)
        v = pressed(pg, "full")
        if v == "true":
            ok(f"{name}: Bold pressed again when the bold selection returns")
        else:
            fail(f"{name}: Bold aria-pressed={v!r} on return to bold selection (want 'true')")
        pg.close()
    b.close()

httpd.shutdown()
sys.exit(1 if failures else 0)
