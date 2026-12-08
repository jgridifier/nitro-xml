# SPDX-License-Identifier: MIT
"""Guard stable selectors across all formats/modes and chrome replacement."""
import json
import os
import sys
sys.dont_write_bytecode = True
from pathlib import Path
from playwright.sync_api import sync_playwright, TimeoutError as PlaywrightTimeout
from common import CHROME as BOX_CHROME, server, ready

# HOST_API_CHROME wins; the box-local shell is used only when present; else Playwright's own Chromium.
CHROME = os.environ.get('HOST_API_CHROME') or (BOX_CHROME if os.path.exists(BOX_CHROME) else None)

CONTRACT = json.loads(Path(__file__).with_suffix('.json').read_text())

def check(browser, base, fmt, mode):
    # Catches: DOM replacement dropping documented selectors in full or embedded mode.
    page = browser.new_page()
    try:
        page.goto(f'{base}/demo/host-api/csp.html?f={fmt}&mode={mode}')
        ready(page)
        required = CONTRACT['common'] + CONTRACT[mode] + CONTRACT[fmt]
        if mode == 'embedded': required += CONTRACT['embeddedButtons'][fmt]
        if mode == 'full' and fmt == 'xlsx': required += ['sheet-tabs']
        for phase in ('open', 'chrome replacement'):
            for testid in required:
                page.locator(f'[data-testid="{testid}"]').first.wait_for(state='attached', timeout=5000)
            # Command buttons: shell strip (data-a=cmd, docx/pptx), the ribbon's tiles (full mode, every format; xlsx
            # has no data-a=cmd strip since #994 sends command state instead), and the embedded toolbar's buttons.
            commands = page.locator('#viewer button[data-a="cmd"], .ox .rbn button[data-k], #viewer button.nx-b')
            commands.first.wait_for(state='attached', timeout=5000)
            assert commands.count(), 'No ribbon commands to check'
            for command in commands.all():
                assert command.get_attribute('data-testid'), 'Ribbon command has no stable test id'
            if phase == 'open': page.evaluate('() => viewer.shellAction("zoom-in")')
        if mode == 'full':
            for tab, ids in CONTRACT['ribbon'][fmt].items():
                page.locator(f'.ox [data-testid="ribbon-tab-{tab.lower()}"]').click()
                missing = []
                for testid in ids:
                    try: page.locator(f'.ox .rbn [data-testid="{testid}"]').first.wait_for(state='attached', timeout=10000)
                    except PlaywrightTimeout: missing.append(testid)
                if missing:
                    # Menu-borne ids render only in .dm after their menu opens; .dm is rebuilt per open, so check after each.
                    for i in range(page.locator('.ox .rbn .rb.dd').count()):
                        page.locator('.ox .rbn .rb.dd').nth(i).click()
                        missing = [t for t in missing if not page.locator(f'.ox .dm [data-testid="{t}"]').count()]
                    page.keyboard.press('Escape')
                assert not missing, f'{fmt}/{mode} ribbon tab {tab}: missing ids {missing}'
            page.locator('.ox [data-testid="file-menu"]').click()
            page.locator('.ox [data-testid="file-save"]').wait_for(state='visible')
        print(f'PASS {fmt}/{mode}: {len(required)} documented ids + every rendered command; survives chrome replacement', flush=True)
    finally: page.close()

def main():
    failures = []
    with server() as base, sync_playwright() as p:
        browser = p.chromium.launch(**({'executable_path': CHROME} if CHROME else {}), args=['--no-sandbox', '--disable-dev-shm-usage'])
        try:
            for fmt in ('docx', 'xlsx', 'pptx'):
                for mode in ('full', 'embedded'):
                    try: check(browser, base, fmt, mode)
                    except Exception as e:
                        failures.append((fmt, mode))
                        print(f'FAIL {fmt}/{mode}: {e}', flush=True)
        finally: browser.close()
    print(f'failures: {len(failures)}', flush=True)
    return bool(failures)

if __name__ == '__main__': sys.exit(main())
