#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Insert / edit / remove links in Word (#558): real clicks and keys, save round-trip in the zip.

Needs `_site` assembled (common.server does it) and the WASM package built. Run with pw-venv
Python; HOST_API_CHROME overrides the browser. Any failed expectation exits nonzero.
"""
import io
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

sys.dont_write_bytecode = True
from playwright.sync_api import sync_playwright
from common import CHROME, server, ready

CHROME = os.environ.get('HOST_API_CHROME') or CHROME
FILE = '/demo/samples/notes.docx'
SHOTS = os.environ.get('LINK_SHOTS')


def expect(actual, expected, message):
    assert actual == expected, f'{message}: expected {expected!r}, got {actual!r}'


def open_doc(browser, base, size=(1280, 800)):
    page = browser.new_page(viewport={'width': size[0], 'height': size[1]})
    page.context.grant_permissions(['clipboard-read', 'clipboard-write'])
    errors = []
    page.on('pageerror', lambda e: errors.append(str(e)))
    page.add_init_script("window.hostLinks = []; document.addEventListener('nitro-hyperlink', e => window.hostLinks.push(e.detail), true);")
    page.goto(f'{base}/demo/host-api/csp.html?f=docx&mode=full&file={FILE}')
    ready(page)
    page.evaluate("document.querySelector('#viewer').document.whenEditReady()")
    page.wait_for_timeout(300)
    return page, errors


def block_run(page, bid, run=0):
    target = page.locator(f'#viewer [data-bid="{bid}"] [data-run="{run}"]').first
    target.wait_for(state='visible', timeout=5000)
    return target


def run_box(page, bid, run=0):
    # One page turn: every painted frame rebuilds the DOM, so a two-step locator lookup can race.
    for _ in range(20):
        box = page.evaluate("""([b, r]) => {
            const s = document.querySelector('#viewer').shadowRoot.querySelector(`[data-bid="${b}"] [data-run="${r}"]`);
            const x = s && s.isConnected ? s.getBoundingClientRect() : null;
            return x && x.width > 0 ? {x: x.x, y: x.y, width: x.width, height: x.height} : null;
        }""", [bid, run])
        if box:
            return box
        page.wait_for_timeout(150)
    raise AssertionError(f'{bid} run {run} not painted')


def select_word(page, bid, run=0, dx=3):
    box = run_box(page, bid, run)
    page.mouse.dblclick(box['x'] + dx, box['y'] + box['height'] / 2)
    page.wait_for_timeout(300)


def dlg(page):
    return page.locator('[data-testid="link-dialog"]')


def link_at(page, bid, run):
    return page.evaluate("([b, r]) => document.querySelector('#viewer').shellAction('hyperlink-block', b + ',' + r)", [bid, run])['p']


def saved_bytes(page):
    page.evaluate("window.saved = null; document.querySelector('#save').click()")
    page.wait_for_function('() => window.saved && window.saved.length > 0', timeout=15000)
    return bytes(page.evaluate('window.saved'))


def saved_zip(page):
    return zipfile.ZipFile(io.BytesIO(saved_bytes(page)))


def check_libreoffice(data):
    """LibreOffice must open the saved file and carry both links into the PDF it prints."""
    soffice = shutil.which('soffice')
    if not soffice:
        print('  SKIP libreoffice round-trip: soffice not installed', flush=True)
        return
    with tempfile.TemporaryDirectory() as tmp:
        src = os.path.join(tmp, 'linked.docx')
        with open(src, 'wb') as f:
            f.write(data)
        run = subprocess.run(
            [soffice, f'-env:UserInstallation=file://{tmp}/profile', '--headless', '--convert-to', 'pdf', '--outdir', tmp, src],
            capture_output=True, text=True, timeout=180)
        pdf = os.path.join(tmp, 'linked.pdf')
        assert run.returncode == 0 and os.path.exists(pdf), f'LibreOffice could not convert the saved file: {run.stderr}'
        body = open(pdf, 'rb').read()
        assert b'/URI' in body and b'example.com/a' in body, 'LibreOffice PDF has no link annotation for the external link'
    print('  PASS libreoffice: saved file opens and the external link survives into the PDF', flush=True)


def check_word(browser, base):
    page, errors = open_doc(browser, base)
    block_run(page, 'p0').click()
    page.wait_for_timeout(200)

    # Insert > Links > Link opens the box; with no selection there is no text to link yet.
    page.locator('[data-testid="ribbon-tab-insert"]').click()
    page.locator('.rb[data-testid="ribbon-command-insert.link"]').click()
    dlg(page).wait_for(state='visible')
    expect(page.locator('[data-testid="link-text"]').input_value(), '', 'no selection -> empty text')
    page.locator('[data-testid="link-ok"]').click()
    page.wait_for_function("() => document.querySelector('#viewer').shadowRoot.querySelector('[data-testid=\"link-error\"]').textContent.length > 0")
    assert dlg(page).is_visible(), 'dialog must stay open on a rejected link'
    page.locator('[data-testid="link-cancel"]').click()
    expect(dlg(page).count(), 0, 'Cancel closes the box')

    # Ctrl+K on a double-clicked word prefills it; scripts are rejected, https is accepted.
    select_word(page, 'p0')
    page.keyboard.press('Control+k')
    dlg(page).wait_for(state='visible')
    expect(page.locator('[data-testid="link-text"]').input_value(), 'Quarterly', 'prefilled selected text')
    page.locator('[data-testid="link-address"]').fill('javascript:alert(1)')
    page.locator('[data-testid="link-ok"]').click()
    page.wait_for_function("() => document.querySelector('#viewer').shadowRoot.querySelector('[data-testid=\"link-error\"]').textContent.includes('http')")
    assert dlg(page).is_visible(), 'javascript: must be rejected'
    page.locator('[data-testid="link-address"]').fill('example.com/quarterly')
    if SHOTS:
        os.makedirs(SHOTS, exist_ok=True)
        page.screenshot(path=f'{SHOTS}/insert-link-dialog_{page.viewport_size["width"]}x{page.viewport_size["height"]}.png')
    page.locator('[data-testid="link-ok"]').click()
    dlg(page).wait_for(state='detached')
    page.wait_for_timeout(500)
    expect(link_at(page, 'p0', 0), {'target': 'https://example.com/quarterly', 'location': None}, 'inserted link (https:// added)')
    style = page.evaluate("""() => { const s = document.querySelector('#viewer').shadowRoot.querySelector('[data-bid="p0"] [data-run="0"]'); const c = getComputedStyle(s); return [c.color, c.textDecorationLine]; }""")
    assert 'underline' in style[1] and style[0] != 'rgb(0, 0, 0)', f'link must be blue and underlined: {style}'
    expect(page.evaluate('document.querySelector("#viewer").dirty'), True, 'insert marks the document dirty')

    # Hover card: address, Copy, Edit, Remove.
    block_run(page, 'p0', 0).hover()
    card = page.locator('[data-testid="link-card"]')
    card.wait_for(state='visible', timeout=3000)
    expect(page.locator('[data-testid="link-card-address"]').inner_text(), 'https://example.com/quarterly', 'hover card address')
    if SHOTS:
        page.screenshot(path=f'{SHOTS}/link-hover-card_{page.viewport_size["width"]}x{page.viewport_size["height"]}.png')
    page.locator('[data-testid="link-copy"]').click()
    page.wait_for_function("() => document.querySelector('#viewer').shadowRoot.querySelector('[data-testid=\"link-card\"]').textContent.includes('Copied')")
    expect(page.evaluate('navigator.clipboard.readText()'), 'https://example.com/quarterly', 'Copy puts the address on the clipboard')

    # Edit from the card, then Ctrl+K with the caret inside the link.
    page.locator('[data-testid="link-edit"]').click()
    dlg(page).wait_for(state='visible')
    expect(page.locator('[data-testid="link-address"]').input_value(), 'https://example.com/quarterly', 'edit prefills the address')
    page.locator('[data-testid="link-address"]').fill('mailto:team@example.com')
    page.locator('[data-testid="link-ok"]').click()
    dlg(page).wait_for(state='detached')
    page.wait_for_timeout(500)
    expect(link_at(page, 'p0', 0)['target'], 'mailto:team@example.com', 'edited link')
    page.mouse.move(5, 5)
    box = run_box(page, 'p0', 0)
    page.mouse.click(box['x'] + 4, box['y'] + box['height'] / 2)
    page.wait_for_timeout(300)
    page.keyboard.press('Control+k')
    dlg(page).wait_for(state='visible')
    expect(page.locator('[data-testid="link-address"]').input_value(), 'mailto:team@example.com', 'caret in link -> Ctrl+K edits it')
    page.keyboard.press('Escape')
    expect(dlg(page).count(), 0, 'Escape closes the box')

    # Ctrl+Click follows the link (host event); a plain click only places the caret.
    page.evaluate('window.hostLinks.length = 0')
    page.mouse.click(box['x'] + 4, box['y'] + box['height'] / 2)
    page.wait_for_timeout(300)
    expect(page.evaluate('window.hostLinks'), [], 'plain click must not follow the link')
    page.keyboard.down('Control')
    page.mouse.click(box['x'] + 4, box['y'] + box['height'] / 2)
    page.keyboard.up('Control')
    page.wait_for_function('() => window.hostLinks.length === 1', timeout=3000)
    expect(page.evaluate('window.hostLinks[0].href'), 'mailto:team@example.com', 'Ctrl+Click event href')

    # One undo step removes the edit; redo is not needed. Then link to a heading.
    page.keyboard.press('Control+z')
    page.wait_for_timeout(600)
    expect(link_at(page, 'p0', 0)['target'], 'https://example.com/quarterly', 'undo reverts the edit in one step')
    page.keyboard.press('Control+z')
    page.wait_for_timeout(600)
    expect(link_at(page, 'p0', 0), None, 'second undo removes the link entirely')

    select_word(page, 'p2', 0)
    page.keyboard.press('Control+k')
    dlg(page).wait_for(state='visible')
    heading = page.locator('[data-testid="link-heading"]')
    assert heading.locator('option').count() >= 2, 'heading list must offer the document headings'
    heading.select_option(index=1)
    page.locator('[data-testid="link-ok"]').click()
    try:
        dlg(page).wait_for(state='detached', timeout=5000)
    except Exception:
        raise AssertionError('heading link rejected: ' + page.locator('[data-testid="link-error"]').inner_text())
    page.wait_for_timeout(500)
    anchor = link_at(page, 'p2', 0)
    assert anchor and anchor['location'], f'heading link must carry a bookmark: {anchor}'

    # External link again, then Remove from the card.
    select_word(page, 'p0')
    page.keyboard.press('Control+k')
    dlg(page).wait_for(state='visible')
    page.locator('[data-testid="link-address"]').fill('https://example.com/a?b=1&c=2')
    page.locator('[data-testid="link-ok"]').click()
    dlg(page).wait_for(state='detached')
    page.wait_for_timeout(500)
    block_run(page, 'p0', 0).hover()
    page.locator('[data-testid="link-card"]').wait_for(state='visible', timeout=3000)

    # Save round trip: relationship is TargetMode=External, bookmark target exists, no tokens.
    data = saved_bytes(page)
    z = zipfile.ZipFile(io.BytesIO(data))
    if os.environ.get('LINK_KEEP'):
        with open(os.environ['LINK_KEEP'], 'wb') as f:
            f.write(data)
    check_libreoffice(data)
    doc = z.read('word/document.xml').decode()
    rels = z.read('word/_rels/document.xml.rels').decode()
    assert 'nitroLink' not in doc, 'unresolved link token in document.xml'
    rid = re.search(r'<w:hyperlink[^>]*r:id="(rId\d+)"', doc)
    assert rid, 'no external w:hyperlink saved'
    rel = re.search(r'<Relationship[^>]*Id="%s"[^>]*>' % rid.group(1), rels)
    assert rel and 'TargetMode="External"' in rel.group(0) and 'https://example.com/a?b=1&amp;c=2' in rel.group(0), rel and rel.group(0)
    anchor_name = re.search(r'<w:hyperlink[^>]*w:anchor="([^"]+)"', doc)
    assert anchor_name, 'no internal w:hyperlink saved'
    assert re.search(r'<w:bookmarkStart[^>]*w:name="%s"' % re.escape(anchor_name.group(1)), doc), 'anchor has no bookmark'
    assert 'w:styleId="Hyperlink"' in z.read('word/styles.xml').decode(), 'Hyperlink style missing'

    # Remove from the hover card; the saved file has no external link left from it.
    page.locator('[data-testid="link-card-remove"]').click()
    page.wait_for_timeout(600)
    expect(link_at(page, 'p0', 0), None, 'Remove link from the card')
    doc2 = saved_zip(page).read('word/document.xml').decode()
    assert doc2.count('<w:hyperlink') == 1, 'only the heading link should remain'
    expect(errors, [], 'page errors')
    print('  PASS docx: insert, validate, hover card (copy/edit/remove), Ctrl+K edit, Ctrl+Click, undo, heading link, save round-trip', flush=True)
    page.close()


def main():
    with server() as base, sync_playwright() as p:
        browser = p.chromium.launch(executable_path=CHROME)
        try:
            check_word(browser, base)
            if SHOTS:
                for size in ((1280, 800), (1440, 900)):
                    page, _ = open_doc(browser, base, size)
                    select_word(page, 'p0')
                    page.keyboard.press('Control+k')
                    dlg(page).wait_for(state='visible')
                    page.locator('[data-testid="link-address"]').fill('https://example.com/quarterly')
                    page.screenshot(path=f'{SHOTS}/insert-link-dialog_{size[0]}x{size[1]}.png')
                    page.locator('[data-testid="link-ok"]').click()
                    dlg(page).wait_for(state='detached')
                    page.wait_for_timeout(400)
                    block_run(page, 'p0', 0).hover()
                    page.locator('[data-testid="link-card"]').wait_for(state='visible', timeout=3000)
                    page.screenshot(path=f'{SHOTS}/link-hover-card_{size[0]}x{size[1]}.png')
                    page.close()
        finally:
            browser.close()


if __name__ == '__main__':
    main()
