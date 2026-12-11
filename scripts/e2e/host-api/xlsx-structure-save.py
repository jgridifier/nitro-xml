# SPDX-License-Identifier: MIT
"""Catches #678: a ribbon structural edit as the first edit must survive save."""
import sys
sys.dont_write_bytecode = True
import io
import os
import xml.etree.ElementTree as ET
import zipfile
from playwright.sync_api import sync_playwright
from common import server, ready

NS = {'s': 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'}


def _chrome():
    env = os.environ.get('HOST_API_CHROME')
    if env:
        return env
    for candidate in (
        '/home/box/.cache/ms-playwright/chromium_headless_shell-1254/chrome-headless-shell-linux64/chrome-headless-shell',
        '/home/box/.cache/ms-playwright/chromium_headless_shell-1248/chrome-headless-shell-linux64/chrome-headless-shell',
    ):
        if os.path.exists(candidate):
            return candidate
    return None


def values(data):
    with zipfile.ZipFile(io.BytesIO(bytes(data))) as package:
        root = ET.fromstring(package.read('xl/worksheets/sheet1.xml'))
    return {c.attrib['r']: c.findtext('s:v', namespaces=NS) for c in root.findall('.//s:c', NS)}


def edit_ready(page):
    page.evaluate("async () => { const d = window.viewer.document; if (d?.whenEditReady) await d.whenEditReady(); }")


def select_cell(page, ref):
    """Set the WASM selection to a cell reference (e.g. 'C5') via shellAction('select', ref).

    Clicking a cell in the shadow DOM (page.get_by_test_id / locator click) does not reach
    the WASM selection engine: cells are siblings of the viewport (.v), so pointer events
    dispatched on a cell div don't bubble through .v's event path.  The WASM exposes a
    public 'select' shell action (shell/actions.rs:SelectRef) that moves the caret directly.
    """
    page.evaluate(f"async () => await window.viewer.shellAction('select', '{ref}')")


def main():
    chrome = _chrome()
    with server() as base, sync_playwright() as p:
        browser = p.chromium.launch(
            **({} if not chrome else {'executable_path': chrome}),
            args=['--no-sandbox', '--disable-dev-shm-usage'],
        )
        try:
            page = browser.new_page(viewport={'width': 1440, 'height': 900})
            # csp.html uses an external script (no inline script) so it passes strict CSP.
            # mode=full mounts the full ribbon including the Insert columns button.
            page.goto(f'{base}/demo/host-api/csp.html?f=xlsx&mode=full')
            ready(page)
            # Cells carry data-testid="cell-XN" set by the WASM renderer; wait for C5.
            page.get_by_test_id('cell-C5').wait_for(timeout=10000)
            original = page.evaluate("async () => Array.from(await window.viewer.save())")
            assert values(original)['C5'] == '15', f"baseline C5={values(original).get('C5')}"
            # Set the WASM selection to C5 so Insert columns inserts before column C.
            select_cell(page, 'C5')
            # Home > Cells > Insert dropdown > Insert Sheet Columns.
            page.get_by_test_id('ribbon-command-insert-options').locator('visible=true').click()
            page.locator('.dm:not([hidden])').get_by_test_id('ribbon-command-cells.insert-columns').click()
            edit_ready(page)
            saved = page.evaluate("async () => Array.from(await window.viewer.save())")
            cells = values(saved)
            assert cells.get('C5') is None and cells['D5'] == '15', \
                f"after insert: C5={cells.get('C5')!r}, D5={cells.get('D5')!r}; expected C5=None, D5='15'"
            page.get_by_role('button', name='Undo', exact=True).click()
            edit_ready(page)
            undone = page.evaluate("async () => Array.from(await window.viewer.save())")
            assert undone == original, 'Undo did not restore original bytes'
            print('PASS: first ribbon Insert columns -> saved C5 empty/D5=15; undo -> original bytes')
        finally:
            browser.close()


if __name__ == '__main__':
    main()
