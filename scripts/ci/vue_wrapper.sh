#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Catches: @nitro-xml/vue drifting from the wrapper contract, exceeding its 3.5 KB
# brotli budget, or shipping a broken tarball; then the Vite+Vue open/edit/save e2e.
# Called from react_e2e.sh (roundtrip job). Never publishes.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$PWD
PKG=packages/nitro-xml-vue
( cd "$PKG" && npm install --no-fund --no-audit && npm test )
node --input-type=module - "$PKG/dist" <<'JS'
import { readdirSync, readFileSync } from "node:fs";
import { brotliCompressSync } from "node:zlib";
const dir = process.argv[2], LIMIT = 3584; // 3 KB until the extension API props, events and handle methods (#557) added ~0.55 KB
let total = 0;
for (const f of readdirSync(dir).filter((f) => f.endsWith(".js"))) total += brotliCompressSync(readFileSync(`${dir}/${f}`)).length;
console.log(`vue-wrapper: dist brotli ${total} B / ${LIMIT} B`);
if (total >= LIMIT) { console.error("vue-wrapper: over the 3.5 KB brotli budget"); process.exit(1); }
JS
( cd "$PKG" && npm pack --dry-run )
EXAMPLE="$ROOT/examples/vite-vue"
mkdir -p "$EXAMPLE/public/fixtures"
cp fixtures/generated/xlsx/cells_1k.xlsx fixtures/generated/docx/pages_10.docx fixtures/generated/pptx/slides_10.pptx "$EXAMPLE/public/fixtures/"
( cd "$EXAMPLE" && npm install --no-fund --no-audit && npm run test:e2e:install && npm run test:e2e -- --reporter=line )
echo "vue-wrapper: PASS"
