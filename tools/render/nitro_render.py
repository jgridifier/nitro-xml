#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Headless render of .docx/.xlsx/.pptx to PNG and PDF for agents (#223).

Drives the shipped viewer (the Rust/WASM painters) in headless Chromium, one
page / slide / sheet at a time. PNG: one file per unit. PDF: one file for a
docx (the selected pages), one file per slide or sheet otherwise.

    python3 tools/render/nitro_render.py deck.pptx --out out --range 2-4
    python3 tools/render/nitro_render.py report.docx --out out --format pdf
"""
import argparse
import functools
import glob
import http.server
import os
import re
import shutil
import sys
import threading
from pathlib import Path

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parents[2]
PKG = ROOT / 'packages' / 'nitro-xml'
HERE = Path(__file__).resolve().parent
FORMATS = ('docx', 'xlsx', 'pptx')
UNIT = {'docx': 'page', 'xlsx': 'sheet', 'pptx': 'slide'}
MAGIC = 1_000_000  # setPosition clamps, so an oversized index reveals the last unit


def parse_range(spec, count):
    """'2-4,7' -> [1, 2, 3, 6] (zero-based). 1-based on the command line. Out of range is an error."""
    if not spec:
        return list(range(count))
    picked = []
    for part in spec.split(','):
        m = re.fullmatch(r'\s*(\d+)(?:\s*-\s*(\d+))?\s*', part)
        if not m:
            raise ValueError(f'bad range {part!r} (expected N or N-M, comma separated)')
        lo, hi = int(m[1]), int(m[2] or m[1])
        if lo < 1 or hi < lo or hi > count:
            raise ValueError(f'range {part.strip()!r} outside 1-{count}')
        picked.extend(range(lo - 1, hi))
    return sorted(set(picked))


class _Handler(http.server.SimpleHTTPRequestHandler):
    input_bytes = b''

    def do_GET(self):
        path = self.path.split('?')[0]
        if path == '/input':
            return self._send(self.input_bytes, 'application/octet-stream')
        if path == '/render.html':
            return self._send((HERE / 'render.html').read_bytes(), 'text/html')
        return super().do_GET()

    def _send(self, body, ctype):
        self.send_response(200)
        self.send_header('Content-Type', ctype)
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def _unit_count(page, fmt):
    key = UNIT[fmt]
    page.evaluate(f'async () => {{ await viewer.setPosition({{ {key}: {MAGIC} }}); }}')
    return page.evaluate(f'() => viewer.getPosition().{key}') + 1


def _goto(page, fmt, index):
    key = UNIT[fmt]
    page.evaluate(f'async i => {{ await viewer.setPosition({{ {key}: i, scrollTop: 0, scrollLeft: 0 }}); }}', index)
    page.wait_for_timeout(300)
    assert page.evaluate('window.errors') == [], page.evaluate('window.errors')


def _bare(page, viewport):
    """Hide the ribbon/tab chrome so only the document surface paints, at a fixed size."""
    page.evaluate(
        '''([w, h]) => { const s = document.createElement("style");
        s.textContent = ".nx,.chrome{display:none!important}"; viewer.shadowRoot.append(s);
        if (viewer.localName == "nitro-xlsx") return import("/nitro-xml/styles/xlsx-grid-css.js").then(m => {
          const g = document.createElement("style"); g.dataset.nitroGrid = ""; g.textContent = m.GRID_CSS;
          viewer.shadowRoot.append(g); viewer.style.width = w + "px"; viewer.style.height = h + "px"; });
        viewer.style.width = w + "px"; viewer.style.height = h + "px"; }''', list(viewport))
    page.wait_for_timeout(300)


def _fit(page, fmt, width, height):
    """Size the viewer so the unit paints at 100% without inner scrolling."""
    page.evaluate('([w, h]) => { viewer.style.width = w + "px"; viewer.style.height = h + "px"; }', [width, height])
    page.wait_for_timeout(300)


def _find_chrome(chromium, explicit=None):
    """Return explicit/env Chromium path, Playwright's matched shell (None), or a cached/system binary."""
    exe = explicit or os.environ.get('NITRO_RENDER_CHROME') or os.environ.get('HOST_API_CHROME')
    if exe:
        return exe
    default = getattr(chromium, 'executable_path', None)
    if default and len(Path(default).parents) >= 3:
        m = re.search(r'chromium-(\d+)', default)
        if m:
            cache = Path(default).parents[2]
            if any(p.is_file() and os.access(p, os.X_OK) and p.name in ('chrome-headless-shell', 'chrome-headless-shell.exe')
                   for p in cache.glob(f'chromium_headless_shell-{m[1]}/chrome-headless-shell*/chrome-headless-shell*')):
                return None
    if default and Path(default).is_file() and os.access(default, os.X_OK):
        return default
    roots = []
    for candidate in (
        os.environ.get('PLAYWRIGHT_BROWSERS_PATH'),
        str(Path(default).parents[2]) if default and len(Path(default).parents) >= 3 else None,
        os.path.expanduser('~/.cache/ms-playwright'),
    ):
        if candidate and candidate != '0' and candidate not in roots and os.path.isdir(candidate):
            roots.append(candidate)
    hits = []
    for root in roots:
        for pattern in (
            'chromium_headless_shell-*/chrome-headless-shell*/chrome-headless-shell*',
            'chromium-*/chrome-*/chrome',
        ):
            for path in glob.glob(os.path.join(root, pattern)):
                p = Path(path)
                if p.is_file() and p.name in ('chrome-headless-shell', 'chrome-headless-shell.exe', 'chrome', 'chrome.exe') and os.access(p, os.X_OK):
                    rev_match = re.search(r'chromium(?:_headless_shell)?-(\d+)', path)
                    rev = int(rev_match[1]) if rev_match else 0
                    prefer_shell = 1 if 'chromium_headless_shell-' in path else 0
                    hits.append((prefer_shell, rev, path))
    if hits:
        hits.sort()
        return hits[-1][2]
    return shutil.which('google-chrome') or shutil.which('chromium') or shutil.which('chromium-browser')


