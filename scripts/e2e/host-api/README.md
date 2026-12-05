<!-- SPDX-License-Identifier: MIT -->

# Host API browser checks

Run browser installation with the same Python environment that runs the check.
For example, on the shared batch box:

```sh
/workspace/pw-venv/bin/python -m playwright install chromium --only-shell
flock /tmp/nitro-heavy.lock /workspace/pw-venv/bin/python scripts/e2e/host-api/xlsx_sheet_tabs.py
```

The sheet-tab check assembles `_site` from this checkout, including an existing
`packages/nitro-xml/pkg` WASM build. If that build is missing, build it first:

```sh
export CARGO_TARGET_DIR=/workspace/nitro-xml-work/.shared-target
flock /tmp/nitro-heavy.lock bash scripts/build-wasm.sh --dev
```

`xlsx_sheet_tabs.py` accepts `HOST_API_CHROME` as an explicit browser executable.
Without that override it uses the box-local shell from `common.py` if present,
then falls back to the browser installed for its Playwright version. Installing
browsers through a different Python or Node Playwright version does not necessarily
satisfy that fallback: each version expects a particular browser revision.
Repeat the installation after upgrading the batch Python Playwright package.

For #960, `BrowserType.launch: Executable doesn't exist` occurred before any
sheet-tab assertions ran. Install the matching browser or set `HOST_API_CHROME`
to an installed compatible executable; keep browser-launch failures fatal and
rerun the acceptance check. A launch failure alone is not evidence of a rendering
regression.
