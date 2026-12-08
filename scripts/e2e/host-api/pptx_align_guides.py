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
import shutil
import sys
import threading
import zipfile
from pathlib import Path

from playwright.sync_api import sync_playwright, expect as pw_expect

SITE = Path(__file__).resolve().parents[3] / "_site"
# Honour an explicit browser; otherwise use the installed system browser before
# Playwright's managed download. Do not guess a versioned cache directory (#871).
CHROME = (os.environ.get("HOST_API_CHROME") or shutil.which("chromium")
          or shutil.which("chromium-browser") or shutil.which("google-chrome"))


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


def settle(page):
    """Wait for idle rendering and unchanged card geometry, not a fixed sleep.

    Include selection/guide overlays: pointer events are flushed on animation frames.
    A bounded poll still fails if rendering never settles; assertions stay separate.
    """
    page.evaluate("window.__alignStable = null")
    page.wait_for_function("""() => {
        const el = document.querySelector('nitro-pptx');
        const root = el?.shadowRoot;
        if (!root || el._raf || el._openingPosition || document.fonts.status !== 'loaded') {
            window.__alignStable = null;
            return false;
        }
        const texts = root.querySelectorAll('.pptxv-text');
        if (texts.length !== 7) {
            window.__alignStable = null;
            return false;
        }
        const rects = [...root.querySelectorAll('.pptxv-text, .pptx-sel, .pptx-guide, .pptx-gap')]
            .map(e => { const b = e.getBoundingClientRect();
                return [b.x, b.y, b.width, b.height]; });
        const value = JSON.stringify(rects), now = performance.now();
        if (window.__alignStable?.value !== value) {
            window.__alignStable = {value, since: now};
            return false;
        }
        return now - window.__alignStable.since >= 250;
    }""", timeout=10000)


def select_slide2(page):
    # Thumbnails are populated after the sample finishes opening, including font layout.
    slide = page.locator(".pl button").nth(1)
    slide.wait_for(timeout=30000)
    slide.click()
    settle(page)


def open_slide2(browser, port):
    page = browser.new_page(viewport={"width": 1280, "height": 800})
    page.goto(f"http://127.0.0.1:{port}/demo/pptx-full.html")
    select_slide2(page)
    return page


def pick_cards(page):
    cards = boxes(page)
    page.mouse.click(1235, 760)  # empty slide area clears any selection
    settle(page)
    page.mouse.click(cards[0]["x"] + cards[0]["w"] / 2, cards[0]["y"] + 4)
    settle(page)
    page.keyboard.down("Shift")
    for r in cards[1:]:
        page.mouse.click(r["x"] + r["w"] / 2, r["y"] + 4)
        settle(page)
    page.keyboard.up("Shift")
    pw_expect(page.locator("nitro-pptx .pptx-sel")).to_have_count(3)


def nudge(page, idx, key, times):
    """Select one card and move it with the arrow keys (8 slide px per press)."""
    r = boxes(page)[idx]
    page.mouse.click(r["x"] + r["w"] / 2, r["y"] + 4)
    settle(page)
    for _ in range(times):
        page.keyboard.press(key)
        settle(page)


def align_menu(page, label):
    page.locator('.ox [aria-label="Align and distribute shapes"]').click()
    # Mode toggles render as menuitemradio (aria-checked); the rest as menuitem.
    page.get_by_role("menuitem", name=label).or_(
        page.get_by_role("menuitemradio", name=label)).first.click()
    settle(page)


def check_align(page):
    # Catches: Align commands that are not wired, move the wrong edge, or take several undo steps.
    before = boxes(page)
    nudge(page, 2, "ArrowDown", 5)
    moved = boxes(page)[2]
    assert moved["y"] - before[2]["y"] > 30, "arrow keys nudge the selected card down"
    nudge(page, 1, "ArrowRight", 4)
    moved = boxes(page)[1]
    # Catches: horizontal arrow keys moving the text caret instead of nudging (#619).
    assert moved["x"] - before[1]["x"] > 20, "arrow keys nudge the selected card right"
    start = boxes(page)
    assert start[2]["y"] - start[0]["y"] > 30, "setup drag moved card 3 down"
    pick_cards(page)
    align_menu(page, "Align Top")
    tops = {round(r["y"], 1) for r in boxes(page)}
    expect(len(tops), 1, f"Align Top leaves tops {tops}")
    page.locator('.ox [aria-label^="Undo"]').first.click()
    settle(page)
    back = boxes(page)
    near(back[2]["y"], start[2]["y"], 1.0, "one Undo reverts Align Top exactly")
    print("  PASS align top is one undo step", flush=True)

    pick_cards(page)
    align_menu(page, "Align Left")
    expect(len({round(r["x"], 1) for r in boxes(page)}), 1, "Align Left")
    page.locator('.ox [aria-label^="Undo"]').first.click()
    settle(page)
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
        select_slide2(page)
        cards = boxes(page)
        a, c = cards[0], cards[2]
        # Click once to read the shape's full box (.pptx-sel), then drag from its empty
        # lower area below the text line so text-range selection (#615) does not capture the drag.
        page.mouse.click(c["x"] + c["w"] / 2, c["y"] + 6)
        settle(page)
        sel = page.evaluate("document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel').getBoundingClientRect()")
        sx = sel["x"] + sel["width"] / 2
        sy = sel["y"] + (c["h"] + sel["height"]) / 2
        page.mouse.move(sx, sy)
        page.mouse.down()
        if alt:
            page.keyboard.down("Alt")
        page.mouse.move(sx, sy + 8, steps=6)
        page.mouse.move(sx, sy + 3, steps=4)
        settle(page)
        guides = page.evaluate("document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-guide').length")
        if alt:
            expect(guides, 0, "Alt hides guides")
        else:
            assert guides >= 1, "a dashed guide shows while the tops line up"
        page.mouse.up()
        if alt:
            page.keyboard.up("Alt")
        settle(page)
        moved = boxes(page)[2]
        if alt:
            near(moved["y"], c["y"] + 3, 1.5, "Alt drag keeps the raw offset")
        else:
            near(moved["y"], a["y"], 1.0, "drag snaps top to the neighbour")
    print("  PASS smart guides snap within 5px; Alt bypasses", flush=True)


