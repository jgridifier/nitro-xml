#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Lossless save gate (a): open→save canonical package compare, validator error
# subset, LibreOffice reopen (job: roundtrip). Issues #49 + #48.
#
# Definition of done: this script no longer prints NOT IMPLEMENTED.
# Ask Jared (or the Chief of Staff's gh login) to keep `roundtrip` in the
# branch-protection required checks. Agents never edit .github/workflows/.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib/skip-if-docs-only.sh"
cd "$(dirname "$0")/../.."
ROOT=$PWD

# shellcheck source=versions.env
. scripts/ci/versions.env
export PATH="$HOME/.cargo/bin:$HOME/.bun/bin:$PATH"
export NITRO_TOOLS_DIR="${NITRO_TOOLS_DIR:-$HOME/.nitro-tools}"
export NITRO_REQUIRE_VALIDATORS=1

if ! command -v bun >/dev/null 2>&1; then
  . "$(dirname "${BASH_SOURCE[0]}")/lib/install-bun.sh"
  export PATH="$HOME/.bun/bin:$PATH"
fi

echo "roundtrip: installing validators (#48)"
bash scripts/ci/setup-validators.sh
export PATH="${NITRO_TOOLS_DIR}/dotnet:$PATH"
export DOTNET_ROOT="${NITRO_TOOLS_DIR}/dotnet"

# Pinned upstream + ooxml-core dist (editor modules import the `ooxml-core` package name).
# shellcheck source=ensure-upstream-oracle.sh
. scripts/ci/ensure-upstream-oracle.sh "$ROOT"

echo "roundtrip: installing harness deps"
( cd parity/roundtrip && bun install )

echo "roundtrip: building Rust opc_noop_save + opc_touch_save (#65)"
( cd rs && cargo build --release -q -p nitro-xml-opc --example opc_noop_save --example opc_touch_save )

echo "roundtrip: C14N / rels / zip-cd unit tests"
( cd parity/roundtrip && bun test )

echo "roundtrip: loader noop-save, error-surfacing, and save-gate gap tests (#30/E1)"
node --test \
  "$ROOT/packages/nitro-xml/loader/test/save-noop.test.mjs" \
  "$ROOT/packages/nitro-xml/loader/test/save-gaps.test.mjs"
# One workspace install for both packages: a per-package `npm ci` replaces the shared root node_modules.
npm ci -w packages/nitro-xml-react -w packages/nitro-xml-node --no-fund --no-audit
( cd packages/nitro-xml-react && npm run build )
( cd packages/nitro-xml-node && npm run build )
node --test \
  "$ROOT/packages/nitro-xml-react/test/on-error.mjs" \
  "$ROOT/packages/nitro-xml-react/test/errors.mjs" \
  "$ROOT/packages/nitro-xml-react/test/parity.test.mjs"
echo "roundtrip: Angular wrapper parity, SSR and zoneless specs (#752)"
( cd packages/nitro-xml-angular && npm install --no-fund --no-audit && npm run build && node --test test/*.spec.ts )

echo "roundtrip: TS-vs-TS + Rust identity-shortcut + Open XML SDK + LibreOffice (#49 / #65 / #48)"
set +e
( cd parity/roundtrip && bun ./run.mjs --ci --engine both )
rc_identity=$?
set -e

echo "roundtrip: Rust touch-rebuild proof + negative control (#65)"
set +e
( cd parity/roundtrip && bun ./run.mjs --ci --mode touch --negative-control )
rc_touch=$?
set -e

{
  echo "## Round-trip gate (#49 / #65 / #48)"
  if [ -f parity/roundtrip/out/gate-summary.txt ]; then
    echo '### Identity (shortcut documented)'
    echo '```'
    cat parity/roundtrip/out/gate-summary.txt
    echo '```'
  fi
  if [ -f parity/roundtrip/out/touch-gate-summary.txt ]; then
    echo '### Touch-rebuild (real PackageWriter path)'
    echo '```'
    cat parity/roundtrip/out/touch-gate-summary.txt
    echo '```'
  fi
} > /tmp/roundtrip-gate-combined.txt

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  cat /tmp/roundtrip-gate-combined.txt >> "$GITHUB_STEP_SUMMARY"
fi
cat /tmp/roundtrip-gate-combined.txt

if [ "$rc_identity" -ne 0 ] || [ "$rc_touch" -ne 0 ]; then
  echo "roundtrip: FAIL (identity=$rc_identity touch=$rc_touch)" >&2
  exit 1
fi

echo "roundtrip: edit-type validator+LO coverage (one script per op type, #30 save-gate gap)"
( cd parity/edit && bun install )
set +e
( cd parity/edit && NITRO_REQUIRE_VALIDATORS=1 bun ./run.mjs --ci --one-per-op )
rc_edit_validity=$?
set -e
if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f parity/edit/out/gate-summary.txt ]; then
  {
    echo "## Edit-type validator+LO (one-per-op, save-gate #30)"
    echo '```'
    cat parity/edit/out/gate-summary.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$rc_edit_validity" -ne 0 ]; then
  echo "roundtrip: edit-type validator FAIL" >&2
  exit 1
fi

echo "roundtrip: running React embed save gate (react_e2e.sh)"
bash scripts/ci/react_e2e.sh

echo "roundtrip: named Blob host save (#756)"
bash scripts/build-wasm.sh
SAVE_PY="${HOST_API_PYTHON:-python3}"
if ! "$SAVE_PY" -c 'import playwright' >/dev/null 2>&1; then
  "$SAVE_PY" -m pip install playwright
fi
"$SAVE_PY" -m playwright install chromium
"$SAVE_PY" scripts/e2e/host-api/save_as.py 4568

echo "roundtrip: PASS"
exit 0
