#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Catches lost download names and the missing Blob host save contract (#756)."""
import base64
import io
import zipfile
import functools
import http.server
import os
from pathlib import Path
import sys
import threading
from playwright.sync_api import sync_playwright
from common import assemble, bind, port_arg, SITE, CHROME


def run():
    assemble()
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(SITE))
    with bind(handler, port_arg()) as server:
        port = server.server_port
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with sync_playwright() as p:
                chrome = os.environ.get('HOST_API_CHROME', CHROME)
                browser = p.chromium.launch(executable_path=chrome if Path(chrome).exists() else None)
                page = browser.new_page(viewport={'width': 1280, 'height': 800})
                page.goto(f'http://127.0.0.1:{port}/demo/host-api/save-as.html')
                page.wait_for_function("document.querySelector('#status').textContent === 'Opened report.docx'")
                with page.expect_download() as download:
                    page.click("#download")
                assert download.value.suggested_filename == 'report.docx'
                with page.expect_download() as shell_download:
                    page.locator('#viewer').get_by_role('button', name='Save', exact=True).click()
                assert shell_download.value.suggested_filename == 'report.docx'
                with page.expect_download() as renamed:
                    page.evaluate("document.querySelector('#viewer').download('copy.docx')")
                assert renamed.value.suggested_filename == 'copy.docx'
                print('PASS: built-in Save/download preserves report.docx; explicit override preserved', flush=True)
                result = page.evaluate("""async () => {
                    const el = document.querySelector('#viewer');
                    const saved = await el.saveAs();
                    const expected = new Uint8Array(await (await fetch('../samples/paged-overflow.docx')).arrayBuffer());
                    const actual = new Uint8Array(await saved.blob.arrayBuffer());
                    return { name: saved.name, type: saved.type, blobType: saved.blob.type,
                        exact: actual.length === expected.length && actual.every((b, i) => b === expected[i]) };
                }""")
                mime = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document'
                assert result == {'name': 'report.docx', 'type': mime, 'blobType': mime, 'exact': True}, result
                print('PASS: saveAs returns named, typed, byte-identical Blob', flush=True)
                page.click('#blob')
                page.wait_for_function("document.querySelector('#status').textContent.includes('bytes')")
                shots = os.environ.get('NITRO_PR_SHOTS')
                if shots:
                    Path(shots).mkdir(parents=True, exist_ok=True)
                    for width, height in [(1280, 800), (1440, 900)]:
                        page.set_viewport_size({'width': width, 'height': height})
                        page.screenshot(path=str(Path(shots) / f'save-as-{width}x{height}.png'))
                for setup, expected_code in [
                    ("el.readonly = true", 'read_only'),
                    ("el = document.createElement('nitro-docx'); el.readonly = false", 'no_document'),
                ]:
                    error = page.evaluate("""async ({setup}) => {
                        let el = document.querySelector('#viewer');
                        eval(setup);
                        try { await el.saveAs(); return null; }
                        catch (e) { return { name: e.name, code: e.code }; }
                    }""", {'setup': setup})
                    assert error == {'name': 'NitroError', 'code': expected_code}, error
                print('PASS: readonly/unopened saves reject with NitroError codes', flush=True)
                for fmt, mime in [
                    ('xlsx', 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet'),
                    ('pptx', 'application/vnd.openxmlformats-officedocument.presentationml.presentation'),
                ]:
                    result = page.evaluate("""async (fmt) => {
                        const loader = await import('../nitro-xml/loader/index.js');
                        loader[fmt === 'xlsx' ? 'defineNitroXlsx' : 'defineNitroPptx']();
                        const old = document.querySelector('#viewer');
                        const el = document.createElement('nitro-' + fmt);
                        el.id = 'viewer'; el.readonly = false; old.replaceWith(el);
                        const source = await (await fetch('../samples/sample.' + fmt)).arrayBuffer();
                        const expected = new Uint8Array(source.slice(0));
                        await el.loadBuffer(source, 'report.' + fmt);
                        await el.document.whenEditReady();
                        const saved = await el.saveAs();
                        const bytes = new Uint8Array(await saved.blob.arrayBuffer());
                        return { name: saved.name, type: saved.type,
                            exact: bytes.length === expected.length && bytes.every((b,i) => b === expected[i]) };
                    }""", fmt)
                    assert result == {'name': 'report.' + fmt, 'type': mime, 'exact': True}, result
                    if fmt == 'xlsx':
                        # The grid root is rebuilt and fitted on a later frame after the edit-ready
                        # promise resolves, so poll until it has a real box instead of reading it once.
                        page.wait_for_function(
                            "() => { const r = document.querySelector('#viewer')._r?.querySelector('.xg-root')?.getBoundingClientRect(); return !!r && r.width > 200 && r.height > 100; }",
                            timeout=15000)
                        # Every painted frame rebuilds the grid DOM, so a click can land on a node that is
                        # being replaced. Click until the editor input has focus, then type.
                        focus_js = "() => { const el = document.querySelector('#viewer'); return document.activeElement === el && !!el.shadowRoot.activeElement?.matches('.nxp'); }"
                        for _ in range(5):
                            point = page.evaluate("""() => {
                                const r = document.querySelector('#viewer').shadowRoot.querySelector('.xg-root')?.getBoundingClientRect();
                                return r && r.width > 0 && r.height > 0 ? {x: r.x, y: r.y} : null;
                            }""")
                            if not point:
                                page.wait_for_timeout(200)
                                continue
                            page.mouse.click(point['x'] + 129, point['y'] + 50)
                            try:
                                page.wait_for_function(focus_js, timeout=2000)
                                break
                            except Exception:
                                pass
                        assert page.evaluate(focus_js), 'click never focused the cell editor input'
                        page.keyboard.type('SaveAsPending756')
                        page.wait_for_timeout(500)
                        def saved_xml():
                            encoded = page.evaluate("""async () => {
                                const saved = await document.querySelector('#viewer').saveAs();
                                const bytes = new Uint8Array(await saved.blob.arrayBuffer());
                                return btoa(Array.from(bytes, b => String.fromCharCode(b)).join(''));
                            }""")
                            with zipfile.ZipFile(io.BytesIO(base64.b64decode(encoded))) as archive:
                                return b''.join(archive.read(n) for n in archive.namelist() if n.endswith('.xml'))
                        pending = b'SaveAsPending756' in saved_xml()
                        # Catches: save() and saveAs() dropping a cell that is still being typed (#572), or closing
                        # its editor under the user.
                        assert pending, 'half-typed cell missing from the saveAs Blob'
                        page.keyboard.type('More')
                        assert b'SaveAsPending756More' in saved_xml(), 'saving closed the cell editor'
                        page.keyboard.type('!')
                        page.keyboard.press('Enter')
                        # Observable commit signal: the document turns dirty (nitro-change) once the edit lands.
                        page.wait_for_function("document.querySelector('#viewer').dirty === true", timeout=10000)
                        assert b'SaveAsPending756More!' in saved_xml(), 'Committed edit missing from saveAs Blob'
                print('PASS: XLSX/PPTX Blob metadata and committed cell edit', flush=True)
                browser.close()
        finally:
            server.shutdown()
            thread.join()


if __name__ == '__main__':
    run()
