# SPDX-License-Identifier: MIT
"""Unit tests for scripts/e2e/chrome_resolver.py: python3 -m unittest scripts/e2e/test_chrome_resolver.py"""
import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import chrome_resolver as cr  # noqa: E402


def _exe(path):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("#!/bin/sh\n")
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return path


class ResolveChrome(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.env = mock.patch.dict(os.environ, {"PLAYWRIGHT_BROWSERS_PATH": str(self.root)}, clear=False)
        self.env.start()
        os.environ.pop(cr.ENV_VAR, None)

    def tearDown(self):
        self.env.stop()
        self.tmp.cleanup()

    def test_newest_headless_shell_wins(self):
        _exe(self.root / "chromium_headless_shell-1248/chrome-headless-shell-linux64/chrome-headless-shell")
        new = _exe(self.root / "chromium_headless_shell-1300/chrome-headless-shell-linux64/chrome-headless-shell")
        _exe(self.root / "chromium-1400/chrome-linux64/chrome")
        self.assertEqual(cr.resolve_chrome(), str(new))

    def test_revision_compares_numerically(self):
        _exe(self.root / "chromium_headless_shell-999/chrome-headless-shell-linux64/chrome-headless-shell")
        new = _exe(self.root / "chromium_headless_shell-1000/chrome-headless-shell-linux64/chrome-headless-shell")
        self.assertEqual(cr.resolve_chrome(), str(new))

    def test_full_chromium_when_no_headless_shell(self):
        full = _exe(self.root / "chromium-1255/chrome-linux64/chrome")
        self.assertEqual(cr.resolve_chrome(), str(full))

    def test_revision_dir_without_binary_is_skipped(self):
        (self.root / "chromium_headless_shell-2000").mkdir()
        old = _exe(self.root / "chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell")
        self.assertEqual(cr.resolve_chrome(), str(old))

    def test_env_override(self):
        _exe(self.root / "chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell")
        mine = _exe(self.root / "custom/chrome")
        with mock.patch.dict(os.environ, {cr.ENV_VAR: str(mine)}):
            self.assertEqual(cr.resolve_chrome(), str(mine))

    def test_bad_env_fails_loudly(self):
        _exe(self.root / "chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell")
        with mock.patch.dict(os.environ, {cr.ENV_VAR: str(self.root / "missing")}):
            with self.assertRaisesRegex(cr.ChromeNotFound, "not an executable"):
                cr.resolve_chrome()

    def test_nothing_installed_fails_loudly(self):
        with self.assertRaisesRegex(cr.ChromeNotFound, "playwright install chromium"):
            cr.resolve_chrome()


if __name__ == "__main__":
    unittest.main()
