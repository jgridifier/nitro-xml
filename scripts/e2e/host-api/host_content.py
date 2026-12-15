#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# Catches: getContent()/getRange() reading stale opened bytes instead of unsaved edits, changing
# selection/scroll/focus/dirty state, resolving empty on bad input, or materialising a whole big sheet (#630).
"""Host data-read browser checks, one block per format. Assemble _site first (host_api_e2e.sh does)."""
import json
import os
import shutil
import sys
import time
from playwright.sync_api import sync_playwright
import common

BIG = common.ROOT / 'fixtures/generated/xlsx/cells_100k_c.xlsx'
# Cold getRange of a 50,000-cell window on the 100k-cell fixture must stay interactive.
BIG_RANGE_BUDGET_MS = 1500


def expect(actual, expected, message):
    assert actual == expected, f'{message}: expected {actual!r} == {expected!r}'


def chrome():
    env = os.environ.get('HOST_API_CHROME')
    if env:
        return env
    return common.CHROME if os.path.exists(common.CHROME) else None


def wait(page, fn, timeout=60):
    """Poll a JS arrow function with evaluate(); wait_for_function evals a string, which the page CSP forbids."""
    end = time.time() + timeout
    while time.time() < end:
        if page.evaluate(fn):
            return
        time.sleep(0.1)
    raise AssertionError(f'timed out waiting for {fn}')


def open_page(browser, base, fmt, src=None):
    page = browser.new_page(viewport={'width': 1400, 'height': 900})
    page.on('console', lambda m: print('  [console]', m.text, flush=True) if m.type in ('error', 'warning') else None)
    page.on('pageerror', lambda e: print('  [pageerror]', e, flush=True))
    page.add_init_script("window.__errors = []; window.addEventListener('error', e => window.__errors.push(e.message))")
    q = f'f={fmt}' + (f'&src={src}' if src else '')
    page.goto(f'{base}/demo/host-api/host-content.html?{q}')
    wait(page, '() => window.ready === true')
    page.locator('#viewer .nxp').wait_for(state='attached')
    page.wait_for_timeout(400)
    return page


def state(page):
    """Everything a read-only call must leave alone."""
    return page.evaluate("""async () => {
        const el = window.viewer;
        return {
            selection: await el.getSelection(), position: el.getPosition(), dirty: el.dirty,
            events: window.hostChanges.length,
            focus: document.activeElement === el && !!el.shadowRoot.activeElement,
        };
    }""")


def rejects(page, method, *args):
    r = page.evaluate("""async ([method, args]) => {
        try { await window.viewer[method](...args); return { resolved: true }; }
        catch (e) { return { name: e.name, code: e.code, message: e.message }; }
    }""", [method, list(args)])
    assert not r.get('resolved'), f'{method}{args} resolved instead of rejecting'
    expect(r['name'], 'NitroError', f'{method}{args} error name')
    return r['code']


def check_read_only(page, fmt, method, *args):
    """Call getContent()/getRange() three times; the state must be identical after."""
    before = state(page)
    for _ in range(3):
        page.evaluate('([m, a]) => window.viewer[m](...a)', [method, list(args)])
    page.wait_for_timeout(300)
    expect(state(page), before, f'{fmt}: getContent/getRange changed selection, scroll, focus or dirty')


