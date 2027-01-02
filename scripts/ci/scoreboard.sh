#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Public scoreboard races vs the upstream TS engine and pinned competitors, with equivalence checks
# (job: scoreboard; method: docs/scoreboard-method.md; harness: perf/scoreboard/).
# Builds the competitor shims and bundles, runs the parse race into a temp file (the committed
# docs/scoreboard/data/ is only refreshed by a deliberate local run), prints every win and loss to the
# job summary, and fails if Nitro XML or the upstream reference errors, or Nitro XML's output differs from upstream's.
# Speed itself is gated by perf.sh / perf_beats_ts.sh, not here.
# Agents never edit .github/workflows/. Branch protection: ask Jared to require `scoreboard`.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$PWD

# shellcheck source=versions.env
. scripts/ci/versions.env
export PATH="$HOME/.cargo/bin:$HOME/.bun/bin:$PATH"

OUT="${SCOREBOARD_OUT:-/tmp/scoreboard-$(git rev-parse --short HEAD)}"
mkdir -p "$OUT"
SUMMARY="${GITHUB_STEP_SUMMARY:-$OUT/summary.md}"

git submodule update --init upstream
if ! command -v bun >/dev/null 2>&1; then
  . "$(dirname "${BASH_SOURCE[0]}")/lib/install-bun.sh"
  export PATH="$HOME/.bun/bin:$PATH"
fi
(cd upstream && bun install && bun run build)

cd perf/scoreboard
npm ci
bash adapters/rust/build.sh
node build.mjs
node run.mjs --runs="${SCOREBOARD_RUNS:-7}" --warmup="${SCOREBOARD_WARMUP:-2}" --out="$OUT/parse.json"

# The size tiers (S to XL, generated here), in the same Chrome and then headless in Node, which also measures peak
# memory. About 15 minutes, so only on a run started by hand, or with SCOREBOARD_TIERS=1.
if [ "${SCOREBOARD_TIERS:-}" = 1 ] || [ "${GITHUB_EVENT_NAME:-}" = workflow_dispatch ]; then
  (cd "$ROOT" && python3 fixtures/gen/generate.py --all >/dev/null)
  node run.mjs --corpus=tiers --out="$OUT/parse-tiers.json"
  node node-run.mjs --corpus=tiers --out="$OUT/node-tiers.json"
  # The job keeps no artifacts: the result files go to the log, to be published from there by hand
  # (node print-results.mjs --read <log> <dir> takes them out again).
  node print-results.mjs "$OUT/parse.json" "$OUT/parse-tiers.json" "$OUT/node-tiers.json"
fi

node check.mjs "$OUT/parse.json" "$SUMMARY"
