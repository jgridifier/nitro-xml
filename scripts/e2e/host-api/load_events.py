# SPDX-License-Identifier: MIT
# Catches: hosts cannot show load progress, know when a big file is viewable, cancel an open, or tell
# password-protected / corrupt / over-limit files apart (#614).
"""Run after assembling _site. Uses the L-tier workbook (fixtures/generated/xlsx/cells_1m.xlsx, generated on demand)."""
import functools
import http.server
import os
import pathlib
import subprocess
import sys
import threading
from playwright.sync_api import sync_playwright

ROOT = pathlib.Path(__file__).resolve().parents[3]
OUT = ROOT / '_site/demo/host-api/out'
OUT.mkdir(parents=True, exist_ok=True)
L_TIER = ROOT / 'fixtures/generated/xlsx/cells_1m.xlsx'
if not L_TIER.exists():
    subprocess.run([sys.executable, str(ROOT / 'fixtures/gen/generate.py'), '--id', 'gen-xlsx-cells-1m'], check=True)
(OUT / 'l-tier.xlsx').write_bytes(L_TIER.read_bytes())
(OUT / 'l-tier-truncated.xlsx').write_bytes(L_TIER.read_bytes()[: 1 << 20])
for sample in ['sample.xlsx', 'notes.docx', 'deck.pptx']:
    (OUT / sample).write_bytes((ROOT / 'demo/samples' / sample).read_bytes())
# A password-protected package is an OLE container holding EncryptionInfo + EncryptedPackage streams.
u16 = lambda s: s.encode('utf-16-le')
(OUT / 'protected.xlsx').write_bytes(bytes.fromhex('d0cf11e0a1b11ae1') + bytes(504) + u16('EncryptionInfo') + u16('EncryptedPackage') + bytes(1024))


def chrome_path():
    env = os.environ.get('HOST_API_CHROME')
    if env:
        return env
    default = '/home/box/.cache/ms-playwright/chromium_headless_shell-1254/chrome-headless-shell-linux64/chrome-headless-shell'
    return default if os.path.exists(default) else None


class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def expect(actual, expected, message):
    assert actual == expected, f'{message}: expected {expected!r}, got {actual!r}'


def types(page):
    return page.evaluate('events.map(e=>e.type)')


def collapse(seq):
    out = []
    for t in seq:
        if not out or out[-1] != t:
            out.append(t)
    return out


def wait_for_event(page, type_):
    try:
        page.wait_for_function(f"events.some(e=>e.type==={type_!r})")
    except Exception as e:
        raise AssertionError(f'no {type_}; saw {page.evaluate("JSON.stringify(events)")}') from e


def open_page(browser, base, fmt):
    page = browser.new_page(viewport={'width': 1280, 'height': 800})
    page.set_default_timeout(20000)
    errors = []
    page.on('pageerror', lambda e: errors.append(str(e)))
    page.goto(f'{base}/demo/host-api/load-events.html?f={fmt}')
    return page, errors