def docx(browser, base):
    page = open_page(browser, base, 'docx')
    c = page.evaluate('window.viewer.getContent()')
    expect((c['schema'], c['format']), (1, 'docx'), 'docx envelope')
    assert c['blocks'] and c['outline'], 'docx blocks and outline must not be empty'
    first = next(b for b in c['blocks'] if b['type'] == 'paragraph')
    # Ids are the ones getSelection()/the DOM use.
    assert page.locator(f'#viewer [data-bid="{first["id"]}"]').count() >= 1, f'block id {first["id"]} not in the viewer DOM'
    check_read_only(page, 'docx', 'getContent')
    expect(rejects(page, 'getRange', 'A1'), 'unsupported', 'docx getRange')
    expect(rejects(page, 'getContent', {'limit': -1}), 'bad_argument', 'docx bad paging')
    # Edit, then read: the unsaved text shows up and nothing else moves. (A headless applyEdit does
    # not raise nitro-change, so dirty stays false; what matters is that reads leave it alone.)
    page.evaluate("""window.viewer.document.applyEdit(JSON.stringify({ command: 'insertText', blockIndex: 0, offset: 0, text: 'HOSTEDIT ' }))""")
    edited = page.evaluate('window.viewer.getContent()')
    assert edited['blocks'][0]['text'].startswith('HOSTEDIT '), edited['blocks'][0]
    check_read_only(page, 'docx', 'getContent')
    expect(page.evaluate('window.hostChanges'), [], 'reads emitted nitro-change')
    expect(page.evaluate('window.__errors'), [], 'page errors')
    print('  PASS docx: schema 1 blocks/outline with viewer ids; read-only; NitroError codes; edit-then-read', flush=True)
    page.close()


PNG_1X1 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=='


def picture_in_content(page):
    """#1220: a picture inserted in the session is listed by getContent() (kind, frame, z-order top), and follows undo/redo."""
    shapes = lambda: page.evaluate('window.viewer.getContent()')['slides'][0]['shapes']
    before = shapes()
    page.evaluate(
        """data => window.viewer.document.applyEdit(JSON.stringify({ command: 'insert.picture', data, x: 300, y: 200 }))""",
        PNG_1X1,
    )
    listed = shapes()
    expect(len(listed), len(before) + 1, 'inserted picture missing from getContent().slides[0].shapes')
    pic = listed[-1]
    expect(pic['type'], 'picture', 'inserted picture kind')
    assert '-pic-' in pic['id'] and pic['name'], pic
    expect(pic['text'], '', 'inserted picture text')
    frame = pic['frame']
    assert frame['width'] > 0 and frame['height'] > 0, frame
    assert abs(frame['x'] + frame['width'] / 2 - 300) < 1 and abs(frame['y'] + frame['height'] / 2 - 200) < 1, frame
    expect(page.evaluate('window.viewer.getSelection()')['shapeId'], pic['id'], 'getContent id differs from the selected picture')
    page.evaluate("window.viewer.shellAction('cmd', 'edit.undo')")
    expect(shapes(), before, 'undo left the inserted picture in getContent')
    page.evaluate("window.viewer.shellAction('cmd', 'edit.redo')")
    expect(shapes(), listed, 'redo did not restore the inserted picture in getContent')


def pptx(browser, base):
    page = open_page(browser, base, 'pptx')
    c = page.evaluate('window.viewer.getContent()')
    expect((c['schema'], c['format']), (1, 'pptx'), 'pptx envelope')
    assert c['slides'] and c['slides'][0]['shapes'], 'pptx slides and shapes must not be empty'
    shape = c['slides'][0]['shapes'][0]
    check_read_only(page, 'pptx', 'getContent')
    expect(rejects(page, 'getRange', 'A1'), 'unsupported', 'pptx getRange')
    page.evaluate("""window.viewer.document.applyEdit(JSON.stringify({ command: 'setShapeText', slideIndex: 0, elementIndex: 0, text: 'HOSTEDIT shape' }))""")
    edited = page.evaluate('window.viewer.getContent()')
    texts = [s['text'] for s in edited['slides'][0]['shapes']]
    assert any('HOSTEDIT shape' in t for t in texts), (shape, texts)
    check_read_only(page, 'pptx', 'getContent')
    picture_in_content(page)
    expect(page.evaluate('window.__errors'), [], 'page errors')
    print('  PASS pptx: schema 1 slides/shapes; read-only; unsupported getRange; edit-then-read; inserted picture listed, gone on undo, back on redo', flush=True)
    page.close()