def check_distribute_vertical(page):
    # Catches: Distribute Vertically unwired, moving the outer shapes, leaving unequal gaps, or taking several undo steps.
    nudge(page, 1, "ArrowDown", 3)
    nudge(page, 2, "ArrowDown", 9)
    start = sorted(boxes(page), key=lambda r: r["y"])
    pick_cards(page)
    align_menu(page, "Distribute Vertically")
    end = sorted(boxes(page), key=lambda r: r["y"])
    gaps = [end[i + 1]["y"] - (end[i]["y"] + end[i]["h"]) for i in range(2)]
    near(gaps[0], gaps[1], 1.0, "Distribute Vertically gaps")
    near(end[0]["y"], start[0]["y"], 1.0, "Distribute Vertically keeps the top shape")
    near(end[2]["y"], start[2]["y"], 1.0, "Distribute Vertically keeps the bottom shape")
    assert abs(end[1]["y"] - start[1]["y"]) > 1.0, "Distribute Vertically moved the middle shape"
    page.locator('.ox [aria-label^="Undo"]').first.click()
    settle(page)
    back = sorted(boxes(page), key=lambda r: r["y"])
    near(back[1]["y"], start[1]["y"], 1.0, "one Undo reverts Distribute Vertically exactly")
    print("  PASS distribute vertically: equal gaps, outer shapes fixed, one undo step", flush=True)


def check_mode_checks(page):
    # Catches: the Align-to-Slide / Align Selected Objects items showing no active mode, or a stale one after a click.
    def state():
        page.locator('.ox [aria-label="Align and distribute shapes"]').click()
        got = {
            n: page.get_by_role("menuitemradio", name=n).get_attribute("aria-checked")
            for n in ("Align to Slide", "Align Selected Objects")
        }
        page.keyboard.press("Escape")
        settle(page)
        return got

    pick_cards(page)
    expect(state(), {"Align to Slide": "false", "Align Selected Objects": "true"}, "default mode is selection")
    align_menu(page, "Align to Slide")
    pick_cards(page)
    expect(state(), {"Align to Slide": "true", "Align Selected Objects": "false"}, "mode after Align to Slide")
    print("  PASS Align menu shows the active mode", flush=True)


def check_gap_snap(page):
    # Catches: no equal-gap markers or no equal-gap snap while dragging a card between its neighbours.
    pick_cards(page)
    align_menu(page, "Distribute Horizontally")
    # Clear the multi-selection first: clicking an already-selected card keeps
    # all three selected, so a nudge would move them together and the gap math
    # would not change. Single-select the middle card, then nudge it right.
    page.mouse.click(1235, 760)
    settle(page)
    nudge(page, 1, "ArrowRight", 2)  # two presses: ~13px, safely clear of the 5px snap range
    xs = boxes(page)
    page.mouse.click(xs[1]["x"] + xs[1]["w"] / 2, xs[1]["y"] + 6)
    settle(page)
    sel = page.evaluate("document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel').getBoundingClientRect()")
    right0 = xs[0]["x"] + xs[0]["w"]
    equal_x = right0 + (xs[2]["x"] - right0 - xs[1]["w"]) / 2
    off = xs[1]["x"] - equal_x
    assert off > 5, f"nudge should leave the card clear of the snap range, off by {off}"
    sx = sel["x"] + sel["width"] / 2
    sy = sel["y"] + (xs[1]["h"] + sel["height"]) / 2
    page.mouse.move(sx, sy)
    page.mouse.down()
    page.mouse.move(sx - off / 2, sy, steps=6)
    # End exactly at the equal-gap position: the live drag tracks the pointer
    # within ~2px, so ending 2px short can leave the card outside the snap
    # threshold with no markers (the snap-from-nearby case is covered by the
    # Rust unit tests in guides.rs instead).
    page.mouse.move(sx - off, sy, steps=4)
    # The moves flush to the engine on requestAnimationFrame; wait for the live
    # drag (and its markers) to catch up before reading them.
    settle(page)
    gaps = page.evaluate("document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-gap').length")
    assert gaps >= 2, f"equal-gap markers show while the card sits between its neighbours, saw {gaps}"
    page.mouse.up()
    settle(page)
    end = boxes(page)
    g = [end[1]["x"] - (end[0]["x"] + end[0]["w"]), end[2]["x"] - (end[1]["x"] + end[1]["w"])]
    near(g[0], g[1], 1.0, "drag snaps to equal gaps")
    print("  PASS equal-gap markers show and the drag snaps to equal gaps", flush=True)


def check_save(page, port):
    # Catches: aligned positions not persisted to a:off.
    page.reload()
    select_slide2(page)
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
            print(f"Browser: {CHROME or 'Playwright-managed Chromium'}", flush=True)
            browser = p.chromium.launch(**({"executable_path": CHROME} if CHROME else {}), args=["--no-sandbox", "--disable-dev-shm-usage"])
            try:
                for name, fn in [("align", check_align), ("distribute-vertical", check_distribute_vertical), ("mode-checks", check_mode_checks), ("gap-snap", check_gap_snap), ("snap", check_snap), ("save", lambda pg: check_save(pg, port))]:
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
