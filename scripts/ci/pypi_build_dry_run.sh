#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# PyPI dry run: build the wheel, check its name/version/metadata against VERSION, run the Python tests.
# Never uploads: there is no `twine upload` / `maturin publish` anywhere in this script.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PY="$ROOT/python"
VERSION="$(tr -d '[:space:]' < "$ROOT/VERSION")"

if ! command -v maturin >/dev/null 2>&1; then
  python3 -m pip install --user 'maturin>=1.4,<2.0' 'pytest>=7.0'
  export PATH="${HOME}/.local/bin:${PATH}"
fi

# test_read_api.py streams the on-demand (gitignored) cells_1m fixture.
python3 "$ROOT/fixtures/gen/generate.py" --id gen-xlsx-cells-1m

cd "$PY"
VENV="$PY/.venv"
if [[ ! -d "$VENV" ]]; then
  python3 -m venv "$VENV"
  "$VENV/bin/pip" install 'maturin>=1.4,<2.0' 'pytest>=7.0'
fi
# shellcheck source=/dev/null
source "$VENV/bin/activate"

WHEELS="$(mktemp -d)"
trap 'rm -rf "$WHEELS"' EXIT
maturin build --release --out "$WHEELS"
python3 - "$WHEELS" "$VERSION" <<'PY'
import sys, zipfile, pathlib
wheels, version = pathlib.Path(sys.argv[1]), sys.argv[2]
found = sorted(wheels.glob("*.whl"))
assert len(found) == 1, f"expected one wheel, got {[w.name for w in found]}"
assert found[0].name.startswith(f"nitro_xml-{version}-"), f"wheel {found[0].name} does not match VERSION {version}"
with zipfile.ZipFile(found[0]) as z:
    meta = next(n for n in z.namelist() if n.endswith(".dist-info/METADATA"))
    text = z.read(meta).decode()
    assert f"\nVersion: {version}\n" in text, "METADATA version differs from VERSION"
    assert "\nName: nitro-xml\n" in text, "METADATA name"
    assert "License" in text, "METADATA has no licence"
    body = text.split("\n\n", 1)[1] if "\n\n" in text else ""
    assert body.strip(), "METADATA has no README description"
    assert any(n.startswith("nitro_xml/_native") for n in z.namelist()), "wheel lacks the native module"
print(f"pypi_build_dry_run: {found[0].name} ok")
PY
maturin develop --release
pytest
