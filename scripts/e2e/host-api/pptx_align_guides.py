#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""E2E: PowerPoint Align / Distribute and drag smart guides (#619).

Drives demo/pptx-full.html on slide 2 (three card text boxes of different heights) with real
clicks and drags. Exits nonzero on any failed check. Optional positional port, default 4561.
"""
import functools
import http.server
import io
import os
import re
import sys
import threading
import zipfile
from pathlib import Path

from playwright.sync_api import sync_playwright

SITE = Path(__file__).resolve().parents[3] / "_site"
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from chrome_resolver import resolve_chrome  # noqa: E402  shared rule: scripts/e2e/chrome_resolver.py

CHROME = resolve_chrome()
BODY = "pptxv-text"


class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def expect(actual, expected, message):
    assert actual == expected, f"{message}: expected {expected!r}, got {actual!r}"


def near(a, b, tol, message):
    assert abs(a - b) <= tol, f"{message}: {a} vs {b} (tol {tol})"


def boxes(page):
    """Screen rects of the three card body text boxes (second text row on slide 2)."""
    rects = page.evaluate("""() => [...document.querySelector('nitro-pptx').shadowRoot
        .querySelectorAll('.pptxv-text')].map(e => { const b = e.getBoundingClientRect();
        return {x: b.x, y: b.y, w: b.width, h: b.height}; })""")
    # Document order: title, then header and body for each card.
    body = rects[2::2]
    assert len(rects) == 7 and len(body) == 3, f"expected three card bodies, got {rects}"
    return body


def open_slide2(browser, port):
    page = browser.new_page(viewport={"width": 1280, "height": 800})
    page.goto(f"http://127.0.0.1:{port}/demo/pptx-full.html")
    page.locator(".pl button").nth(1).wait_for(timeout=30000)
    page.wait_for_timeout(2500)
    page.locator(".pl button").nth(1).click()
    page.wait_for_timeout(1500)
    return page


def pick_cards(page):
    cards = boxes(page)
    page.mouse.click(1235, 760)  # empty slide area clears any selection
    page.wait_for_timeout(200)
    page.mouse.click(cards[0]["x"] + cards[0]["w"] / 2, cards[0]["y"] + 4)
    page.wait_for_timeout(200)
    page.keyboard.down("Shift")
    for r in cards[1:]:
        page.mouse.click(r["x"] + r["w"] / 2, r["y"] + 4)
        page.wait_for_timeout(200)
    page.keyboard.up("Shift")
    count = page.evaluate("document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length")
    expect(count, 3, "three cards selected")


def nudge(page, idx, key, times):
    """Select one card and move it with the arrow keys (8 slide px per press)."""
    r = boxes(page)[idx]
    page.mouse.click(r["x"] + r["w"] / 2, r["y"] + 4)
    page.wait_for_timeout(300)
    for _ in range(times):
        page.keyboard.press(key)
        page.wait_for_timeout(150)
    page.wait_for_timeout(600)


def align_menu(page, label):
    page.locator('.ox [aria-label="Align and distribute shapes"]').click()
    page.get_by_role("menuitem", name=label).click()
    page.wait_for_timeout(800)


def check_align(page):
    # Catches: Align commands that are not wired, move the wrong edge, or take several undo steps.
    before = boxes(page)
    nudge(page, 2, "ArrowDown", 5)
    moved = boxes(page)[2]
    assert moved["y"] - before[2]["y"] > 30, "arrow keys nudge the selected card down"
    nudge(page, 1, "ArrowRight", 4)
    start = boxes(page)
    assert start[2]["y"] - start[0]["y"] > 30, "setup drag moved card 3 down"
    pick_cards(page)
    align_menu(page, "Align Top")
    tops = {round(r["y"], 1) for r in boxes(page)}
    expect(len(tops), 1, f"Align Top leaves tops {tops}")
    page.locator('.ox [aria-label^="Undo"]').first.click()
    page.wait_for_timeout(700)
    back = boxes(page)
    near(back[2]["y"], start[2]["y"], 1.0, "one Undo reverts Align Top exactly")
    print("  PASS align top is one undo step", flush=True)

    pick_cards(page)
    align_menu(page, "Align Left")
    expect(len({round(r["x"], 1) for r in boxes(page)}), 1, "Align Left")
    page.locator('.ox [aria-label^="Undo"]').first.click()
    page.wait_for_timeout(700)
    pick_cards(page)
    align_menu(page, "Distribute Horizontally")
    xs = boxes(page)
    gaps = [xs[i + 1]["x"] - (xs[i]["x"] + xs[i]["w"]) for i in range(2)]
    near(gaps[0], gaps[1], 1.0, "Distribute Horizontally gaps")
    near(xs[0]["x"], start[0]["x"], 1.0, "Distribute keeps the outer shapes")
    pick_cards(page)
    align_menu(page, "Distribute Vertically")
    print("  PASS align left, distribute horizontally keeps outer shapes", flush=True)


def check_snap(page):
    # Catches: no snapping/guides while dragging, or Alt not bypassing the snap.
    for alt in (False, True):
        page.reload()
        page.locator(".pl button").nth(1).wait_for(timeout=30000)
        page.wait_for_timeout(2500)
        page.locator(".pl button").nth(1).click()
        page.wait_for_timeout(1500)
        cards = boxes(page)
        a, c = cards[0], cards[2]
        # Click once to read the shape's full box (.pptx-sel), then drag from its empty
        # lower area below the text line so text-range selection (#615) does not capture the drag.
        page.mouse.click(c["x"] + c["w"] / 2, c["y"] + 6)
        page.wait_for_timeout(300)
        sel = page.evaluate("document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel').getBoundingClientRect()")
        sx = sel["x"] + sel["width"] / 2
        sy = sel["y"] + (c["h"] + sel["height"]) / 2
        page.mouse.move(sx, sy)
        page.mouse.down()
        if alt:
            page.keyboard.down("Alt")
        page.mouse.move(sx, sy + 8, steps=6)
        page.mouse.move(sx, sy + 3, steps=4)
        guides = page.evaluate("document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-guide').length")
        if alt:
            expect(guides, 0, "Alt hides guides")
        else:
            assert guides >= 1, "a dashed guide shows while the tops line up"
        page.mouse.up()
        if alt:
            page.keyboard.up("Alt")
        page.wait_for_timeout(1000)
        moved = boxes(page)[2]
        if alt:
            near(moved["y"], c["y"] + 3, 1.5, "Alt drag keeps the raw offset")
        else:
            near(moved["y"], a["y"], 1.0, "drag snaps top to the neighbour")
    print("  PASS smart guides snap within 5px; Alt bypasses", flush=True)


def check_save(page, port):
    # Catches: aligned positions not persisted to a:off.
    page.reload()
    page.locator(".pl button").nth(1).wait_for(timeout=30000)
    page.wait_for_timeout(2500)
    page.locator(".pl button").nth(1).click()
    page.wait_for_timeout(1500)
    nudge(page, 2, "ArrowDown", 5)
    pick_cards(page)
    align_menu(page, "Align Top")
    with page.expect_download() as dl:
        page.locator('.ox [aria-label^="Save"]').first.click()
    data = Path(dl.value.path()).read_bytes()
    xml = zipfile.ZipFile(io.BytesIO(data)).read("ppt/slides/slide2.xml").decode()
    ys = re.findall(r'<a:off x="\d+" y="(\d+)"/>', xml)
    assert ys, "no a:off in saved slide2"
    most = max(ys.count(y) for y in set(ys))
    assert most >= 3, f"saved offsets show no three aligned shapes: {ys}"
    print("  PASS Align Top persisted to a:off", flush=True)


def main():
    handler = functools.partial(Handler, directory=str(SITE))
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 4561
    failures = []
    with http.server.ThreadingHTTPServer(("127.0.0.1", port), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with sync_playwright() as p:
            browser = p.chromium.launch(executable_path=CHROME, args=["--no-sandbox", "--disable-dev-shm-usage"])
            try:
                for name, fn in [("align", check_align), ("snap", check_snap), ("save", lambda pg: check_save(pg, port))]:
                    page = open_slide2(browser, port)
                    try:
                        fn(page)
                    except Exception as error:
                        failures.append(f"{name}: {error}")
                        print(f"  FAIL {name}: {error}", flush=True)
                    finally:
                        page.close()
            finally:
                browser.close()
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
