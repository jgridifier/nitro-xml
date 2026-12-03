# SPDX-License-Identifier: MIT
import errno
import functools
import http.server
from pathlib import Path
import socket
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch
from urllib.request import urlopen

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import edit_events


class EditEventsServerTests(unittest.TestCase):
    def test_busy_port_serves_own_site(self):
        # Catches: an occupied batch port aborting edit_events before any browser checks.
        with socket.socket() as occupied, tempfile.TemporaryDirectory() as site:
            for port in range(4560, 4590):
                try:
                    occupied.bind(('127.0.0.1', port))
                    break
                except OSError as error:
                    if error.errno != errno.EADDRINUSE:
                        raise
            else:
                self.fail('No free test port in 4560-4589')
            occupied.listen()
            Path(site, 'identity.txt').write_text('this test owns the site')
            handler = functools.partial(edit_events.sd.Handler, directory=site)
            with edit_events.bind_server(port, handler) as server:
                self.assertNotEqual(server.server_port, port)
                thread = threading.Thread(target=server.serve_forever, daemon=True)
                thread.start()
                try:
                    with urlopen(f'http://127.0.0.1:{server.server_port}/identity.txt', timeout=2) as response:
                        self.assertEqual(response.read(), b'this test owns the site')
                    self.assertEqual(occupied.getsockname()[1], port)
                finally:
                    server.shutdown()
                    thread.join()

    def test_other_bind_errors_propagate(self):
        # Catches: fallback hiding permission/configuration errors as port contention.
        error = OSError(errno.EACCES, 'permission denied')
        with patch.object(http.server, 'ThreadingHTTPServer', side_effect=error) as constructor:
            with self.assertRaises(OSError) as caught:
                edit_events.bind_server(4560, edit_events.sd.Handler)
            self.assertIs(caught.exception, error)
            self.assertEqual(constructor.call_count, 1)


if __name__ == '__main__':
    unittest.main()
