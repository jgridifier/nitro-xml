#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""
E2E: right-click / Shift+F10 opens an Office-style context menu in all three apps (#557).

Per app: right-click the document -> role=menu with the app's rows; Escape closes it; Shift+F10 opens it
again and ArrowDown moves focus; clicking an enabled row runs the same command as its ribbon button.
`contextmenu="browser"` on the element suppresses the menu.

Usage: python scripts/e2e/host-api/context_menu.py   (needs _site assembled with a built pkg)
"""
import sys
from playwright.sync_api import sync_playwright
import os
from common import CHROME as _C, server
CHROME = os.environ.get('HOST_API_CHROME') or _C

failures = []


def check(cond, msg):
    print(("  PASS: " if cond else "  FAIL: ") + msg, flush=True)
    if not cond:
        failures.append(msg)


# Row that must exist, and one we click (enabled in a freshly loaded document).
ROW = {"xlsx": ("home.copy", "home.copy"), "docx": ("home.copy", "home.copy"), "pptx": ("home.copy", "home.copy")}

with server() as base, sync_playwright() as p:
    for name in ("xlsx", "docx", "pptx"):
        print(f"\n=== {name} ===", flush=True)
        b = p.chromium.launch(**({"executable_path": CHROME} if CHROME else {}), args=["--no-sandbox"])
        pg = b.new_page(viewport={"width": 1440, "height": 900})
        pg.goto(f"{base}/demo/{name}-full.html")
        pg.wait_for_selector(".ox .stage", timeout=45000)
        pg.wait_for_selector("[role=tab][data-t]", timeout=45000)
        pg.wait_for_timeout(4000)
        menu = pg.locator(".ox .cx")
        pg.mouse.click(700, 420, button="right")
        pg.wait_for_timeout(400)
        check(menu.is_visible() and menu.get_attribute("role") == "menu", f"{name}: right-click opens role=menu")
        rows = pg.locator(".ox .cx [role=menuitem]").count()
        check(rows >= 3, f"{name}: menu has {rows} rows")
        check(pg.locator(f".ox .cx [data-id='{ROW[name][0]}']").count() == 1, f"{name}: has {ROW[name][0]}")
        pg.keyboard.press("ArrowDown")
        check(pg.evaluate("document.activeElement?.getAttribute('role')") == "menuitem", f"{name}: arrow keys move focus over rows")
        pg.keyboard.press("Escape")
        check(not menu.is_visible(), f"{name}: Escape closes")
        pg.mouse.click(700, 420, button="right")
        pg.wait_for_timeout(400)
        pg.mouse.click(5, 5)
        check(not menu.is_visible(), f"{name}: click-away closes")
        pg.locator(".ox .stage > *:first-child").focus()
        pg.keyboard.press("Shift+F10")
        pg.wait_for_timeout(400)
        check(menu.is_visible(), f"{name}: Shift+F10 opens the menu")
        item = pg.locator(f".ox .cx [data-id='{ROW[name][1]}']")
        calls = pg.evaluate("window.__cmds = []")
        pg.evaluate("""() => { const el = document.querySelector('.ox').querySelector('[class*=nitro],nitro-xlsx,nitro-docx,nitro-pptx') || document.querySelector('nitro-xlsx,nitro-docx,nitro-pptx');
          const o = el.shellAction.bind(el); el.shellAction = (op, arg) => { window.__cmds.push([op, arg]); return o(op, arg); }; }""")
        if item.is_enabled():
            item.click()
            pg.wait_for_timeout(300)
            check(["cmd", ROW[name][1]] in pg.evaluate("window.__cmds"), f"{name}: row sends cmd {ROW[name][1]}")
            check(not menu.is_visible(), f"{name}: menu closes after activation")
        else:
            check(False, f"{name}: {ROW[name][1]} is disabled")
        # host opt-out
        pg.evaluate("document.querySelector('nitro-xlsx,nitro-docx,nitro-pptx').setAttribute('contextmenu','browser')")
        pg.mouse.click(700, 420, button="right")
        pg.wait_for_timeout(400)
        check(not menu.is_visible(), f"{name}: contextmenu=browser keeps the browser menu")
        b.close()

sys.exit(1 if failures else 0)
