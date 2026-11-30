# SPDX-License-Identifier: MIT
"""Excel Insert tab + Insert Chart (#606): real ribbon clicks and pointer drags.

Covers each chart type, one-undo-step, move and resize, source-cell edit, and a save
round-trip checked as OOXML (chart/drawing parts, cache = cells) and reopened in LibreOffice.
Any failed check exits nonzero. Optional env: XLSX_CHART_SHOTS=<dir> writes 1280x800 and
1440x900 screenshots there.
"""
import io
import os
import re
import subprocess
import sys
import tempfile
import zipfile
sys.dont_write_bytecode = True
from pathlib import Path
from playwright.sync_api import sync_playwright
from common import CHROME, server, ready

TABLE = [['Region', 'Q1', 'Q2', 'Q3'], ['North', 5, 7, 6], ['South', 9, 4, 8], ['East', 3, 6, 5], ['West', 8, 2, 9], ['Total', 25, 19, 28]]
RANGE = 'A1:D6'
TYPES = {'column': ('Column', '<c:barDir val="col"/>'), 'bar': ('Bar', '<c:barDir val="bar"/>'), 'line': ('Line', '<c:lineChart>'), 'pie': ('Pie', '<c:pieChart>')}


def expect(actual, expected, message):
    assert actual == expected, f'{message}: expected {expected!r}, got {actual!r}'


def open_page(browser, base, size=(1400, 900)):
    page = browser.new_page(viewport={'width': size[0], 'height': size[1]})
    page.goto(f'{base}/demo/host-api/csp.html?f=xlsx&mode=full')
    ready(page)
    # The grid ships unstyled (host adds the stylesheet); use the demo copy so pointer geometry is real.
    page.evaluate('''async () => { const { GRID_CSS } = await import('/demo/xlsx-grid-css.js'); const s = document.createElement('style'); s.textContent = GRID_CSS; viewer.shadowRoot.appendChild(s); }''')
    rows = [[str(v) for v in row] for row in TABLE]
    import json
    page.evaluate('spec => viewer.document.applyEdit(spec)', json.dumps({'command': 'setCellBlock', 'sheet': 0, 'row': 0, 'col': 0, 'rows': rows}))
    page.evaluate('r => viewer.shellAction("select", r)', RANGE)
    page.wait_for_timeout(300)
    return page


def charts(page):
    return page.locator('#viewer .xg-chart')


def insert(page, kind):
    label = TYPES[kind][0]
    page.locator('.ox [data-testid="ribbon-tab-insert"]').click()
    page.locator('.ox .rbn [data-testid="ribbon-command-insert-chart"]').click()
    page.locator('.ox .dm').get_by_role('menuitem', name=label, exact=True).click()
    page.wait_for_timeout(400)


def save_bytes(page):
    page.evaluate('async () => { window.saved = Array.from(await viewer.save()); }')
    return bytes(page.evaluate('window.saved'))


def check_each_type_and_undo(browser, base):
    # Catches: a gallery entry that is dead, wrong chart type, or an insert that is not one undo step.
    page = open_page(browser, base)
    try:
        tabs = page.locator('.ox .tabs [role="tab"]').all_inner_texts()
        expect([t for t in tabs if t in ('Home', 'Insert', 'View')], ['Home', 'Insert', 'View'], 'tab order')
        expect(charts(page).count(), 0, 'charts before insert')
        for kind, (_, marker) in TYPES.items():
            insert(page, kind)
            expect(charts(page).count(), 1, f'{kind}: chart objects after insert')
            assert page.locator('#viewer .xg-chart svg').count() == 1, f'{kind}: chart did not paint an svg'
            assert 'A1:D6' in page.locator('#viewer .xg-chart').first.inner_text(), f'{kind}: title is not the range'
            data = save_bytes(page)
            z = zipfile.ZipFile(io.BytesIO(data))
            chart_xml = z.read('xl/charts/chart1.xml').decode()
            assert marker in chart_xml, f'{kind}: saved chart lacks {marker}'
            assert '<c:legend>' in chart_xml, f'{kind}: no legend'
            page.locator('.ox [data-testid="ribbon-command-edit.undo"], .ox [aria-label^="Undo"]').first.click()
            page.wait_for_timeout(300)
            expect(charts(page).count(), 0, f'{kind}: charts after one undo')
        print('PASS each type inserts one chart, titled from the range with a legend; one undo removes it', flush=True)
    finally:
        page.close()


