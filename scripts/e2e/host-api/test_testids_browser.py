# SPDX-License-Identifier: MIT
"""Browser configuration regression; document fixtures cannot isolate launch paths."""
import os
from pathlib import Path
import runpy
import unittest
from unittest.mock import patch

import common


class BrowserSelection(unittest.TestCase):
    def configuration(self, override):
        env = {} if override is None else {'HOST_API_CHROME': override}
        with patch.dict(os.environ, env, clear=True), patch.object(common, 'CHROME', __file__):
            return runpy.run_path(str(Path(__file__).with_name('testids.py')))['CHROME']

    def test_managed_browser_even_with_box_installation(self):
        # Catches: stale box Chromium taking precedence over Playwright's matching revision.
        self.assertIsNone(self.configuration(None))

    def test_empty_override_uses_managed_browser(self):
        # Catches: empty batch environment selecting a box-specific Chromium revision.
        self.assertIsNone(self.configuration(''))

    def test_explicit_missing_override_is_preserved(self):
        # Catches: invalid explicit browser configuration silently falling back.
        self.assertEqual(self.configuration('/missing/explicit-chromium'), '/missing/explicit-chromium')


if __name__ == '__main__':
    unittest.main()