def render(path, out_dir, formats=('png',), unit_range=None, scale=1, viewport=(1280, 800), chrome=None):
    """Render `path` into `out_dir`. Returns the list of files written."""
    from playwright.sync_api import sync_playwright
    path = Path(path)
    fmt = path.suffix.lower().lstrip('.')
    if fmt not in FORMATS:
        raise ValueError(f'unsupported format {path.suffix!r} (expected .docx, .xlsx or .pptx)')
    if not (PKG / 'pkg' / 'nitro_xml_wasm_bg.wasm').exists():
        raise FileNotFoundError('packages/nitro-xml/pkg missing: run `bash scripts/build-wasm.sh` first')
    bad = set(formats) - {'png', 'pdf'}
    if bad:
        raise ValueError(f'unknown output format(s): {sorted(bad)}')
    out_dir = Path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    stem = path.stem
    written = []

    handler = type('H', (_Handler,), {'input_bytes': path.read_bytes()})
    srv = http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(handler, directory=str(PKG.parent)))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    try:
        with sync_playwright() as p:
            exe = _find_chrome(p.chromium, chrome)
            browser = p.chromium.launch(executable_path=exe, args=['--no-sandbox', '--disable-dev-shm-usage'])
            try:
                ctx = browser.new_context(viewport={'width': viewport[0], 'height': viewport[1]}, device_scale_factor=scale)
                page = ctx.new_page()
                page.goto(f'http://127.0.0.1:{srv.server_port}/render.html?f={fmt}')
                page.wait_for_function('() => window.ready || window.errors.length', timeout=60000)
                assert page.evaluate('window.errors') == [], page.evaluate('window.errors')
                _bare(page, viewport)
                count = _unit_count(page, fmt)
                units = parse_range(unit_range, count)
                written += _render_units(page, fmt, stem, out_dir, units, formats, viewport)
            finally:
                browser.close()
    finally:
        srv.shutdown()
        srv.server_close()
    return written


