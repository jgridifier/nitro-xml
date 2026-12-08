# SPDX-License-Identifier: MIT
"""Socket regressions for #1132; document fixtures cannot occupy a TCP port."""
import errno
import functools
import http.server
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import patch
from urllib.request import urlopen

import docx_pages


class DocxPagesServerTests(unittest.TestCase):
    def test_occupied_port_serves_own_site(self):
        # Catches: a batch port collision aborting DOCX checks before browser startup.
        with tempfile.TemporaryDirectory() as directory:
            Path(directory, 'probe.txt').write_text('own site', encoding='utf-8')
            handler = functools.partial(docx_pages.Handler, directory=directory)
            with http.server.ThreadingHTTPServer(('127.0.0.1', 0), handler) as occupied:
                with docx_pages.bind_server(occupied.server_port, handler) as server:
                    self.assertNotEqual(server.server_port, occupied.server_port)
                    thread = threading.Thread(target=server.serve_forever)
                    thread.start()
                    try:
                        with urlopen(f'http://127.0.0.1:{server.server_port}/probe.txt', timeout=5) as response:
                            self.assertEqual(response.read(), b'own site')
                    finally:
                        server.shutdown()
                        thread.join()
                self.assertGreaterEqual(occupied.fileno(), 0)

    def test_other_bind_errors_propagate(self):
        # Catches: fallback hiding a permission error unrelated to port contention.
        error = PermissionError(errno.EACCES, 'Permission denied')
        with patch.object(docx_pages.http.server, 'ThreadingHTTPServer', side_effect=error) as bind:
            with self.assertRaises(PermissionError) as raised:
                docx_pages.bind_server(4560, docx_pages.Handler)
            self.assertIs(raised.exception, error)
            self.assertEqual(bind.call_count, 1)


if __name__ == '__main__':
    unittest.main()
