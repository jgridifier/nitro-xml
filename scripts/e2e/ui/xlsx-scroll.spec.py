#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""xlsx scrolling on cells_1m.xlsx (#764, Part of #636).

Plain host page, no host-side Resize event. Checks, per animation frame during
scripted wheel flings, that every visible row of the grid is painted (cells and row
headers cover the scrolling quadrant) and that the column and row headers stay locked
to it. Also checks the grid quadrant fills the element at 1280x800 and 1440x900.
Frame-time numbers are printed for the PR body only.
"""
import shutil
import statistics
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / 'scripts/e2e/host-api'))
import common  # noqa: E402
from playwright.sync_api import sync_playwright  # noqa: E402

FIXTURE = ROOT / 'fixtures/generated/xlsx/cells_1m.xlsx'
SIZES = [(1280, 800), (1440, 900)]
THEMES = ['light', 'dark']

RECORD = """() => {
  const sr = document.querySelector('#viewer').shadowRoot;
  window.__frames = [];
  window.__stop = false;
  let last = performance.now();
  const step = (t) => {
    const dt = t - last; last = t;
    const q = sr.querySelector('.xg-q-main').getBoundingClientRect();
    const span = (sel) => {
      let lo = Infinity, hi = -Infinity;
      for (const e of sr.querySelectorAll(sel)) {
        const b = e.getBoundingClientRect();
        if (!b.width && !b.height) continue;
        lo = Math.min(lo, b.top); hi = Math.max(hi, b.bottom);
      }
      return [lo, hi];
    };
    const [cT, cB] = span('.xg-q-main .xg-c');
    const [hT, hB] = span('.xg-hdr-row .xg-hd');
    let colL = Infinity;
    for (const e of sr.querySelectorAll('.xg-hdr-col .xg-hd')) colL = Math.min(colL, e.getBoundingClientRect().left);
    window.__frames.push({
      dt,
      cellTopGap: cT - q.top, cellBottomGap: q.bottom - cB,
      hdrTopGap: hT - q.top, hdrBottomGap: q.bottom - hB,
      colHdrLeftGap: colL - q.left,
    });
    if (!window.__stop) requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}"""

STATE = """() => {
  const sr = document.querySelector('#viewer').shadowRoot;
  const q = sr.querySelector('.xg-q-main').getBoundingClientRect();
  const host = document.querySelector('#viewer').getBoundingClientRect();
  return { qw: q.width, qh: q.height, hw: host.width, hh: host.height,
           plane: sr.querySelector('.xg-q-main .xg-plane').style.transform,
           firstRow: sr.querySelector('.xg-hdr-row .xg-hd')?.textContent };
}"""


def fling(page, plan):
    for dx, dy in plan:
        page.mouse.wheel(dx, dy)
        page.wait_for_timeout(8)


def run(browser, base, width, height, theme):
    page = browser.new_page(viewport={'width': width, 'height': height}, bypass_csp=True)
    errors = []
    page.on('pageerror', lambda e: errors.append(str(e)))
    page.goto(f'{base}/demo/host-api/xlsx-scroll.html?src=/fixtures/generated/xlsx/cells_1m.xlsx')
    page.wait_for_function('window.ready === true', timeout=90000)
    page.evaluate('t => { document.documentElement.dataset.theme = t; }', theme)
    page.wait_for_timeout(500)
    assert not errors, errors

    state = page.evaluate(STATE)
    # ResizeObserver fill: grid quadrant spans the element minus the row-header gutter.
    assert state['hw'] > width - 20, state
    assert state['qw'] >= state['hw'] - 80, f'grid does not fill the element width: {state}'
    assert state['qh'] >= state['hh'] - 80, f'grid does not fill the element height: {state}'

    page.evaluate(RECORD)
    page.mouse.move(width // 2, height // 2)
    # Mouse wheel fast down, trackpad flick (small fast deltas with x drift), long jump, return.
    fling(page, [(0, 400)] * 60)
    fling(page, [(0, 60 + i * 12) for i in range(40)])
    fling(page, [(30, 1200)] * 25)
    fling(page, [(-30, -1500)] * 40)
    page.wait_for_timeout(300)
    page.evaluate('window.__stop = true')
    frames = page.evaluate('window.__frames')
    end = page.evaluate(STATE)
    page.screenshot(path=str(OUT / f'xlsx-scroll-{width}x{height}-{theme}.png'))
    page.close()

    assert len(frames) > 60, f'only {len(frames)} frames recorded'
    tol = 1.0
    unpainted = [f for f in frames if f['cellTopGap'] > tol or f['cellBottomGap'] > tol
                 or f['hdrTopGap'] > tol or f['hdrBottomGap'] > tol]
    unlocked = [f for f in frames if f['colHdrLeftGap'] > tol]
    dts = sorted(f['dt'] for f in frames[1:])
    print(f'{width}x{height} {theme}: frames={len(frames)} p50={statistics.median(dts):.1f}ms '
          f'p95={dts[int(len(dts) * .95)]:.1f}ms max={dts[-1]:.1f}ms unpainted={len(unpainted)} unlocked={len(unlocked)}')
    assert not unpainted, f'{len(unpainted)} frames with an unpainted visible row, first: {unpainted[0]}'
    assert not unlocked, f'{len(unlocked)} frames with column headers off the grid, first: {unlocked[0]}'


def ensure_fixture():
    if not FIXTURE.exists():
        subprocess.run([sys.executable, str(ROOT / 'fixtures/gen/generate.py'), '--id', 'gen-xlsx-cells-1m'], check=True)


OUT = ROOT / 'scripts/e2e/host-api/out'

if __name__ == '__main__':
    ensure_fixture()
    OUT.mkdir(parents=True, exist_ok=True)
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 0
    common.assemble()
    target = common.SITE / 'fixtures/generated/xlsx'
    target.mkdir(parents=True, exist_ok=True)
    shutil.copy(FIXTURE, target / FIXTURE.name)
    with common.server() as base, sync_playwright() as p:
        browser = p.chromium.launch(executable_path=common.CHROME if Path(common.CHROME).exists() else None)
        for w, h in SIZES:
            for theme in THEMES:
                run(browser, base, w, h, theme)
        browser.close()
    print('xlsx-scroll: ok')
