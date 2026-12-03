# SPDX-License-Identifier: MIT
"""#737: progressive xlsx open on cells_1m.

Asserts (via host events) that the first grid paint precedes parse-complete, that
rows 1-40 painted at first paint equal the fully parsed values, and that an edit
sent before edit-ready is refused (edit_not_ready) with a visible read-only hint.
"""
import sys
sys.dont_write_bytecode = True
import glob
import os
import shutil
import subprocess
from playwright.sync_api import sync_playwright
import common
from common import server, ready, ROOT

FIXTURE = ROOT / 'fixtures/generated/xlsx/cells_1m.xlsx'

INIT = """
window.__ev = [];
const snap = () => Array.from((document.querySelector('#viewer').shadowRoot || document.querySelector('#viewer')).querySelectorAll('[data-testid^="cell-"]'))
  .filter(n => n.textContent.trim() !== '')
  .map(n => [n.getAttribute('data-testid'), n.textContent]);
const shot = (type) => {
  const cells = snap();
  window.__ev.push({ type, t: performance.now(), cells });
  if (type === 'nitro-first-paint') {
    const d = document.querySelector('#viewer').document;
    window.__early = d.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 0, row: 0, col: 0, text: 'x' }))
      .then(() => ({ ok: true }), (e) => ({ ok: false, code: e && e.code }))
      .then((r) => { window.__hint = !!d._root.getRootNode().querySelector('[data-testid="readonly-hint"]'); return r; });
  }
};
for (const t of ['nitro-first-paint', 'nitro-parse-complete'])
  document.addEventListener(t, () => shot(t), true);
"""


def _chrome():
    env = os.environ.get('HOST_API_CHROME')
    if env:
        return env
    for root in ('/home/box/.cache/ms-playwright', os.path.expanduser('~/.cache/ms-playwright')):
        hits = sorted(glob.glob(f'{root}/chromium_headless_shell-*/chrome-headless-shell-linux64/chrome-headless-shell'))
        if hits:
            return hits[-1]
    return None


# Records every placeholder-band state change (and whether parse had completed by then), so the
# assertion does not depend on catching a transient state by polling.
BAND_WATCH = """
window.__band = [];
const watch = () => {
  const root = document.querySelector('#viewer')?.shadowRoot;
  if (!root) return requestAnimationFrame(watch);
  new MutationObserver(() => {
    const b = root.querySelector('[data-testid="placeholder-band"]');
    // A frame apply re-renders the grid and drops the band element: that is "no longer shown".
    const shown = !!b && !b.hidden;
    if (!b && !window.__band.length) return;
    const last = window.__band[window.__band.length - 1];
    if (last ? last.shown !== shown : shown)
      window.__band.push({ shown, parsed: window.__ev.some(e => e.type === 'nitro-parse-complete') });
  }).observe(root, { subtree: true, childList: true, attributes: true, attributeFilter: ['hidden'] });
};
watch();
"""


def scroll_during_parse(browser, base):
    page = browser.new_page(viewport={'width': 1280, 'height': 800})
    try:
        page.add_init_script(INIT)
        page.add_init_script(BAND_WATCH)
        page.goto(f'{base}/demo/host-api/csp.html?f=xlsx&mode=full&file=/fixtures/generated/xlsx/cells_1m.xlsx')
        # #737: scroll while the worker is still parsing. The grid must keep painting (no frozen
        # UI): row 301 appears before parse-complete, with no console errors.
        page.wait_for_function('() => window.__ev.length >= 1', timeout=60000)
        page.mouse.move(600, 400)
        page.mouse.wheel(0, 3000)
        page.wait_for_function(
            '''() => { const r = document.querySelector('#viewer').shadowRoot;
              return !!r.querySelector('[data-testid="cell-A301"]')?.textContent.trim(); }''',
            timeout=60000)
        mid = page.evaluate('''() => ({
          parsed: window.__ev.some(e => e.type === 'nitro-parse-complete'),
          a301: document.querySelector('#viewer').shadowRoot.querySelector('[data-testid="cell-A301"]').textContent })''')
        assert not mid['parsed'], 'scroll was only served after parse-complete (grid frozen during parse)'
        # Catches: scrolling past unpainted rows during parse showing stale/blank cells with no
        # placeholder band, or a band that never gives way to the real rows.
        band = page.evaluate('window.__band')
        assert band and band[0] == {'shown': True, 'parsed': False}, f'placeholder band not shown mid-parse: {band}'
        assert any(not b['shown'] for b in band), f'placeholder band never replaced by real rows: {band}'
        assert page.locator('[data-testid="placeholder-band"]').is_hidden(), 'band still visible after row 301 painted'
        ready(page)
        page.wait_for_timeout(1500)
        after = page.evaluate('''() => document.querySelector('#viewer').shadowRoot
          .querySelector('[data-testid="cell-A301"]')?.textContent''')
        assert after == mid['a301'], f'row 301 changed between mid-parse and full parse: {mid["a301"]!r} vs {after!r}'
        errs = page.evaluate('window.errors')
        assert errs == [], errs
        print('PASS: scrolled to row 301 before parse-complete (placeholder band shown, then replaced); values unchanged after full parse')
    finally:
        page.close()


def main():
    if not FIXTURE.exists():
        subprocess.run([sys.executable, 'fixtures/gen/generate.py', '--id', 'gen-xlsx-cells-1m'], cwd=ROOT, check=True)
    chrome = _chrome()
    with server() as base, sync_playwright() as p:
        dest = common.SITE / 'fixtures/generated/xlsx'
        dest.mkdir(parents=True, exist_ok=True)
        shutil.copy(FIXTURE, dest / FIXTURE.name)
        browser = p.chromium.launch(**({} if not chrome else {'executable_path': chrome}),
                                    args=['--no-sandbox', '--disable-dev-shm-usage'])
        try:
            page = browser.new_page(viewport={'width': 1280, 'height': 800})
            page.add_init_script(INIT)
            page.goto(f'{base}/demo/host-api/csp.html?f=xlsx&mode=full&file=/fixtures/generated/xlsx/cells_1m.xlsx')
            ready(page)
            ev = page.evaluate('window.__ev')
            types = [e['type'] for e in ev]
            assert types == ['nitro-first-paint', 'nitro-parse-complete'], f'event order: {types}'
            first, done = ev
            assert first['t'] <= done['t']
            assert first['cells'], 'first paint carried no cells'
            full = dict(map(tuple, done['cells']))
            early = dict(map(tuple, first['cells']))
            rows = lambda d: {k: v for k, v in d.items() if int(''.join(c for c in k[5:] if c.isdigit())) <= 40}
            assert rows(early) and rows(early) == rows(full), 'rows 1-40 differ between first paint and full parse'
            res = page.evaluate('window.__early')
            assert res == {'ok': False, 'code': 'edit_not_ready'}, f'early edit: {res}'
            print('PASS: first-paint < parse-complete; rows 1-40 stable; early edit refused with edit_not_ready')
            # hint is shown at refusal time; it must have been rendered
            assert page.evaluate("window.__hint === true"), 'read-only hint was not visible when edit refused'
            errs = page.evaluate('window.errors')
            assert errs == [], errs
            scroll_during_parse(browser, base)
        finally:
            browser.close()


if __name__ == '__main__':
    main()
