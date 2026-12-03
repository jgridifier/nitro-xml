#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Catches: npm artifacts that work via repository aliases but fail in a real consumer.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$PWD
WORK=$(mktemp -d /tmp/nitro-consumer.XXXXXX)
trap 'rm -rf "$WORK"' EXIT
export NITRO_CONSUMER_OUT="${NITRO_CONSUMER_OUT:-$ROOT/out/consumer-smoke}"
mkdir -p "$NITRO_CONSUMER_OUT" "$WORK/app/public/fixtures" "$WORK/packs"
( cd packages/nitro-xml-angular && npm install --no-fund --no-audit && npm run build )
bash scripts/ci/test_check_publish_names.sh
node scripts/ci/npm_pack_check.mjs "$NITRO_CONSUMER_OUT"
(cd packages/nitro-xml && npm pack --pack-destination "$WORK/packs" --json > "$WORK/core-pack.json")
(cd packages/nitro-xml-react && npm pack --pack-destination "$WORK/packs" --json > "$WORK/react-pack.json")
(cd packages/nitro-xml-angular && npm pack --pack-destination "$WORK/packs" --json > "$WORK/angular-pack.json")
# Tarball names come from npm pack's own JSON so they track the package version.
CORE_TGZ=$(node -e 'console.log(JSON.parse(require("fs").readFileSync(process.argv[1]))[0].filename)' "$WORK/core-pack.json")
ANGULAR_TGZ=$(node -e 'console.log(JSON.parse(require("fs").readFileSync(process.argv[1]))[0].filename)' "$WORK/angular-pack.json")
REACT_TGZ=$(node -e 'console.log(JSON.parse(require("fs").readFileSync(process.argv[1]))[0].filename)' "$WORK/react-pack.json")
cp examples/consumer-smoke/* "$WORK/app/"
node scripts/ci/consumer_cases.mjs "$WORK/app" "$NITRO_CONSUMER_OUT"
(cd "$WORK/app" && npm install --no-fund --no-audit "$WORK/packs/$CORE_TGZ" "$WORK/packs/$REACT_TGZ" && npm run check:types && npm run build && npx playwright install chromium && npm test -- --max-failures=1)
# Angular consumer (#752): same cases, packed tarballs, production esbuild application build.
NG_OUT="$NITRO_CONSUMER_OUT/angular"
mkdir -p "$WORK/ng" "$NG_OUT"
cp -r "$NITRO_CONSUMER_OUT/originals" "$NITRO_CONSUMER_OUT/cases.json" "$NG_OUT/"
cp -r examples/angular/. "$WORK/ng/"
mkdir -p "$WORK/ng/public" && cp -r "$WORK/app/public/fixtures" "$WORK/ng/public/" && cp "$WORK/app/cases.json" "$WORK/ng/"
(cd "$WORK/ng" && npm pkg delete dependencies.nitro-xml 'dependencies.@nitro-xml/angular' && npm install --no-fund --no-audit "$WORK/packs/$CORE_TGZ" "$WORK/packs/$ANGULAR_TGZ" && npm run build && npx playwright install chromium && NITRO_CONSUMER_OUT="$NG_OUT" npm test -- --max-failures=1)
( cd parity/edit && bun install )
bun scripts/ci/consumer_validate.mjs "$NITRO_CONSUMER_OUT"
bun scripts/ci/consumer_validate.mjs "$NG_OUT"
echo "consumer-smoke: PASS (packed packages, production Vite + Angular builds, real React and Angular save, Open XML SDK + LibreOffice)"
