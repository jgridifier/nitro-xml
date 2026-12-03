#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Catches: npm artifacts that work via repository aliases but fail in a real consumer.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$PWD
WORK=$(mktemp -d /tmp/nitro-consumer.XXXXXX)
trap 'rm -rf "$WORK"' EXIT
export NITRO_CONSUMER_OUT="${NITRO_CONSUMER_OUT:-$ROOT/out/consumer-smoke}"
# @nitro-xml/node (#740): headless WASM build, then the path-source tests on the on-demand cells_1m fixture.
python3 fixtures/gen/generate.py --id gen-xlsx-cells-1m
bash scripts/build-wasm.sh --node
(cd packages/nitro-xml-node && node --test test/*.test.mjs)
mkdir -p "$NITRO_CONSUMER_OUT" "$WORK/app/public/fixtures" "$WORK/packs"
bash scripts/ci/test_check_publish_names.sh
node scripts/ci/npm_pack_check.mjs "$NITRO_CONSUMER_OUT"
(cd packages/nitro-xml && npm pack --pack-destination "$WORK/packs" --json > "$WORK/core-pack.json")
(cd packages/nitro-xml-react && npm pack --pack-destination "$WORK/packs" --json > "$WORK/react-pack.json")
# Tarball names come from npm pack's own JSON so they track the package version.
CORE_TGZ=$(node -e 'console.log(JSON.parse(require("fs").readFileSync(process.argv[1]))[0].filename)' "$WORK/core-pack.json")
REACT_TGZ=$(node -e 'console.log(JSON.parse(require("fs").readFileSync(process.argv[1]))[0].filename)' "$WORK/react-pack.json")
cp examples/consumer-smoke/* "$WORK/app/"
node scripts/ci/consumer_cases.mjs "$WORK/app" "$NITRO_CONSUMER_OUT"
(cd "$WORK/app" && npm install --no-fund --no-audit "$WORK/packs/$CORE_TGZ" "$WORK/packs/$REACT_TGZ" && npm run check:types && npm run build && npx playwright install chromium && npm test -- --max-failures=1)
( cd parity/edit && bun install )
bun scripts/ci/consumer_validate.mjs "$NITRO_CONSUMER_OUT"
echo "consumer-smoke: PASS (packed packages, production Vite, real React save, Open XML SDK + LibreOffice)"
