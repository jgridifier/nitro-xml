# SPDX-License-Identifier: MIT
import errno
import functools
import http.server
import os
import sys
from pathlib import Path
import shutil
import threading
from contextlib import contextmanager

ROOT = Path(__file__).resolve().parents[3]
SITE = ROOT / '_site'
# HOST_API_CHROME wins; else the box-local headless shell. Callers launch Playwright's own Chromium when the path is absent.
CHROME = os.environ.get('HOST_API_CHROME') or '/home/box/.cache/ms-playwright/chromium_headless_shell-1254/chrome-headless-shell-linux64/chrome-headless-shell'
CSP = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:"

def assemble():
    for source, target in [(ROOT / 'demo', SITE / 'demo'), (ROOT / 'packages/nitro-xml/loader', SITE / 'demo/nitro-xml/loader'), (ROOT / 'packages/nitro-xml/pkg', SITE / 'demo/nitro-xml/pkg'), (ROOT / 'fixtures/agent-generated', SITE / 'fixtures/agent-generated')]:
        shutil.copytree(source, target, dirs_exist_ok=True)

class Handler(http.server.SimpleHTTPRequestHandler):
    def end_headers(self):
        self.send_header('Content-Security-Policy', CSP)
        super().end_headers()
    def log_message(self, *_): pass

def port_arg(argv=None):
    """The optional positional port. 0, the default, asks the OS for a free port."""
    argv = sys.argv if argv is None else argv
    return int(argv[1]) if len(argv) > 1 else 0


def bind(handler, port=0, server_class=http.server.ThreadingHTTPServer):
    """Bind 127.0.0.1 on `port`, or on an OS-assigned port when it is 0 or already taken.

    Catches: two suites run side by side (or a leftover server) both asking for the
    same fixed port, so one dies with "Address already in use" before any check runs
    (#1132-#1135). Callers must read the real port back from `server.server_port`.
    """
    try:
        return server_class(('127.0.0.1', port), handler)
    except OSError as error:
        if port == 0 or error.errno != errno.EADDRINUSE:
            raise
        print(f'port {port} is in use; binding an OS-assigned port instead', file=sys.stderr, flush=True)
        return server_class(('127.0.0.1', 0), handler)


@contextmanager
def server():
    assemble()
    with http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(Handler, directory=str(SITE))) as srv:
        thread = threading.Thread(target=srv.serve_forever, daemon=True)
        thread.start()
        try: yield f'http://127.0.0.1:{srv.server_port}'
        finally:
            srv.shutdown()
            thread.join()

def ready(page):
    page.wait_for_function('() => window.ready || window.errors?.length', timeout=45000)
    assert page.evaluate('window.errors') == [], page.evaluate('window.errors')
    page.locator('#viewer .nxp').wait_for(state='attached')
    page.wait_for_timeout(500)
    box = page.locator('#viewer .v').bounding_box()
    assert box and box['width'] > 100 and box['height'] > 100, box
    assert page.locator('#viewer .dom').inner_text().strip(), 'No document content painted'
