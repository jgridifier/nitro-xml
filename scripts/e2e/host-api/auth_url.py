# SPDX-License-Identifier: MIT
"""loadUrl request hook against an auth-required server: 401 without it, opens with it."""
import functools, http.server, os, sys, threading
sys.dont_write_bytecode = True
from playwright.sync_api import sync_playwright
from common import CHROME, SITE, assemble, CSP

TOKEN = 'e2e-token-not-a-secret'
seen = []

class Handler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith('/docs/'):
            seen.append(self.headers.get('Authorization'))
            if self.headers.get('Authorization') != f'Bearer {TOKEN}':
                self.send_error(401)
                return
            self.path = '/demo/samples/sample.xlsx'
        super().do_GET()
    def end_headers(self):
        self.send_header('Content-Security-Policy', CSP)
        super().end_headers()
    def log_message(self, *_): pass

def run(browser, base, mode, token):
    page = browser.new_page()
    try:
        page.goto(f'{base}/demo/host-api/auth.html?mode={mode}&token={token}&doc={base}/docs/sample.xlsx')
        page.wait_for_function('() => window.ready || window.errors?.length', timeout=45000)
        return page.evaluate('({ready: window.ready, failure: window.failure})')
    finally: page.close()

def main():
    assemble()
    with http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(Handler, directory=str(SITE))) as srv:
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        base = f'http://127.0.0.1:{srv.server_port}'
        # connect-src must allow the document origin (same origin here via default-src 'self').
        with sync_playwright() as p:
            exe = os.environ.get('HOST_API_CHROME') or (CHROME if os.path.exists(CHROME) else None)
            browser = p.chromium.launch(executable_path=exe, args=['--no-sandbox', '--disable-dev-shm-usage'])
            for mode in ('headers', 'fetch'):
                seen.clear()
                ok = run(browser, base, mode, TOKEN)
                assert ok['ready'], ok
                assert seen == [f'Bearer {TOKEN}'], seen
                print(f'PASS {mode}: authorised open sends hook headers', flush=True)
            seen.clear()
            bad = run(browser, base, 'headers', 'wrong')
            assert not bad['ready'] and bad['failure'], bad
            assert 'wrong' not in bad['failure']['message'] and TOKEN not in bad['failure']['message']
            print('PASS rejected token: open fails, token not in error', flush=True)
            browser.close()
        srv.shutdown()

if __name__ == '__main__': main()
