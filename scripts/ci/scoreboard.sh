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
node ci-summary.mjs "$OUT/parse.json" | tee -a "$SUMMARY"
node check.mjs "$OUT/parse.json" "$SUMMARY"
