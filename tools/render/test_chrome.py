# SPDX-License-Identifier: MIT
"""Browser-install layout regressions; document fixtures cannot model executables."""
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from nitro_render import _find_chrome


class ChromeDiscoveryTests(unittest.TestCase):
    def setUp(self):
        self.tmp = TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.cache = Path(self.tmp.name)
        self.browser = SimpleNamespace(executable_path=str(self.cache / 'chromium-1243/chrome-linux64/chrome'))
        self.enterContext(patch.dict(os.environ, {'PLAYWRIGHT_BROWSERS_PATH': str(self.cache)}, clear=True))
        self.enterContext(patch('nitro_render.os.path.expanduser', return_value=str(self.cache)))
        self.which = self.enterContext(patch('nitro_render.shutil.which', return_value=None))

    def binary(self, relative, executable=True):
        path = self.cache / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.touch()
        path.chmod(0o755 if executable else 0o644)
        return str(path)

    def test_missing_matched_shell_uses_installed_revision(self):
        # Catches: upgraded Playwright failing despite an older usable Chromium shell in its cache (#870).
        old = self.binary('chromium_headless_shell-999/chrome-headless-shell-linux64/chrome-headless-shell')
        newest = self.binary('chromium_headless_shell-1242/chrome-headless-shell-linux64/chrome-headless-shell')
        self.binary('chromium_headless_shell-9999/chrome-headless-shell-linux64/chrome-headless-shell', executable=False)
        self.assertNotEqual(old, newest)
        self.assertEqual(_find_chrome(self.browser), newest)

    def test_matched_install_wins(self):
        # Catches: a fallback cache revision overriding the browser matched to Playwright.
        full = self.binary('chromium-1243/chrome-linux64/chrome')
        self.binary('chromium_headless_shell-1242/chrome-headless-shell-linux64/chrome-headless-shell')
        self.assertEqual(_find_chrome(self.browser), full)
        self.binary('chromium_headless_shell-1243/chrome-headless-shell-linux64/chrome-headless-shell')
        self.assertIsNone(_find_chrome(self.browser))

    def test_explicit_path_is_not_silently_replaced(self):
        # Catches: a broken user-supplied browser being hidden by automatic cache discovery.
        with patch.dict(os.environ, {'NITRO_RENDER_CHROME': '/missing/nitro', 'HOST_API_CHROME': '/missing/host'}):
            self.assertEqual(_find_chrome(self.browser, '/missing/explicit'), '/missing/explicit')
            self.assertEqual(_find_chrome(self.browser), '/missing/nitro')
            del os.environ['NITRO_RENDER_CHROME']
            self.assertEqual(_find_chrome(self.browser), '/missing/host')

    def test_full_chromium_without_shell(self):
        # Catches: full Chromium installs being ignored when headless-shell is absent.
        full = self.binary('chromium-1242/chrome-linux64/chrome')
        self.assertEqual(_find_chrome(self.browser), full)

    def test_empty_cache_preserves_install_error_or_system_browser(self):
        # Catches: no-browser installations returning a nonexistent guessed executable.
        self.assertIsNone(_find_chrome(self.browser))
        self.which.side_effect = lambda name: '/usr/bin/chromium' if name == 'chromium' else None
        self.assertEqual(_find_chrome(self.browser), '/usr/bin/chromium')


if __name__ == '__main__':
    unittest.main()
