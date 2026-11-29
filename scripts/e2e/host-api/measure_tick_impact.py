#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Measure docx L/XL first-paint times with vs without the continuous-tick change.

Runs 5 fresh-browser samples per condition (3 conditions: main-branch-no-tick,
PR-with-tick). Wraps the heavy loop in subprocess flock externally.

Usage: python3 scripts/e2e/host-api/measure_tick_impact.py [--no-tick]
  --no-tick   Remove the positionReady tick before measuring (simulates pre-PR)
"""
import argparse
import http.server
import math
import os
import shutil
import socket
import sys
import threading
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SITE = ROOT / "_site"
TICK_SITE = ROOT / "_site" / "demo" / "nitro-xml" / "loader" / "lazy" / "worker-host-tick.js"
PERF_PAGE = SITE / "demo" / "perf-e2e.html"

CHROMIUM = os.environ.get(
    "HOST_API_CHROME",
    "/home/box/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell",
)

FIXTURES = {
    ("docx", "L"):  "fixtures/generated/docx/pages_500.docx",
    ("docx", "XL"): "fixtures/generated/docx/xl_a.docx",
}

RUNS = 5


def find_free_port():
    s = socket.socket()
    s.bind(("", 0))
    p = s.getsockname()[1]
    s.close()
    return p


class H(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_): pass
    def guess_type(self, path):
        if str(path).endswith(".wasm"):
            return "application/wasm"
        return super().guess_type(path)


def serve(site_dir, port):
    handler = lambda *a, **kw: H(*a, directory=str(site_dir), **kw)
    server = http.server.HTTPServer(("127.0.0.1", port), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def remove_tick(tick_path):
    orig = tick_path.read_text()
    lines = orig.splitlines(keepends=True)
    out = []
    i = 0
    while i < len(lines):
        s = lines[i].strip()
        if ("Drive lazy layout" in s or "After first paint" in s or
                "pages need more" in s or "layout_complete" in s):
            i += 1
            continue
        if "positionReady === false" in s:
            i += 1
            continue
        out.append(lines[i])
        i += 1
    tick_path.write_text("".join(out))
    return orig


def measure_fixture(fmt, tier, fixture_rel, port, pw):
    if not PERF_PAGE.exists():
        shutil.copy2(ROOT / "perf/browser-e2e.html", PERF_PAGE)
    url = f"http://127.0.0.1:{port}/demo/perf-e2e.html?f={fmt}&src=/{fixture_rel}"
    samples = []
    for i in range(RUNS):
        try:
            launch = {"args": ["--no-sandbox", "--disable-dev-shm-usage"]}
            if CHROMIUM and os.path.exists(CHROMIUM):
                launch["executable_path"] = CHROMIUM
            browser = pw.chromium.launch(**launch)
            ctx = browser.new_context()
            page = ctx.new_page()
            try:
                page.goto(url, timeout=120_000, wait_until="domcontentloaded")
                page.wait_for_function("window.__perfPaintMs !== undefined", timeout=120_000)
                val = page.evaluate("window.__perfPaintMs")
                if isinstance(val, (int, float)) and val > 0:
                    samples.append(float(val))
                    print(f"    run {i+1}: {val:.0f} ms", flush=True)
                else:
                    print(f"    run {i+1}: null/error", flush=True)
            finally:
                ctx.close()
                browser.close()
        except Exception as e:
            print(f"    run {i+1}: error {e}", flush=True)
    return samples


def stats(samples):
    if not samples:
        return "no data"
    s = sorted(samples)
    n = len(s)
    med = s[n // 2] if n % 2 else (s[n//2-1] + s[n//2]) / 2
    p80 = s[int(0.8 * n)]
    mn = min(s)
    mx = max(s)
    return f"median={med:.0f} p80={p80:.0f} min={mn:.0f} max={mx:.0f} ms (n={n})"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--no-tick", action="store_true")
    args = ap.parse_args()

    from playwright.sync_api import sync_playwright

    orig_tick = None
    label = "with-tick (PR)"
    if args.no_tick:
        orig_tick = remove_tick(TICK_SITE)
        label = "no-tick (pre-PR baseline)"

    # Ensure fixtures are in _site
    fixtures_dst = SITE / "fixtures" / "generated"
    if not fixtures_dst.exists():
        fixtures_dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(ROOT / "fixtures" / "generated", fixtures_dst)

    port = find_free_port()
    server = serve(SITE, port)
    print(f"\n--- docx L/XL timing [{label}] ---", flush=True)

    results = {}
    try:
        with sync_playwright() as pw:
            for (fmt, tier), fixture_rel in FIXTURES.items():
                if not (ROOT / fixture_rel).exists():
                    print(f"  SKIP {fmt}-{tier}: fixture missing")
                    continue
                print(f"\n  {fmt}-{tier} ({fixture_rel}):", flush=True)
                samples = measure_fixture(fmt, tier, fixture_rel, port, pw)
                st = stats(samples)
                results[f"{fmt}-{tier}"] = st
                print(f"  => {st}", flush=True)
    finally:
        server.shutdown()
        if orig_tick is not None:
            TICK_SITE.write_text(orig_tick)
            print("\n[restored tick file]", flush=True)

    print("\n=== Results ===")
    for k, v in results.items():
        print(f"  {k}: {v}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
