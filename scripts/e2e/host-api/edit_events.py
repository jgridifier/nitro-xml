#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""nitro-edit host event (#755): real typing into B2, a docx paragraph and a pptx title.

Assemble _site as described in scripts/ci/host_api_e2e.sh, then run with pw-venv Python.
Optional positional preferred port (default: OS-assigned); if occupied, bind a fresh
OS-assigned port. No synthetic input or model edits.
"""
import errno
import functools
import http.server
import json
import sys
import threading
from playwright.sync_api import sync_playwright

import selection_dirty as sd


def open_page(browser, port, fmt):
    page = browser.new_page(viewport={"width": 1400, "height": 900})
    # Installed before the module runs so load-time events are never missed.
    page.add_init_script("""window.hostEdits = [];
        document.addEventListener('nitro-edit', e => {
            if (e.target.id === 'viewer') window.hostEdits.push(e.detail);
        }, true);""")
    page.goto(f"http://127.0.0.1:{port}/demo/host-api/selection-dirty.html?f={fmt}")
    page.wait_for_function("document.querySelector('#log').textContent.includes('loaded')")
    page.wait_for_function("typeof document.querySelector('#viewer').document.whenEditReady === 'function'")
    page.evaluate("document.querySelector('#viewer').document.whenEditReady()")
    page.locator('#viewer .nxp').wait_for(state='attached')
    page.wait_for_timeout(500)
    return page


def edits(page):
    return page.evaluate("window.hostEdits")


def check(page, fmt):
    # Catches: hosts only learning "dirty" with no idea which cell/paragraph/shape changed.
    sd.expect(edits(page), [], 'no nitro-edit on load')
    if fmt == 'xlsx':
        page.mouse.click(*sd.cell_point(page, 1, 1))
    else:
        sd.click_text(page, fmt)
    page.wait_for_timeout(600)
    sd.expect(edits(page), [], 'selection/focus must not emit nitro-edit')
    page.keyboard.type('x')
    if fmt == 'xlsx':
        page.keyboard.press('Enter')  # commits B2; the cursor moves to B3
    page.wait_for_function("window.hostEdits.length > 0", timeout=3000)
    page.wait_for_timeout(700)
    expected = {
        'xlsx': {'format': 'xlsx', 'kind': 'cell-range',
                 'target': {'sheet': 'Sheet1', 'sheetIndex': 0, 'range': 'B2'}},
        'docx': {'format': 'docx', 'kind': 'paragraph-range',
                 'target': {'startParagraph': 0, 'endParagraph': 0}},
        'pptx': {'format': 'pptx', 'kind': 'shape',
                 'target': {'slide': 0, 'shapeId': 'ppt/slides/slide1.xml-shape-0'}},
    }[fmt]
    expected.update({'cause': 'edit', 'seq': 1})
    sd.expect(edits(page), [expected], 'exactly one nitro-edit with the edited target')
    assert 'values' not in json.dumps(edits(page)), 'payload must not carry cell values'
    # Arrow navigation and a no-op key after the edit must stay silent.
    page.keyboard.press('ArrowRight')
    page.wait_for_timeout(700)
    sd.expect(len(edits(page)), 1, 'navigation must not emit nitro-edit')
    # A keyboard undo is a second burst reported with cause "undo" and the next seq.
    page.keyboard.press('Control+z')
    page.wait_for_function("window.hostEdits.length > 1", timeout=3000)
    page.wait_for_timeout(700)
    sd.expect([(e['cause'], e['seq']) for e in edits(page)], [('edit', 1), ('undo', 2)], 'undo reports cause and seq')
    sd.expect(len(edits(page)), 2, 'one event for the undo burst')
    # reload() resets silently.
    page.evaluate("""async () => {
        const el = document.querySelector('#viewer');
        const bytes = await el.save();
        await el.reload(bytes);
    }""")
    page.wait_for_timeout(700)
    sd.expect(len(edits(page)), 2, 'reload() must not emit nitro-edit')
    print(f'  PASS {fmt}: one nitro-edit with target {json.dumps(expected["target"])}; silent on load/select/navigate/reload', flush=True)


def bind_server(port, handler):
    try:
        return http.server.ThreadingHTTPServer(('127.0.0.1', port), handler)
    except OSError as error:
        if error.errno != errno.EADDRINUSE or port == 0:
            raise
        print(f'edit_events: port {port} is occupied; binding an OS-assigned port',
              file=sys.stderr, flush=True)
        return http.server.ThreadingHTTPServer(('127.0.0.1', 0), handler)


def main():
    failures = []
    handler = functools.partial(sd.Handler, directory=str(sd.SITE))
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 0
    with bind_server(port, handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with sync_playwright() as p:
                browser = p.chromium.launch(**({} if not sd.CHROME else {"executable_path": sd.CHROME}),
                                            args=['--no-sandbox', '--disable-dev-shm-usage'])
                try:
                    for fmt in (sys.argv[2:] or ('xlsx', 'docx', 'pptx')):
                        page = None
                        try:
                            page = open_page(browser, server.server_port, fmt)
                            check(page, fmt)
                        except Exception as error:
                            failures.append(f'{fmt}: {error}')
                            print(f'  FAIL {fmt}: {error}', flush=True)
                        finally:
                            if page:
                                page.close()
                finally:
                    browser.close()
        finally:
            server.shutdown()
            thread.join()
    print(f'\nfailures: {len(failures)}', flush=True)
    return 1 if failures else 0


if __name__ == '__main__':
    sys.exit(main())
