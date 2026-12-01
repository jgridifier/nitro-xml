#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Public scoreboard parse race (#40) vs upstream TS and pinned competitors, with equivalence checks.
# Builds the harness, runs the race on this runner and posts the per-format/tier table (wins and
# losses alike) to the job summary. Result JSON goes to $SCOREBOARD_OUT (default /tmp) and is
# never written over the committed docs/scoreboard/data/parse-latest.json. The render and
# open-edit-save races are tracked in #41 / #42's successors.
# Needs system Google Chrome (ubuntu-latest has it); override with CHROME_PATH.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$PWD
export PATH="$HOME/.cargo/bin:$HOME/.bun/bin:$PATH"

if ! command -v bun >/dev/null 2>&1; then
  curl -fsSL https://bun.sh/install | bash
  export PATH="$HOME/.bun/bin:$PATH"
fi
rustup toolchain install --no-self-update >/dev/null
# shellcheck source=ensure-upstream-oracle.sh
source "$ROOT/scripts/ci/ensure-upstream-oracle.sh" "$ROOT"

OUT="${SCOREBOARD_OUT:-/tmp/scoreboard-$(git rev-parse --short HEAD)}"
mkdir -p "$OUT"
cd perf/scoreboard
npm ci
bash adapters/rust/build.sh
node build.mjs
node run.mjs --runs="${SCOREBOARD_RUNS:-7}" --out="$OUT/parse.json"
node ci-summary.mjs "$OUT/parse.json" | tee "$OUT/summary.md"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then cat "$OUT/summary.md" >> "$GITHUB_STEP_SUMMARY"; fi