def xlsx(browser, base):
    page = open_page(browser, base, 'xlsx')
    c = page.evaluate('window.viewer.getContent()')
    expect((c['schema'], c['format']), (1, 'xlsx'), 'xlsx envelope')
    sheet = c['sheets'][0]['name']
    r = page.evaluate(f"window.viewer.getRange('{sheet}!A1:C3', {{ formulas: true, formats: true }})")
    expect((r['sheet'], r['range'], r['truncated']), (sheet, 'A1:C3', False), 'xlsx range envelope')
    expect((len(r['values']), len(r['formulas']), len(r['formats'])), (3, 3, 3), 'xlsx value/formula/format rows')
    check_read_only(page, 'xlsx', 'getRange', f'{sheet}!A1:C3', {'formulas': True})
    expect(rejects(page, 'getRange', 'Nope!A1'), 'bad_range', 'unknown sheet')
    expect(rejects(page, 'getRange', '  '), 'bad_range', 'empty address')
    expect(rejects(page, 'getRange', 'not a range'), 'bad_range', 'malformed range')
    # A real click and keystrokes make the document dirty with a selection; reads must keep all of it.
    box = page.evaluate("""() => {
        const r = window.viewer.shadowRoot.querySelector('.xg-root').getBoundingClientRect();
        return { x: r.x, y: r.y };
    }""")
    page.mouse.click(box['x'] + 33 + 64 + 32, box['y'] + 20 + 20 + 10)  # B2
    page.keyboard.type('HOSTEDIT')
    page.keyboard.press('Enter')
    wait(page, '() => window.viewer.dirty === true', 5)
    edited = page.evaluate(f"window.viewer.getRange('{sheet}!B2:B2')")
    expect(edited['values'], [['HOSTEDIT']], 'xlsx edit-then-read')
    expect(page.evaluate('window.hostChanges'), [{'dirty': True}], 'one dirty event from the edit')
    assert page.evaluate('window.viewer.getSelection()')['range'], 'edit left a selection to preserve'
    check_read_only(page, 'xlsx', 'getRange', f'{sheet}!A1:C3', {'formulas': True})
    check_read_only(page, 'xlsx', 'getContent')
    expect(page.evaluate('window.hostChanges'), [{'dirty': True}], 'reads emitted nitro-change')
    expect(page.evaluate('window.__errors'), [], 'page errors')
    print('  PASS xlsx: schema 1 range with formulas/formats; read-only; NitroError codes; edit-then-read', flush=True)
    page.close()


def big_xlsx(browser, base):
    dest = common.SITE / 'fixtures/generated/xlsx'
    dest.mkdir(parents=True, exist_ok=True)
    shutil.copy(BIG, dest / BIG.name)
    page = open_page(browser, base, 'xlsx', src=f'/fixtures/generated/xlsx/{BIG.name}')
    # A window far from the first view: the engine must read only these cells, not the sheet.
    t0 = time.perf_counter()
    r = page.evaluate("window.viewer.getRange('Sheet1!A5990:F5999', { formulas: true, formats: true })")
    small_ms = (time.perf_counter() - t0) * 1000
    expect((r['rows'], r['cols'], r['truncated']), (10, 6, False), 'far window shape')
    assert any(v is not None for row in r['values'] for v in row), 'far window is empty'
    t0 = time.perf_counter()
    big = page.evaluate("window.viewer.getRange('Sheet1!A1:T6000')")
    big_ms = (time.perf_counter() - t0) * 1000
    expect(big['truncated'], True, 'a 50,000-cell cap must truncate')
    assert big['rows'] * big['cols'] <= 50000, big['rows'] * big['cols']
    assert big.get('nextRange'), 'truncated read needs nextRange'
    print(f'  big xlsx ({BIG.name}): getRange 60 cells at the sheet end {small_ms:.0f} ms; 50,000-cell chunk {big_ms:.0f} ms', flush=True)
    assert big_ms < BIG_RANGE_BUDGET_MS, f'50,000-cell getRange took {big_ms:.0f} ms'
    page.close()


def main():
    with common.server() as base, sync_playwright() as p:
        browser = p.chromium.launch(executable_path=chrome())
        for run in (docx, pptx, xlsx, big_xlsx):
            run(browser, base)
        browser.close()
    print('host_content: PASS')


if __name__ == '__main__':
    sys.exit(main())
