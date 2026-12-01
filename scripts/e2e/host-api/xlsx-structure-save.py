# SPDX-License-Identifier: MIT
"""Catches #678: a ribbon structural edit as the first edit must survive save."""
import sys
sys.dont_write_bytecode = True
import io
import os
import xml.etree.ElementTree as ET
import zipfile
from playwright.sync_api import sync_playwright, expect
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
            # #dirty shows "clean"/"dirty" via the nitro-change event (no eval needed).
            # page.wait_for_function(str) uses eval() which CSP blocks; use expect() instead.
            page.goto(f'{base}/demo/host-api/csp.html?f=xlsx&mode=full')
            ready(page)
            # Cells carry data-testid="cell-XN" set by the WASM renderer.
            page.get_by_test_id('cell-C5').wait_for(timeout=10000)
            dirty = page.locator('#dirty')
            assert dirty.text_content() == 'clean', \
                f"expected clean initial state, got: {dirty.text_content()!r}"
            original = page.evaluate("async () => Array.from(await window.viewer.save())")
            assert values(original)['C5'] == '15', f"baseline C5={values(original).get('C5')}"
            page.get_by_test_id('cell-C5').click()
            page.get_by_role('button', name='Insert sheet columns left of the selection', exact=True).click()
            expect(dirty).to_have_text('dirty', timeout=10000)
            saved = page.evaluate("async () => Array.from(await window.viewer.save())")
            cells = values(saved)
            assert cells.get('C5') is None and cells['D5'] == '15', cells
            page.get_by_role('button', name='Undo', exact=True).click()
            expect(dirty).to_have_text('clean', timeout=10000)
            undone = page.evaluate("async () => Array.from(await window.viewer.save())")
            assert undone == original, 'Undo did not restore original bytes'
            print('PASS: first ribbon Insert columns -> dirty -> saved C5 empty/D5=15; undo -> clean/original bytes')
        finally:
            browser.close()


if __name__ == '__main__':
    main()
