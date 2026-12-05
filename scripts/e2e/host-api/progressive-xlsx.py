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
// The grid lives in the element's shadow root; a light-DOM query never sees a cell.
const snap = () => Array.from(document.querySelector('#viewer').shadowRoot.querySelectorAll('[data-testid^="cell-"]'))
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
        finally:
            browser.close()


if __name__ == '__main__':
    main()
