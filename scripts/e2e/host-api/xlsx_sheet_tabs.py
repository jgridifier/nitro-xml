# SPDX-License-Identifier: MIT
"""Sheet tab strip: 30 sheets scroll the active tab into view, overflow buttons appear, and
`sheetPr/tabColor` reaches the tab (#765)."""
import io
import os
import sys
sys.dont_write_bytecode = True
import zipfile
from playwright.sync_api import sync_playwright
from common import CHROME as BOX_CHROME, SITE, server, ready

# HOST_API_CHROME wins; the box-local shell is used only when present; else Playwright's own Chromium.
CHROME = os.environ.get('HOST_API_CHROME') or (BOX_CHROME if os.path.exists(BOX_CHROME) else None)

SHEETS = 30
COLORED = {0: 'FFFF0000', 4: 'FF00B050'}

def workbook():
    # Catches: a many-sheet workbook whose active tab sits off-screen with no way to scroll to it.
    files = {
        '[Content_Types].xml': '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
        + ''.join(f'<Override PartName="/xl/worksheets/sheet{i + 1}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>' for i in range(SHEETS)) + '</Types>',
        '_rels/.rels': '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>',
        'xl/workbook.xml': '<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><bookViews><workbookView activeTab="24"/></bookViews><sheets>'
        + ''.join(f'<sheet name="Sheet {i + 1}" sheetId="{i + 1}" r:id="rId{i + 1}"/>' for i in range(SHEETS)) + '</sheets></workbook>',
        'xl/_rels/workbook.xml.rels': '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
        + ''.join(f'<Relationship Id="rId{i + 1}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i + 1}.xml"/>' for i in range(SHEETS)) + '</Relationships>',
    }
    for i in range(SHEETS):
        pr = f'<sheetPr><tabColor rgb="{COLORED[i]}"/></sheetPr>' if i in COLORED else ''
        files[f'xl/worksheets/sheet{i + 1}.xml'] = f'<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{pr}<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>S{i + 1}</t></is></c></row></sheetData></worksheet>'
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, 'w', zipfile.ZIP_DEFLATED) as z:
        for name, body in files.items(): z.writestr(name, body)
    return buf.getvalue()

def check(browser, base):
    page = browser.new_page(viewport={'width': 1280, 'height': 800})
    try:
        page.goto(f'{base}/demo/host-api/csp.html?f=xlsx&mode=full&file=/fixtures/tmp-765/many-sheets.xlsx')
        ready(page)
        tabs = page.locator('[data-testid="sheet-tabs"]')
        tabs.wait_for(state='visible', timeout=5000)
        assert page.locator('.sheets [data-testid^="sheet-tab-"]').count() == SHEETS, 'expected 30 tabs'
        active = page.locator('[data-testid="sheet-tabs"] [aria-current="true"]')
        assert active.inner_text() == 'Sheet 25', f'active tab is {active.inner_text()}'
        strip = page.locator('.sheets')
        page.wait_for_timeout(500)
        inside = tabs.evaluate("s => { const a = s.querySelector('[aria-current=true]').getBoundingClientRect(), r = s.getBoundingClientRect(); return a.left >= r.left - 1 && a.right <= r.right + 1; }")
        assert inside, 'active tab is not scrolled into view'
        assert strip.evaluate('s => s.scrollLeft') > 0, 'strip did not scroll'
        buttons = page.locator('.shbar .sn')
        assert buttons.count() == 2 and buttons.nth(0).is_visible() and buttons.nth(1).is_visible(), 'overflow buttons missing'
        before = strip.evaluate('s => s.scrollLeft')
        buttons.nth(0).click()
        page.wait_for_timeout(600)
        assert strip.evaluate('s => s.scrollLeft') < before, 'left button did not scroll the strip'
        tab_after = lambda i: page.locator(f'.sheets [data-testid="sheet-tab-{i}"]').evaluate('e => getComputedStyle(e, "::after").backgroundColor')
        for index, rgb in COLORED.items():
            want = tuple(int(rgb[2 + k:4 + k], 16) for k in (0, 2, 4))
            got = tab_after(index)
            assert got == 'rgb(%d, %d, %d)' % want, f'tab {index} colour {got}, want {want}'
        assert tab_after(1) == 'rgba(0, 0, 0, 0)', 'uncoloured tab got a colour'
        assert '25 of 30' in page.locator('[data-testid="status-position"]').inner_text(), 'sheet count missing from status bar'
        print('  PASS: 30-sheet strip scrolls, overflows and colours tabs')
    finally:
        page.close()

with server() as base:
    out = SITE / 'fixtures/tmp-765'
    out.mkdir(parents=True, exist_ok=True)
    (out / 'many-sheets.xlsx').write_bytes(workbook())
    with sync_playwright() as p:
        browser = p.chromium.launch(**({'executable_path': CHROME} if CHROME else {}), args=['--no-sandbox'])
        try: check(browser, base)
        finally: browser.close()
