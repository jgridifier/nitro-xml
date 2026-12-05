#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Catches: npm package exports / React binding regressing SSR safety or the
# eager loader brotli ceiling (must stay ≤ 17408 B).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"

# Catches: package.json dropping ESM exports or provenance publishConfig.
node --input-type=module -e '
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
const pkg = JSON.parse(readFileSync("packages/nitro-xml/package.json","utf8"));
assert.equal(pkg.type, "module");
assert.ok(pkg.exports["."]);
assert.ok(pkg.exports["./loader"]);
assert.ok(pkg.exports["./wasm"]);
assert.equal(pkg.publishConfig?.provenance, true);
const react = JSON.parse(readFileSync("packages/nitro-xml-react/package.json","utf8"));
assert.equal(react.name, "@nitro-xml/react");
assert.equal(react.version, pkg.version);
assert.equal(react.dependencies["nitro-xml"], `^${pkg.version}`);
assert.equal(react.sideEffects, false);
'

cd "$ROOT/packages/nitro-xml-react"
npm run test

# Catches: loader host-API types regressing (#681) — the strict-TS fixture in
# loader/test must type-check (tsc comes from the workspace root install,
# hoisted from @nitro-xml/react's typescript devDependency).
(cd "$ROOT/packages/nitro-xml" && npm run test:types)

# Catches: save receiver / signed webhook helper regressions (#757): 413/422/atomic write/signature.
(cd "$ROOT/packages/nitro-xml-node" && npm install --no-fund --no-audit && npm test)

cd "$ROOT"
bash scripts/ci/bundle_budget.sh

echo "test_npm_react_package: ok"
