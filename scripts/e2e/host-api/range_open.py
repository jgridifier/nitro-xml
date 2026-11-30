# SPDX-License-Identifier: MIT
# Catches: #622 M1 `loadUrl(url, {range: true})` downloading the whole xlsx (or skipping the 200/CORS fallbacks and the directory guards).
"""Range-open e2e: a local Range server counts the bytes actually served. Hard asserts only."""
import base64, http.server, io, os, re, struct, sys, threading, zipfile
sys.dont_write_bytecode = True
from playwright.sync_api import sync_playwright
from common import SITE, assemble

NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'

def sheet(v, pad=0):
    body = f'<?xml version="1.0"?><worksheet {NS}><sheetData><row r="1"><c r="A1"><v>{v}</v></c></row></sheetData>'
    if pad: body += '<!--' + base64.b64encode(os.urandom(pad * 3 // 4)).decode() + '-->'
    return (body + '</worksheet>').encode()

def build(sheets=(1, 2, 3), workbook=True, padding=1_500_000, extra=None):
    """Active tab is the 2nd sheet (small); the 1st and 3rd carry ~1.5 MB of incompressible text."""
    wb = f'<?xml version="1.0"?><workbook {NS}><bookViews><workbookView activeTab="1"/></bookViews><sheets>' + ''.join(f'<sheet name="S{i}" sheetId="{i}" r:id="rId{i}"/>' for i in sheets) + '</sheets></workbook>'
    rels = '<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' + ''.join(f'<Relationship Id="rId{i}" Type="{REL}/worksheet" Target="worksheets/sheet{i}.xml"/>' for i in sheets) + '</Relationships>'
    ct = '<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>' + ''.join(f'<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>' for i in sheets) + '</Types>'
    root = f'<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>'
    out = io.BytesIO()
    with zipfile.ZipFile(out, 'w', zipfile.ZIP_DEFLATED) as z:
        z.writestr('[Content_Types].xml', ct); z.writestr('_rels/.rels', root)
        if workbook: z.writestr('xl/workbook.xml', wb); z.writestr('xl/_rels/workbook.xml.rels', rels)
        for i in sheets: z.writestr(f'xl/worksheets/sheet{i}.xml', sheet(i, 0 if i == 2 else padding))
        for name, data in (extra or {}).items(): z.writestr(name, data)
    return out.getvalue()

def patch_first_entry_size(data, size):
    """Make the central directory lie about the uncompressed size of the first entry (a zip bomb)."""
    cd = data.rfind(b'PK\x01\x02')
    first = data.find(b'PK\x01\x02')
    assert cd >= 0 and first >= 0
    return data[:first + 24] + struct.pack('<I', size) + data[first + 28:]

GOOD = build()
NO_WORKBOOK = build(workbook=False, padding=200_000)
BOMB_PART = patch_first_entry_size(build(padding=400_000), 201 * 2**20)
TOTAL = 60 * 2**20  # virtual 60 MiB file: beyond the 50 MiB compressed-input guard

FILES = {'/good.xlsx': (GOOD, 'range'), '/ignore.xlsx': (GOOD, 'ignore'), '/hidden.xlsx': (GOOD, 'hidden'),
         '/nowb.xlsx': (NO_WORKBOOK, 'range'), '/bomb.xlsx': (BOMB_PART, 'range')}
LOG = []  # (path, range header or None, bytes sent)

class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_GET(self):
        path = self.path.split('?')[0]
        if path == '/page.html':
            html = b'<!doctype html><meta charset=utf-8><div id=host></div><script type=module src=/page.js></script>'
            return self.reply(200, html, 'text/html')
        if path == '/page.js':
            return self.reply(200, PAGE_JS.encode(), 'text/javascript')
        if path == '/huge.xlsx':
            data, mode, total = None, 'range', TOTAL
        elif path in FILES:
            (data, mode), total = FILES[path], len(FILES[path][0])
        else:
            return super().do_GET()
        rng = self.headers.get('Range')
        m = rng and re.fullmatch(r'bytes=(\d*)-(\d*)', rng)
        if mode == 'ignore' or not m:
            n = total
            self.send_response(200); self.send_header('Content-Length', str(n)); self.end_headers()
            LOG.append((path, rng, n))
            return self.stream(data, 0, n)
        s = total - int(m[2]) if m[1] == '' else int(m[1])
        e = total - 1 if m[1] == '' else min(int(m[2]), total - 1)
        s = max(0, s)
        self.send_response(206); self.send_header('Content-Length', str(e - s + 1))
        if mode != 'hidden': self.send_header('Content-Range', f'bytes {s}-{e}/{total}')
        self.end_headers()
        LOG.append((path, rng, e - s + 1))
        self.stream(data, s, e + 1)
    def stream(self, data, s, e):
        try: self.wfile.write(data[s:e] if data is not None else bytes(e - s))
        except (BrokenPipeError, ConnectionResetError): pass  # a client that stopped reading a 200 body
    def reply(self, code, body, ctype):
        self.send_response(code); self.send_header('Content-Type', ctype); self.send_header('Content-Length', str(len(body))); self.end_headers(); self.wfile.write(body)

PAGE_JS = '''
import * as loader from '/demo/nitro-xml/loader/index.js';
await loader.initCore({ fontSource: false });
loader.defineNitroXlsx(); loader.defineNitroDocx();
window.openUrl = async (tag, url, opts, editable) => {
  const el = document.createElement(tag);
  if (editable) el.setAttribute('readonly', 'false');
  document.querySelector('#host').append(el);
  try { await el.loadUrl(url, opts); return { ok: true, text: el.innerText || '' }; }
  catch (e) { return { ok: false, code: e.code || null, message: String(e.message) }; }
};
window.ready = true;
'''

def run(page, tag, path, opts, editable=False):
    LOG.clear()
    r = page.evaluate('([t,u,o,e]) => window.openUrl(t,u,o,e)', [tag, path, opts, editable])
    return r, list(LOG)

def main():
    assemble()
    (SITE / 'demo/samples').mkdir(parents=True, exist_ok=True)
    FILES['/notes.docx'] = (open(SITE / 'demo/samples/notes.docx', 'rb').read(), 'range')
    srv = http.server.ThreadingHTTPServer(('127.0.0.1', 0), lambda *a, **k: Handler(*a, directory=str(SITE), **k))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    base = f'http://127.0.0.1:{srv.server_port}'
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=os.environ.get('HOST_API_CHROME') or None, args=['--no-sandbox', '--disable-dev-shm-usage'])
        try:
            page = browser.new_context(service_workers='block').new_page()
            errors = []
            page.on('pageerror', lambda e: errors.append(str(e)))
            page.goto(base + '/page.html')
            page.wait_for_function('() => window.ready', timeout=45000)

            # 1. Range open: only directory + workbook parts + active sheet cross the wire.
            r, log = run(page, 'nitro-xlsx', '/good.xlsx', {'range': True})
            sent = sum(n for _, _, n in log)
            assert r['ok'], r
            assert log and all(rng and rng.startswith('bytes=') for _, rng, _ in log), f'full GET during range open: {log}'
            assert sent <= len(GOOD) * 0.10, f'range open fetched {sent} of {len(GOOD)} bytes'
            assert len(GOOD) > 1_000_000, len(GOOD)
            print(f'PASS range open: {sent} of {len(GOOD)} bytes in {len(log)} range requests', flush=True)

            # 2. Server ignores Range (200) or hides Content-Range: whole file, document still opens.
            for path in ('/ignore.xlsx', '/hidden.xlsx'):
                r, log = run(page, 'nitro-xlsx', path, {'range': True})
                assert r['ok'], (path, r)
                assert any(rng is None and n == len(GOOD) for _, rng, n in log), f'no full GET after {path} refused Range: {log}'
                print(f'PASS fallback {path}: full download, opens', flush=True)

            # 3. Not applicable: no range requested, editable element, non-xlsx, no workbook part.
            r, log = run(page, 'nitro-xlsx', '/good.xlsx', {})
            assert r['ok'] and log == [('/good.xlsx', None, len(GOOD))], (r, log)
            r, log = run(page, 'nitro-xlsx', '/good.xlsx', {'range': True}, editable=True)
            assert r['ok'] and log == [('/good.xlsx', None, len(GOOD))], f'editable element must not range-open: {log}'
            r, log = run(page, 'nitro-docx', '/notes.docx', {'range': True})
            assert r['ok'] and log and all(rng is None for _, rng, _ in log), f'non-xlsx must not range-open: {log}'
            r, log = run(page, 'nitro-xlsx', '/nowb.xlsx', {'range': True})
            assert any(rng is None for _, rng, _ in log), f'no-workbook package must fall back to a full GET: {log}'
            print('PASS default/editable/non-xlsx/no-workbook: full download', flush=True)

            # 4. Guards run on the directory before any part is fetched.
            r, log = run(page, 'nitro-xlsx', '/bomb.xlsx', {'range': True})
            assert not r['ok'] and r['code'] == 'part_too_large', r
            assert all(rng == 'bytes=-65536' for _, rng, _ in log), f'part fetched before guard tripped: {log}'
            r, log = run(page, 'nitro-xlsx', '/huge.xlsx', {'range': True})
            assert not r['ok'] and r['code'] == 'input_too_large', r
            assert len(log) == 1 and log[0][1] == 'bytes=-65536', log
            print('PASS guards: part_too_large and input_too_large trip before any part fetch', flush=True)
            assert not errors, errors
        finally: browser.close(); srv.shutdown()
    return 0

if __name__ == '__main__': sys.exit(main())