def check_move_resize_edit_save(browser, base, shots):
    # Catches: chart that cannot be dragged or resized, ignores source edits, or whose saved parts
    # disagree with the cells (stale cache), or that fails to reopen.
    page = open_page(browser, base)
    try:
        insert(page, 'column')
        box = charts(page).first.bounding_box()
        assert box and box['width'] > 100, f'chart box {box}'
        page.mouse.move(box['x'] + box['width'] / 2, box['y'] + box['height'] / 2)
        page.mouse.down()
        page.mouse.move(box['x'] + box['width'] / 2 + 80, box['y'] + box['height'] / 2 + 60, steps=6)
        page.mouse.up()
        page.wait_for_timeout(400)
        moved = charts(page).first.bounding_box()
        assert abs(moved['x'] - box['x'] - 80) <= 4 and abs(moved['y'] - box['y'] - 60) <= 4, f'move {box} -> {moved}'
        corner = (moved['x'] + moved['width'] - 4, moved['y'] + moved['height'] - 4)
        page.mouse.move(*corner)
        page.mouse.down()
        page.mouse.move(corner[0] + 50, corner[1] + 30, steps=6)
        page.mouse.up()
        page.wait_for_timeout(400)
        resized = charts(page).first.bounding_box()
        assert abs(resized['width'] - moved['width'] - 50) <= 4 and abs(resized['height'] - moved['height'] - 30) <= 4, f'resize {moved} -> {resized}'
        # One undo puts the resize back, a second the move.
        undo = page.locator('.ox [data-testid="ribbon-command-edit.undo"], .ox [aria-label^="Undo"]').first
        undo.click(); page.wait_for_timeout(300)
        back = charts(page).first.bounding_box()
        assert abs(back['width'] - moved['width']) <= 2, f'undo resize {back} vs {moved}'
        page.locator('.ox [data-testid="ribbon-command-edit.redo"], .ox [aria-label^="Redo"]').first.click(); page.wait_for_timeout(300)

        # Edit a source cell: the chart repaints with the new value after commit.
        before = charts(page).first.inner_html()
        page.evaluate('spec => viewer.document.applyEdit(spec)', '{"command":"setCellInput","sheet":0,"row":1,"col":1,"text":"99"}')
        page.wait_for_timeout(500)
        assert charts(page).first.inner_html() != before, 'chart did not repaint after a source cell edit'

        data = save_bytes(page)
        z = zipfile.ZipFile(io.BytesIO(data))
        names = z.namelist()
        for part in ('xl/charts/chart1.xml', 'xl/drawings/drawing1.xml', 'xl/drawings/_rels/drawing1.xml.rels'):
            assert part in names, f'{part} missing from saved file: {names}'
        ct = z.read('[Content_Types].xml').decode()
        assert '/xl/charts/chart1.xml' in ct and 'drawingml.chart+xml' in ct, 'chart content type'
        assert '/xl/drawings/drawing1.xml' in ct, 'drawing content type'
        chart_xml = z.read('xl/charts/chart1.xml').decode()
        assert '<c:v>99</c:v>' in chart_xml, 'saved cache does not match the edited cell'
        assert re.search(r'<c:f>[^<]*\$B\$2:\$B\$6</c:f>', chart_xml), 'series formula is not the range'
        sheet_rels = [n for n in names if n.startswith('xl/worksheets/_rels/')]
        assert any('drawing' in z.read(n).decode() for n in sheet_rels), 'sheet has no drawing relationship'
        assert '<drawing ' in z.read('xl/worksheets/sheet1.xml').decode(), 'sheet has no <drawing> element'

        # Reopen in Nitro: the saved chart paints again.
        page2 = browser.new_page(viewport={'width': 1400, 'height': 900})
        try:
            with tempfile.TemporaryDirectory() as tmp:
                out = Path(tmp) / 'chart.xlsx'
                out.write_bytes(data)
                page2.goto(f'{base}/demo/host-api/csp.html?f=xlsx&mode=full')
                ready(page2)
                page2.evaluate('async b => { await viewer.loadBuffer(new Uint8Array(b).buffer, "chart.xlsx"); }', list(data))
                page2.wait_for_timeout(800)
                assert charts(page2).count() == 1, 'reopened file did not paint the chart'
                assert page2.locator('#viewer .xg-chart svg').count() == 1, 'reopened chart has no svg'
                # LibreOffice opens it without error and renders a page.
                soffice = next((p for p in ('/usr/bin/soffice', '/usr/bin/libreoffice') if os.path.exists(p)), None)
                assert soffice, 'LibreOffice is required for the validation check'
                res = subprocess.run([soffice, '--headless', '--convert-to', 'pdf', '--outdir', tmp, str(out)], capture_output=True, text=True, timeout=180)
                assert res.returncode == 0 and (Path(tmp) / 'chart.pdf').stat().st_size > 1000, f'LibreOffice failed: {res.stdout} {res.stderr}'
        finally:
            page2.close()
        print('PASS move, resize, undo, source edit, save round-trip, reopen + LibreOffice', flush=True)
    finally:
        page.close()


def shots(browser, base, out):
    for size in ((1280, 800), (1440, 900)):
        page = open_page(browser, base, size)
        try:
            page.locator('.ox [data-testid="ribbon-tab-insert"]').click()
            page.locator('.ox .rbn [data-testid="ribbon-command-insert-chart"]').click()
            page.wait_for_timeout(200)
            page.screenshot(path=str(Path(out) / f'insert-gallery-{size[0]}x{size[1]}.png'))
            page.locator('.ox .dm').get_by_role('menuitem', name='Column', exact=True).click()
            page.wait_for_timeout(500)
            page.screenshot(path=str(Path(out) / f'chart-inserted-{size[0]}x{size[1]}.png'))
        finally:
            page.close()


def main():
    failures = []
    out = os.environ.get('XLSX_CHART_SHOTS')
    with server() as base, sync_playwright() as p:
        browser = p.chromium.launch(executable_path=CHROME, args=['--no-sandbox', '--disable-dev-shm-usage'])
        try:
            for check in (check_each_type_and_undo, lambda b, u: check_move_resize_edit_save(b, u, out)):
                try:
                    check(browser, base)
                except Exception as e:
                    failures.append(str(e))
                    print(f'FAIL {e}', flush=True)
            if out and not failures:
                Path(out).mkdir(parents=True, exist_ok=True)
                shots(browser, base, out)
        finally:
            browser.close()
    print(f'failures: {len(failures)}', flush=True)
    return bool(failures)


if __name__ == '__main__':
    sys.exit(main())