def _viewer_rect(page, selector):
    return page.evaluate(
        '''sel => { const r = viewer.shadowRoot.querySelector(sel).getBoundingClientRect();
        return { x: r.x, y: r.y, width: r.width, height: r.height }; }''', selector)


def _render_units(page, fmt, stem, out_dir, units, formats, viewport):
    written = []
    if fmt == 'docx':
        # Fit the viewer to the full page stack so every page is in the DOM and unclipped.
        total = page.evaluate('() => viewer.shadowRoot.querySelector(".dom").scrollHeight')
        _fit(page, fmt, 900, max(total, viewport[1]))
        for i in units:
            _goto(page, fmt, i)
            if 'png' in formats:
                target = page.locator(f'nitro-docx >> css=.dve-print-page[data-page-index="{i}"]')
                f = out_dir / f'{stem}-page-{i + 1:03d}.png'
                target.screenshot(path=str(f))
                written.append(f)
        if 'pdf' in formats:
            f = out_dir / f'{stem}.pdf'
            ranges = ','.join(str(i + 1) for i in units)
            size = page.evaluate(
                '() => { const e = viewer.shadowRoot.querySelector(".dve-print-page"); return [e.offsetWidth, e.offsetHeight]; }')
            page.emulate_media(media='print')
            page.pdf(path=str(f), width=f'{size[0]}px', height=f'{size[1]}px',
                     margin={'top': '0', 'right': '0', 'bottom': '0', 'left': '0'},
                     print_background=True, page_ranges=ranges)
            page.emulate_media(media='screen')
            written.append(f)
        return written
    for i in units:
        _goto(page, fmt, i)
        if fmt == 'pptx':
            # The slide paints at 100% when the viewer is at least its native size (EMU box).
            native = page.evaluate(
                '() => { const e = viewer.shadowRoot.querySelector(".dom > div"); return [e.offsetWidth, e.offsetHeight]; }')
            _fit(page, fmt, native[0], native[1])
            target = page.locator('nitro-pptx').locator('css=.dom > div')
        else:
            _fit(page, fmt, viewport[0], viewport[1])
            page.wait_for_function('() => viewer.shadowRoot.querySelector(".xg-cells")?.textContent.trim()', timeout=15000)
            target = page.locator('nitro-xlsx')
        name = f'{stem}-{UNIT[fmt]}-{i + 1:03d}'
        if 'png' in formats:
            f = out_dir / f'{name}.png'
            target.screenshot(path=str(f))
            written.append(f)
        if 'pdf' in formats:
            f = out_dir / f'{name}.pdf'
            box = page.locator('nitro-' + fmt).bounding_box()
            page.emulate_media(media='print')
            page.pdf(path=str(f), width=f'{round(box["width"])}px', height=f'{round(box["height"])}px',
                     margin={'top': '0', 'right': '0', 'bottom': '0', 'left': '0'},
                     print_background=True, page_ranges='1')
            page.emulate_media(media='screen')
            written.append(f)
    return written


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('input', help='.docx, .xlsx or .pptx file')
    ap.add_argument('--out', default='nitro-render-out', help='output directory')
    ap.add_argument('--format', default='png', help='png, pdf or png,pdf')
    ap.add_argument('--range', dest='unit_range', help='1-based pages/slides/sheets, e.g. 2-4,7 (default all)')
    ap.add_argument('--scale', type=float, default=1, help='device scale factor for PNG (default 1)')
    ap.add_argument('--viewport', default='1280x800', help='xlsx sheet viewport WxH (default 1280x800)')
    args = ap.parse_args(argv)
    w, h = (int(v) for v in args.viewport.lower().split('x'))
    files = render(args.input, args.out, tuple(args.format.split(',')), args.unit_range, args.scale, (w, h))
    for f in files:
        print(f)
    return 0


if __name__ == '__main__':
    sys.exit(main())
