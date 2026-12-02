# SPDX-License-Identifier: MIT
"""Shared Chromium resolver for the host-api and e2e browser scripts.

One rule for every script, so a Playwright browser upgrade never breaks a
hardcoded revision path again (#824 #825 #827 #828 #829 #830 #831):

1. ``HOST_API_CHROME``: use it. It must be an executable file, or we fail.
2. Otherwise glob the installed Playwright browsers
   (``$PLAYWRIGHT_BROWSERS_PATH``, else ``~/.cache/ms-playwright``) and pick
   the newest ``chromium_headless_shell-<rev>`` build; if none is installed,
   the newest full ``chromium-<rev>`` build.
3. Otherwise fail loudly with what was searched and how to fix it.

There is no silent fallback: callers always get a real executable path or a
``ChromeNotFound`` error.

Python:  ``from chrome_resolver import resolve_chrome`` (put ``scripts/e2e``
on ``sys.path``; see ``import_resolver`` in host-api/common.py).
Shell:   ``CHROME=$(python3 scripts/e2e/chrome_resolver.py)`` exits non-zero
with the message on stderr when nothing is found.
"""
import os
import re
import sys
from pathlib import Path

ENV_VAR = "HOST_API_CHROME"

# (directory prefix, executable paths inside a revision dir), in preference order.
_KINDS = (
    ("chromium_headless_shell", (
        "chrome-headless-shell-linux64/chrome-headless-shell",
        "chrome-linux/headless_shell",
        "chrome-headless-shell-mac-arm64/chrome-headless-shell",
        "chrome-headless-shell-mac-x64/chrome-headless-shell",
        "chrome-headless-shell-win64/chrome-headless-shell.exe",
    )),
    ("chromium", (
        "chrome-linux64/chrome",
        "chrome-linux/chrome",
        "chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
        "chrome-mac/Chromium.app/Contents/MacOS/Chromium",
        "chrome-win64/chrome.exe",
        "chrome-win/chrome.exe",
    )),
)


class ChromeNotFound(RuntimeError):
    pass


def browsers_root():
    env = os.environ.get("PLAYWRIGHT_BROWSERS_PATH")
    if env and env != "0":
        return Path(env).expanduser()
    if sys.platform == "darwin":
        return Path.home() / "Library" / "Caches" / "ms-playwright"
    if sys.platform.startswith("win"):
        return Path(os.environ.get("LOCALAPPDATA", Path.home())) / "ms-playwright"
    return Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "ms-playwright"


def _is_exe(p):
    return p.is_file() and os.access(p, os.X_OK)


def _installed(root, prefix, exes):
    """[(revision, executable)] for every installed build of one kind."""
    found = []
    pat = re.compile(rf"^{re.escape(prefix)}-(\d+)$")
    if not root.is_dir():
        return found
    for d in root.iterdir():
        m = pat.match(d.name)
        if not m:
            continue
        for rel in exes:
            exe = d / rel
            if _is_exe(exe):
                found.append((int(m.group(1)), exe))
                break
    return found


def resolve_chrome():
    """Return the Chromium executable path every browser script should launch."""
    env = os.environ.get(ENV_VAR)
    if env:
        p = Path(env).expanduser()
        if not _is_exe(p):
            raise ChromeNotFound(
                f"{ENV_VAR}={env} is not an executable file. Point it at a Chromium / "
                f"headless-shell binary, or unset it to use the newest Playwright install."
            )
        return str(p)
    root = browsers_root()
    for prefix, exes in _KINDS:
        builds = _installed(root, prefix, exes)
        if builds:
            return str(max(builds)[1])
    raise ChromeNotFound(
        f"No Chromium found: {ENV_VAR} is unset and {root} has no "
        f"chromium_headless_shell-<rev> or chromium-<rev> build with an executable. "
        f"Run `python3 -m playwright install chromium` (or set {ENV_VAR})."
    )


def main():
    try:
        print(resolve_chrome())
    except ChromeNotFound as e:
        print(f"chrome_resolver: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
