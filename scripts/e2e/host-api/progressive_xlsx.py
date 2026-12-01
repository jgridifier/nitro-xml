#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Progressive xlsx open (#737): first grid paint precedes parse-complete; edits are refused until then.

Opens fixtures/generated/xlsx/cells_1m.xlsx (generated on demand) in an editable <nitro-xlsx>.
"""
import functools
import http.server
import subprocess
import sys
import threading
from pathlib import Path

sys.dont_write_bytecode = True
from playwright.sync_api import sync_playwright
from common import CHROME, ROOT, SITE, assemble

FIXTURE = ROOT / 'fixtures/generated/xlsx/cells_1m.xlsx'


class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def expect(actual, expected, message):
    assert actual == expected, f'{message}: expected {expected!r}, got {actual!r}'


GRID_TEXT = """() => {
    const g = document.querySelector('#viewer')?.shadowRoot?.querySelector('.xg-root');
    if (!g) return null;
    const rows = new Map();
    for (const c of g.querySelectorAll('.xg-tx')) {
        const top = Math.round(c.getBoundingClientRect().top);
        rows.set(top, (rows.get(top) || []).concat([[Math.round(c.getBoundingClientRect().left), c.textContent]]));
    }
    return [...rows.entries()].sort((a, b) => a[0] - b[0]).map(([, cells]) => cells.sort((a, b) => a[0] - b[0]).map(c => c[1]).join('|'));
}"""


def main():
    if not FIXTURE.exists():
        subprocess.run([sys.executable, str(ROOT / 'fixtures/gen/generate.py'), '--id', 'gen-xlsx-cells-1m'], check=True)
    assemble()
    target = SITE / 'fixtures/generated/xlsx'
    target.mkdir(parents=True, exist_ok=True)
    (target / FIXTURE.name).write_bytes(FIXTURE.read_bytes())
    with http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(Handler, directory=str(SITE))) as srv:
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            run(f'http://127.0.0.1:{srv.server_port}')
        finally:
            srv.shutdown()


def run(base):
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=CHROME) if CHROME and Path(CHROME).exists() else pw.chromium.launch()
        page = browser.new_page(viewport={'width': 1280, 'height': 800})
        console = []
        page.on('console', lambda m: console.append(m.text) if m.type == 'error' else None)
        page.on('pageerror', lambda e: console.append(str(e)))
        page.goto(f'{base}/demo/host-api/progressive-xlsx.html?src=/fixtures/generated/xlsx/cells_1m.xlsx')
        page.wait_for_function('() => window.progress?.some(p => p.phase === "first-paint")', timeout=60000)
        first_rows = page.evaluate(GRID_TEXT)
        state = page.evaluate('() => window.progress.map(p => p.phase)')
        # Catches: a host-visible parse-complete that fires before the grid has painted anything.
        expect(state[0], 'first-paint', 'first progress event')
        assert first_rows and len(first_rows) >= 10, f'first paint has no grid rows: {first_rows}'
        # Catches: edits dropped silently while the worker is still parsing.
        refused = page.evaluate("""async () => {
            const d = document.querySelector('#viewer').document;
            if (d._eR === null) return {skipped: true};
            try { await d.applyEdit(JSON.stringify({command: 'setCellInput', sheet: 0, row: 0, col: 0, text: 'x'})); return {code: null}; }
            catch (e) { return {code: e.code}; }
        }""")
        if not refused.get('skipped'):
            expect(refused['code'], 'edit_not_ready', 'applyEdit before parse-complete')
            expect(page.locator('[data-testid="readonly-hint"]').is_visible(), True, 'read-only hint visible')
        # Scroll to the last row while parsing: a placeholder band, never a frozen or blank grid.
        scrolled = page.evaluate("""() => {
            const sc = document.querySelector('#viewer').shadowRoot.querySelector('.xg-scroller');
            if (!sc || window.progress.some(p => p.phase === 'parse-complete')) return false;
            sc.scrollTop = sc.scrollHeight;
            return true;
        }""")
        if scrolled:
            page.locator('[data-testid="placeholder-band"]').wait_for(state='visible', timeout=5000)
        page.wait_for_function('() => window.progress.some(p => p.phase === "parse-complete")', timeout=120000)
        phases = page.evaluate('() => window.progress.map(p => p.phase)')
        expect(phases, ['first-paint', 'parse-complete'], 'progress order')
        page.evaluate('() => document.querySelector("#viewer").document.whenEditReady()')
        expect(page.locator('[data-testid="readonly-hint"]').count() == 0 or not page.locator('[data-testid="readonly-hint"]').is_visible(), True, 'hint cleared after parse')
        page.wait_for_timeout(1000)
        if scrolled:
            expect(page.locator('[data-testid="placeholder-band"]').is_visible(), False, 'placeholder band cleared')
            tail_rows = page.evaluate(GRID_TEXT)
            assert tail_rows and any(r.strip('|') for r in tail_rows), f'no real rows after scrolling to the end: {tail_rows}'
            page.evaluate("""() => { document.querySelector('#viewer').shadowRoot.querySelector('.xg-scroller').scrollTop = 0; }""")
            page.wait_for_timeout(1000)
        final_rows = page.evaluate(GRID_TEXT)
        n = min(40, len(first_rows), len(final_rows))
        expect(final_rows[:n], first_rows[:n], 'rows 1-40 match the fully parsed values')
        expect(page.evaluate('() => window.errors'), [], 'page errors')
        expect(console, [], 'console errors')
        browser.close()
    print('progressive-xlsx: PASS')


if __name__ == '__main__':
    main()
