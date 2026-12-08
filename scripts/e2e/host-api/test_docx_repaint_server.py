# SPDX-License-Identifier: MIT
"""Socket-level regressions: a document fixture cannot reproduce a bind conflict."""
import errno
import functools
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import patch
from urllib.request import urlopen

import docx_repaint


class RepaintServerTests(unittest.TestCase):
    def test_occupied_port_serves_own_site(self):
        # Catches: an occupied batch port aborting repaint before browser assertions.
        with tempfile.TemporaryDirectory() as directory:
            Path(directory, 'marker.txt').write_text('own repaint site')
            handler = functools.partial(docx_repaint.Handler, directory=directory)
            with docx_repaint.http.server.ThreadingHTTPServer(('127.0.0.1', 0), handler) as occupied:
                with docx_repaint.repaint_server(occupied.server_port, handler) as server:
                    self.assertNotEqual(server.server_port, occupied.server_port)
                    thread = threading.Thread(target=server.serve_forever)
                    thread.start()
                    try:
                        with urlopen(f'http://127.0.0.1:{server.server_port}/marker.txt', timeout=2) as response:
                            self.assertEqual(response.read(), b'own repaint site')
                    finally:
                        server.shutdown()
                        thread.join()
                # The unrelated listener is still bound and usable after cleanup.
                occupied.socket.getsockname()

    def test_other_bind_errors_propagate(self):
        # Catches: permission errors being hidden by port-collision recovery.
        error = OSError(errno.EACCES, 'permission denied')
        with patch.object(docx_repaint.http.server, 'ThreadingHTTPServer', side_effect=error) as constructor:
            with self.assertRaises(OSError) as raised:
                docx_repaint.repaint_server(4560, docx_repaint.Handler)
            self.assertIs(raised.exception, error)
            self.assertEqual(constructor.call_count, 1)


if __name__ == '__main__':
    unittest.main()
