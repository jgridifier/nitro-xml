# SPDX-License-Identifier: MIT
"""applyEdit errors the host sees must say what was expected (Part of #531).

Catches: an unknown command id surfacing as a bare "unsupported edit op", and malformed
JSON / a missing `command` surfacing as serde's raw message with no hint of the valid shape.
Every case must reject (a resolved promise is a failure) with the documented text.
"""
import sys
sys.dont_write_bytecode = True
import os
from pathlib import Path
from playwright.sync_api import sync_playwright
from common import CHROME as BOX_CHROME, server, ready

# Explicit override, else the box-local shell when present, else Playwright's own Chromium (CI).
CHROME = os.environ.get('HOST_API_CHROME') or (BOX_CHROME if Path(BOX_CHROME).exists() else None)

# One real command id per format, taken from the registry the unknown-command error lists.
VALID = {'xlsx': 'setCellInput', 'docx': 'insertText', 'pptx': 'setShapeText'}

ATTEMPT = """async spec => {
    try { return { resolved: await viewer.document.applyEdit(spec) }; }
    catch (e) { return { rejected: String(e && e.message || e) }; }
}"""

def rejection(page, spec):
    out = page.evaluate(ATTEMPT, spec)
    assert 'rejected' in out, f'applyEdit({spec!r}) must reject, resolved with {out}'
    return out['rejected']

def check(browser, base, fmt):
    page = browser.new_page()
    try:
        page.goto(f'{base}/demo/host-api/csp.html?f={fmt}')
        ready(page)
        msg = rejection(page, '{"command":"cell.set-input"}')
        assert 'unknown edit command `cell.set-input`' in msg, msg
        assert 'valid commands:' in msg and 'README' in msg, msg
        listed = msg.split('valid commands:')[1].split('(see')[0]
        assert VALID[fmt] in listed, f'{fmt}: {VALID[fmt]} missing from valid list: {listed}'
        msg = rejection(page, '{bad')
        assert 'not valid JSON' in msg and '"command"' in msg, msg
        msg = rejection(page, '{}')
        assert 'needs a string `command`' in msg, msg
        msg = rejection(page, '{"command":5}')
        assert 'needs a string `command`' in msg, msg
        print(f'PASS {fmt}: unknown command lists valid ids; malformed JSON and missing command explain the expected shape', flush=True)
    finally: page.close()

def main():
    failures = []
    with server() as base, sync_playwright() as p:
        browser = p.chromium.launch(**({'executable_path': CHROME} if CHROME else {}), args=['--no-sandbox', '--disable-dev-shm-usage'])
        try:
            for fmt in VALID:
                try: check(browser, base, fmt)
                except Exception as e:
                    failures.append(fmt)
                    print(f'FAIL {fmt}: {e}', flush=True)
        finally: browser.close()
    print(f'failures: {len(failures)}', flush=True)
    return 1 if failures else 0

if __name__ == '__main__': sys.exit(main())