def run(port):
    server = http.server.ThreadingHTTPServer(('127.0.0.1', port), functools.partial(Handler, directory=str(ROOT / '_site')))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f'http://127.0.0.1:{server.server_port}'
    out = '/demo/host-api/out/'
    try:
        with sync_playwright() as p:
            chrome = chrome_path()
            browser = p.chromium.launch(**({'executable_path': chrome} if chrome else {}), args=['--no-sandbox', '--disable-dev-shm-usage'])

            # 1. Event order, throttling, focus and dirty on the L-tier workbook.
            page, errors = open_page(browser, base, 'xlsx')
            page.evaluate(f'() => {{ startUrl("{out}l-tier.xlsx"); }}')
            wait_for_event(page, 'nitro-load')
            expect(collapse(types(page)), ['nitro-loadstart', 'nitro-progress', 'nitro-ready', 'nitro-load'], 'xlsx event order')
            start = page.evaluate("events.find(e=>e.type==='nitro-loadstart').detail")
            expect(start['name'], 'l-tier.xlsx', 'loadstart name')
            expect(start['bytes'], L_TIER.stat().st_size, 'loadstart bytes')
            progress = page.evaluate("events.filter(e=>e.type==='nitro-progress')")
            phases = [e['detail']['phase'] for e in progress]
            assert phases[0] == 'download', phases
            frames = [e['frame'] for e in progress]
            expect(len(frames), len(set(frames)), 'at most one nitro-progress per animation frame')
            last_dl = [e['detail'] for e in progress if e['detail']['phase'] == 'download'][-1]
            expect(last_dl['loaded'], last_dl['total'], 'download progress reaches total')
            expect(page.evaluate('events.filter(e=>e.type==="nitro-ready").length'), 1, 'one nitro-ready')
            expect(page.evaluate('document.activeElement === chat'), True, 'load stole focus')
            expect(page.evaluate('!!el.dirty'), False, 'load marked the document dirty')
            expect(page.evaluate('events.some(e=>e.type==="nitro-change"||e.type==="nitro-error")'), False, 'unexpected change/error events')

            # 2. reload() is silent: no events, no focus move, not dirty.
            before = page.evaluate('events.length')
            page.evaluate(f'(async()=>el.reload(await (await fetch("{out}sample.xlsx")).arrayBuffer()))()')
            expect(page.evaluate('events.length'), before, 'reload emitted events')
            expect(page.evaluate('document.activeElement === chat'), True, 'reload stole focus')
            expect(page.evaluate('!!el.dirty'), False, 'reload marked dirty')

            # 3. Abort keeps the previous document and position, mid-download and while the worker parses (the
            # layout step is the long one on an L-tier file; short steps coalesce into it within a frame).
            page.evaluate('window.prev = el.document')
            for phase in ['download', 'layout']:
                page.evaluate('events.length = 0')
                page.evaluate(f'''() => {{ window.abortSeen = new Promise(res => el.addEventListener("nitro-progress", function h(e) {{
                    if (e.detail.phase === "{phase}") {{ el.removeEventListener("nitro-progress", h); abort(); res(); }} }})); }}''')
                result = page.evaluate(f'''(async()=>{{ const p = startUrl("{out}l-tier.xlsx"); await Promise.race([abortSeen, new Promise((_, no) => setTimeout(() => no(new Error("no {phase} progress")), 20000))]);
                    try {{ await p; return "resolved" }} catch (e) {{ return e.name }} }})()''')
                expect(result, 'AbortError', f'abort during {phase}')
                expect(page.evaluate('el.document === prev'), True, f'abort during {phase} replaced the previous document')
                after = types(page)
                assert not {'nitro-ready', 'nitro-load', 'nitro-error'} & set(after), (phase, after)
                expect(page.evaluate('document.activeElement === chat'), True, f'abort during {phase} stole focus')
            # The worker pool is not wedged: a fresh load still completes.
            page.evaluate('events.length = 0')
            page.evaluate(f'() => {{ startUrl("{out}sample.xlsx"); }}')
            wait_for_event(page, 'nitro-load')
            assert not errors, errors
            page.close()

            # 4. Error codes: truncated L-tier workbook, protected package, over-limit buffer.
            cases = [
                ('corrupt', f'el.loadUrl("{out}l-tier-truncated.xlsx")'),
                ('password_protected', f'el.loadUrl("{out}protected.xlsx")'),
                ('over_limit', 'el.loadBuffer(new Uint8Array(51*1024*1024), "big.xlsx")'),
            ]
            for code, call in cases:
                page, errors = open_page(browser, base, 'xlsx')
                page.evaluate(f'() => {{ window.r = {call}.then(()=>"resolved", e=>e.code||e.message); }}')
                wait_for_event(page, 'nitro-error')
                err = page.evaluate("events.find(e=>e.type==='nitro-error').detail")
                expect(err['code'], code, 'nitro-error code')
                assert err['message'], err
                assert page.evaluate('r') != 'resolved'
                assert 'nitro-ready' not in types(page), (code, types(page))
                page.close()

            # 5. docx and pptx fire the same ordered events.
            for fmt, sample in [('docx', 'notes.docx'), ('pptx', 'deck.pptx')]:
                page, errors = open_page(browser, base, fmt)
                page.evaluate(f'() => {{ startUrl("{out}{sample}"); }}')
                wait_for_event(page, 'nitro-load')
                expect(collapse(types(page)), ['nitro-loadstart', 'nitro-progress', 'nitro-ready', 'nitro-load'], f'{fmt} event order')
                expect(page.evaluate('document.activeElement === chat'), True, f'{fmt} load stole focus')
                assert not errors, errors
                page.close()
            browser.close()
    finally:
        server.shutdown()
    print('load_events: ok')


if __name__ == '__main__':
    run(int(sys.argv[1]) if len(sys.argv) > 1 else 4560)
