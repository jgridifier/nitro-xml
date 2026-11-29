#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""
Retake PR #595 screenshots showing ZPAGE1/ZPAGE2 visible.
Also tests whether the continuous-tick change is needed.

Run with: python3 scripts/e2e/host-api/retake_shots.py [port]
"""
import functools
import http.server
import os
import sys
import threading
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[3]
SITE = ROOT / "_site"
SHOTS = ROOT / "docs" / "pr-shots" / "595"
TICK_SITE = ROOT / "_site" / "demo" / "nitro-xml" / "loader" / "lazy" / "worker-host-tick.js"

CHROME = os.environ.get(
    "HOST_API_CHROME",
    "/home/box/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell",
)
if not os.path.exists(CHROME):
    CHROME = None


class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def serve(site_dir, port):
    handler = functools.partial(Handler, directory=str(site_dir))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, thread


def launch_browser(pw, viewport):
    launch_args = {"args": ["--no-sandbox", "--disable-dev-shm-usage"]}
    if CHROME and os.path.exists(CHROME):
        launch_args["executable_path"] = CHROME
    browser = pw.chromium.launch(**launch_args)
    return browser.new_page(viewport={"width": viewport[0], "height": viewport[1]}), browser


def open_repaint_page(page, port):
    page.goto(f"http://127.0.0.1:{port}/demo/host-api/docx-repaint.html")
    page.wait_for_function(
        "document.querySelector('#log').textContent.includes('loaded')",
        timeout=15000,
    )
    page.wait_for_function(
        "typeof document.querySelector('#viewer').document?.whenEditReady === 'function'",
        timeout=10000,
    )
    page.evaluate("document.querySelector('#viewer').document.whenEditReady()")
    page.locator("#viewer .nxp").wait_for(state="attached", timeout=10000)
    page.wait_for_timeout(800)


def wait_for_pages(page, min_pages=2, timeout=12000):
    page.wait_for_function(
        f"""() => {{
            const root = document.querySelector('#viewer').shadowRoot;
            const c = root && root.querySelector('[data-page-count]');
            return c && parseInt(c.getAttribute('data-page-count'), 10) >= {min_pages};
        }}""",
        timeout=timeout,
    )
    return page.evaluate("""() => {
        const root = document.querySelector('#viewer').shadowRoot;
        const c = root.querySelector('[data-page-count]');
        return c ? parseInt(c.getAttribute('data-page-count'), 10) : 0;
    }""")


def click_page_tab(page, page_index):
    """Click the page navigation tab for the given 0-based page index."""
    page.evaluate(f"""() => {{
        const root = document.querySelector('#viewer').shadowRoot;
        const btn = root && root.querySelector('button[data-a="sheet"][data-g="{page_index}"]');
        if (btn) btn.click();
    }}""")
    page.wait_for_timeout(600)


def type_on_page(page, page_index, text, settle_ms=1800):
    target = page.locator(
        f'#viewer .dve-print-page[data-page-index="{page_index}"] [data-bid]'
    ).first
    target.click()
    page.wait_for_timeout(300)
    page.keyboard.type(text)
    page.wait_for_timeout(settle_ms)


def scroll_page_to_top(page, page_index):
    """Scroll the page at page_index to show its top content."""
    page.evaluate(f"""() => {{
        const root = document.querySelector('#viewer').shadowRoot;
        const pg = root && root.querySelector('.dve-print-page[data-page-index="{page_index}"]');
        if (pg) pg.scrollIntoView({{block: 'start', behavior: 'instant'}});
    }}""")
    page.wait_for_timeout(400)


def try_without_tick(port, viewport=(1280, 800)):
    """Test if the repaint test passes WITHOUT the continuous-tick change."""
    orig = TICK_SITE.read_text()
    # Remove the positionReady===false block and its comment
    lines = orig.splitlines(keepends=True)
    out = []
    i = 0
    while i < len(lines):
        stripped = lines[i].strip()
        # Skip the comment block and the positionReady line
        if ("Drive lazy layout" in stripped or
                "After first paint, page 0" in stripped or
                "pages need more ticks" in stripped or
                "layout_complete" in stripped):
            i += 1
            continue
        if "positionReady === false" in stripped:
            i += 1
            continue
        out.append(lines[i])
        i += 1
    no_tick = "".join(out)
    TICK_SITE.write_text(no_tick)

    failures = []
    with sync_playwright() as pw:
        p, browser = launch_browser(pw, viewport)
        try:
            open_repaint_page(p, port)
            try:
                count = wait_for_pages(p, min_pages=2, timeout=8000)
                print(f"  [no-tick] page_count={count} — layout advanced WITHOUT tick fix")
            except Exception:
                failures.append(
                    "page_count >= 2 timed out without continuous-tick — layout stalled"
                )
                print("  [no-tick] FAIL page_count timeout — continuous-tick is REQUIRED")
        finally:
            p.close()
            browser.close()

    # Restore original
    TICK_SITE.write_text(orig)
    return failures


def take_screenshots(port):
    """Take 4 shots: ZPAGE1 on page 1, ZPAGE2 on page 2 (tab active), at 1280x800 and 1440x900."""
    SHOTS.mkdir(parents=True, exist_ok=True)
    results = {}

    for w, h in [(1280, 800), (1440, 900)]:
        print(f"\n--- {w}x{h} ---")
        with sync_playwright() as pw:
            page, browser = launch_browser(pw, (w, h))
            try:
                open_repaint_page(page, port)

                # Wait for multi-page layout to stabilize
                count = wait_for_pages(page, min_pages=2, timeout=12000)
                print(f"  page_count={count} ✓")

                # Scroll page 1 top into view before typing
                scroll_page_to_top(page, 0)
                page.wait_for_timeout(200)

                # Type ZPAGE1 on page 1 (clicks first editable block)
                type_on_page(page, 0, "ZPAGE1", settle_ms=1800)

                # Click page 1 tab to ensure it's active, scroll to top of page 1
                click_page_tab(page, 0)
                scroll_page_to_top(page, 0)
                page.wait_for_timeout(300)

                p1_ok = page.evaluate("""() => {
                    const root = document.querySelector('#viewer').shadowRoot;
                    const pg = root && root.querySelector('.dve-print-page[data-page-index="0"]');
                    const spans = pg ? Array.from(pg.querySelectorAll('span')) : [];
                    return spans.some(s => s.textContent.includes('ZPAGE1'));
                }""")
                print(f"  ZPAGE1 in DOM: {p1_ok}")

                shot1 = SHOTS / f"zpage1-{w}x{h}.png"
                page.screenshot(path=str(shot1))
                print(f"  Saved {shot1.name}")

                # Type ZPAGE2 on page 2
                type_on_page(page, 1, "ZPAGE2", settle_ms=2000)

                # Click page 2 tab to make it active, then scroll page 2 to top
                click_page_tab(page, 1)
                scroll_page_to_top(page, 1)
                page.wait_for_timeout(400)

                p2_ok = page.evaluate("""() => {
                    const root = document.querySelector('#viewer').shadowRoot;
                    const pg = root && root.querySelector('.dve-print-page[data-page-index="1"]');
                    const spans = pg ? Array.from(pg.querySelectorAll('span')) : [];
                    return spans.some(s => s.textContent.includes('ZPAGE2'));
                }""")
                print(f"  ZPAGE2 in DOM: {p2_ok}")

                # Verify Page 2 tab appears active
                tab2_active = page.evaluate("""() => {
                    const root = document.querySelector('#viewer').shadowRoot;
                    const btn = root && root.querySelector('button[data-a="sheet"][data-g="1"]');
                    return btn ? (btn.getAttribute('aria-current') === 'true' || btn.getAttribute('aria-selected') === 'true') : false;
                }""")
                print(f"  Page 2 tab active: {tab2_active}")

                shot2 = SHOTS / f"zpage2-{w}x{h}.png"
                page.screenshot(path=str(shot2))
                print(f"  Saved {shot2.name}")

                results[f"{w}x{h}"] = {
                    "p1_ok": p1_ok,
                    "p2_ok": p2_ok,
                    "tab2_active": tab2_active,
                    "shot1": shot1,
                    "shot2": shot2,
                }
            finally:
                page.close()
                browser.close()

    return results


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 7895
    server, thread = serve(SITE, port)
    try:
        # 1. Test without continuous-tick
        print("\n=== Testing without continuous-tick ===")
        tick_failures = try_without_tick(port)
        if tick_failures:
            print(f"\n  CONCLUSION: continuous-tick IS REQUIRED ({tick_failures[0]})")
        else:
            print("\n  CONCLUSION: continuous-tick is NOT needed")

        # 2. Take screenshots (with continuous-tick in place)
        print("\n=== Taking screenshots ===")
        results = take_screenshots(port)

        print("\n=== Summary ===")
        print(f"continuous-tick needed: {bool(tick_failures)}")
        all_ok = True
        for res, vals in results.items():
            ok = vals["p1_ok"] and vals["p2_ok"]
            all_ok = all_ok and ok
            status = "OK" if ok else "FAIL"
            print(f"  {res} [{status}]: ZPAGE1={vals['p1_ok']}, ZPAGE2={vals['p2_ok']}, tab2_active={vals['tab2_active']}")

        return 0 if all_ok else 1
    finally:
        server.shutdown()
        thread.join()


if __name__ == "__main__":
    sys.exit(main())
