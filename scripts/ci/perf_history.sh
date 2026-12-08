#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# History + regression gate (#8). Called by perf.sh. Usage: perf_history.sh gate|record <out_dir>
#   gate   PR: measure S/M at 1x, compare to the last 5 main entries (perf-data branch), never append.
#   record main/nightly/dispatch: measure S, then M (1x and 4x), then L (1x only). After each size
#          pass, append that size's rows and commit+push them to the perf-data branch, so a 6 h job
#          kill still leaves completed sizes published (#1057). L at 4x is not recorded.
# Env: PERF_HISTORY_FIXTURES (gate default xlsx-S,xlsx-M,docx-S,docx-M,pptx-S,pptx-M), PERF_ITER,
#      PERF_TIMEOUT_MS (1x, default 120000),
#      record only: PERF_HISTORY_S_FIXTURES, PERF_HISTORY_M_FIXTURES, PERF_HISTORY_L_FIXTURES,
#      PERF_ITER_L (10), PERF_L_TIMEOUT_MS (360000), PERF_LARGE=0 (skip the large-file track),
#      PERF_LABELS / PR_BODY (override, see perf/gate.mjs).
# Test hooks (scripts/ci/test_perf_history_incremental.sh): PERF_SKIP_INSTALL, PERF_RUN (replaces
# run.mjs), PERF_DATA_REMOTE (git URL/path to push perf-data), PERF_HISTORY_STOP_AFTER=S|M|L|large
# (exit after that pass is published, simulating a job kill).
# Never edits .github/workflows/.
set -euo pipefail
cd "$(dirname "$0")/../.."
mode="$1"; OUT="$2"
FIX="${PERF_HISTORY_FIXTURES:-xlsx-S,xlsx-M,docx-S,docx-M,pptx-S,pptx-M}"
HIST="$OUT/history.jsonl"
ROOT=$PWD

# History lives on the perf-data branch (main stays clean); fall back to the seeded copy on this branch.
PERF_DATA_REF=refs/remotes/perf-data-push/perf-data
REMOTE="${PERF_DATA_REMOTE:-origin}"
if git fetch --no-tags --depth=1 "$REMOTE" +refs/heads/perf-data:"$PERF_DATA_REF" 2>/dev/null \
   && git show "$PERF_DATA_REF":perf/history.jsonl >"$HIST" 2>/dev/null; then
  echo "perf_history: history from $REMOTE/perf-data ($(wc -l <"$HIST") lines)"
else
  cp perf/history.jsonl "$HIST"
  echo "perf_history: no perf-data branch yet; using committed perf/history.jsonl"
fi

if [ -z "${PERF_SKIP_INSTALL:-}" ]; then
  (cd perf && npm ci --silent)
  # run.mjs launches Playwright's chromium channel; install the build matching perf/'s pinned playwright-core
  # (other jobs install via parity/visual's Playwright, which may pin a different chromium revision).
  echo "perf_history: installing Playwright chromium"
  ( cd perf && npx --no-install playwright-core install --with-deps chromium ) \
    || ( cd perf && npx --no-install playwright-core install chromium )
  # run.mjs needs perf/dist/ts/*.js (upstream TS bundles); build them once (bun is installed by perf.sh).
  export PATH="$HOME/.bun/bin:$PATH"
  if [ ! -f perf/dist/ts/xlsx.js ] || [ ! -f perf/dist/ts/docx.js ] || [ ! -f perf/dist/ts/pptx.js ]; then
    git submodule update --init --depth 1 upstream
    node perf/build-ts.mjs
  fi
fi

RUNS="$OUT/runs.jsonl"; : >"$RUNS"
CURRENT_RUNS="$RUNS"
# Large-file track (gate: smoke sizes, informational; record: full sizes, appended to history). PERF_LARGE=0 skips it.
if [ "${PERF_LARGE:-1}" = 1 ]; then
  bash scripts/ci/perf_large.sh "$mode" "$OUT"
  [ -f "$OUT/large/large.jsonl" ] && cat "$OUT/large/large.jsonl" >>"$RUNS"
fi
# Per-load harness timeout (run.mjs --timeout): how long Playwright waits for window.__perf.done on
# one page load. It is not a nitro-xml pass/fail limit and does not change gate.mjs, budgets.json,
# or perf_beats_ts.sh thresholds (#1057). 120 s at 1x, scaled by the CPU throttle (a 4x-throttled
# load takes ~4x as long).
PERF_TIMEOUT_MS="${PERF_TIMEOUT_MS:-120000}"
pass() { # pass <fixtures> <throttle> <cold|warm> <iterations> <timeout ms> <tag>
  local outj="$OUT/run-$3-$2$6.json"
  if [ -n "${PERF_RUN:-}" ]; then
    bash "$PERF_RUN" --fixtures "$1" --cpu-throttle "$2" --mode "$3" --iterations "$4" --out "$outj"
  else
    node perf/run.mjs --engine ts,wasm --mode "$3" --cpu-throttle "$2" --fixtures "$1" \
      --iterations "$4" --timeout "$5" --out "$outj"
  fi
  cat "${outj%.json}.jsonl" >>"$CURRENT_RUNS"
}

# Append $2 (new run jsonl) onto the tip of $REMOTE's perf-data branch and push.
# On a rejected non-fast-forward, fetch and rebase that branch only (replay this pass's rows on
# top of the remote history.jsonl). Never force-push. The perf-record job already has
# permissions: contents: write; this script pushes with the checkout token. No workflow edit.
publish_perf_data() {
  local label=$1 new_runs=$2
  if [ ! -s "$new_runs" ]; then
    echo "perf_history: $label: no rows to publish"
    return 0
  fi

  local short tmp wt branch
  short=$(git rev-parse --short HEAD)
  tmp=$(mktemp -d)
  wt="$tmp/wt"
  branch="perf-data-push-$$-$label"
  cleanup_pd() {
    git worktree remove --force "$wt" 2>/dev/null || true
    git branch -D "$branch" 2>/dev/null || true
    rm -rf "$tmp"
  }
  trap 'cleanup_pd' RETURN

  local can_push=0
  if [ -n "${GITHUB_ACTIONS:-}" ] || [ -n "${PERF_DATA_REMOTE:-}" ]; then
    can_push=1
  fi
  if [ "$can_push" -eq 0 ]; then
    node "$ROOT/perf/history-append.mjs" --from "$new_runs" --history "$HIST" --branch main ${GITHUB_RUN_ID:+--ci-job "$GITHUB_RUN_ID"}
    echo "perf_history: $label appended to $HIST ($(wc -l <"$HIST") lines); no remote configured, skip push"
    return 0
  fi

  append_on() { # append_on <base-history>  -> writes $HIST (no-op copy if base is already $HIST)
    local base=$1
    if [ -n "$base" ] && [ -s "$base" ] && [ "$base" -ef "$HIST" ]; then
      :
    elif [ -n "$base" ] && [ -s "$base" ]; then
      cp "$base" "$HIST"
    else
      cp "$ROOT/perf/history.jsonl" "$HIST"
    fi
    node "$ROOT/perf/history-append.mjs" --from "$new_runs" --history "$HIST" --branch main ${GITHUB_RUN_ID:+--ci-job "$GITHUB_RUN_ID"}
  }

  fetch_pd() {
    git fetch --no-tags "$REMOTE" +refs/heads/perf-data:"$PERF_DATA_REF" 2>/dev/null
  }

  if fetch_pd; then
    git worktree add -b "$branch" "$wt" "$PERF_DATA_REF" >/dev/null
  else
    git worktree add --detach "$wt" HEAD >/dev/null
    git -C "$wt" checkout --orphan "$branch" >/dev/null
    git -C "$wt" rm -rfq . 2>/dev/null || true
  fi

  mkdir -p "$wt/perf"
  if [ -f "$wt/perf/history.jsonl" ]; then
    append_on "$wt/perf/history.jsonl"
  else
    append_on "$HIST"
  fi
  cp "$HIST" "$wt/perf/history.jsonl"
  git -C "$wt" add -f perf/history.jsonl
  if git -C "$wt" diff --cached --quiet; then
    echo "perf_history: $label history unchanged, nothing to record"
    return 0
  fi
  git -C "$wt" -c user.name=perf-bot -c user.email=perf-bot@users.noreply.github.com \
    commit -qm "perf: record $short ($label)"

  local attempt=1 max=6
  while true; do
    if git -C "$wt" push "$REMOTE" "HEAD:refs/heads/perf-data"; then
      echo "perf_history: published $label to $REMOTE/perf-data ($(wc -l <"$HIST") lines, attempt $attempt)"
      return 0
    fi
    echo "perf_history: non-fast-forward pushing $label (attempt $attempt); fetch + rebase of perf-data only"
    if ! fetch_pd; then
      echo "perf_history: fetch of $REMOTE/perf-data failed during retry" >&2
      return 1
    fi
    if ! git -C "$wt" rebase "$PERF_DATA_REF"; then
      # history.jsonl almost always conflicts. Take the remote file and replay this pass's rows.
      if git -C "$wt" show "$PERF_DATA_REF:perf/history.jsonl" >"$tmp/theirs.jsonl" 2>/dev/null; then
        append_on "$tmp/theirs.jsonl"
      else
        append_on "$ROOT/perf/history.jsonl"
      fi
      mkdir -p "$wt/perf"
      cp "$HIST" "$wt/perf/history.jsonl"
      git -C "$wt" add -f perf/history.jsonl
      GIT_EDITOR=true git -C "$wt" -c core.editor=true rebase --continue
    fi
    attempt=$((attempt + 1))
    if [ "$attempt" -gt "$max" ]; then
      echo "perf_history: giving up pushing $label after $max attempts (never force-pushed)" >&2
      return 1
    fi
  done
}

if [ "$mode" = gate ]; then
  throttles=(1)
  for t in "${throttles[@]}"; do
    for m in cold warm; do
      pass "$FIX" "$t" "$m" "${PERF_ITER:-$([ "$m" = cold ] && echo 10 || echo 20)}" $((PERF_TIMEOUT_MS * t)) ""
    done
  done
  node perf/history-append.mjs --from "$RUNS" --history "$OUT/current.jsonl" --branch "${GITHUB_HEAD_REF:-pr}" --ci-job "${GITHUB_RUN_ID:-}"
  node perf/gate.mjs --current "$OUT/current.jsonl" --history "$HIST" --summary "$OUT/gate.md" --override-out "$OUT/override.json" \
    && rc=0 || rc=$?
  [ -n "${GITHUB_STEP_SUMMARY:-}" ] && cat "$OUT/gate.md" >>"$GITHUB_STEP_SUMMARY"
  exit "$rc"
fi

# record: publish after each completed size pass (large, S, M, then L) so a 6 h job kill
# still leaves finished sizes on perf-data. L at 4x is not recorded (~4 h) and must render
# as "not yet measured". Runtime estimate stays under 6 h: wasm+beats+playwright+large 0.5–0.7 h;
# S/M 1x ~0.4 h; S/M 4x 1.4–1.7 h; L 1x 2.2–2.6 h; compare_wasm_ts ~0.5 h. Central 5.0–5.5 h, ceiling ~5.8 h.
if [ -f "$OUT/large/large.jsonl" ]; then
  publish_perf_data large "$OUT/large/large.jsonl"
  if [ "${PERF_HISTORY_STOP_AFTER:-}" = large ]; then
    echo "perf_history: simulated kill after large pass" >&2
    exit 1
  fi
fi

for size in S M; do
  case $size in
    S) size_fix="${PERF_HISTORY_S_FIXTURES:-xlsx-S,docx-S,pptx-S}" ;;
    M) size_fix="${PERF_HISTORY_M_FIXTURES:-xlsx-M,docx-M,pptx-M}" ;;
  esac
  CURRENT_RUNS="$OUT/runs-$size.jsonl"
  : >"$CURRENT_RUNS"
  for t in 1 4; do
    for m in cold warm; do
      pass "$size_fix" "$t" "$m" "${PERF_ITER:-$([ "$m" = cold ] && echo 10 || echo 20)}" $((PERF_TIMEOUT_MS * t)) "-$size"
    done
  done
  cat "$CURRENT_RUNS" >>"$RUNS"
  publish_perf_data "$size" "$CURRENT_RUNS"
  if [ "${PERF_HISTORY_STOP_AFTER:-}" = "$size" ]; then
    echo "perf_history: simulated kill after $size pass; completed sizes are on perf-data" >&2
    exit 1
  fi
done

# L at 1x only, 10 cold + 10 warm, symmetric TS/WASM, same host and fixture bytes (#1057).
LFIX="${PERF_HISTORY_L_FIXTURES:-xlsx-L,docx-L,pptx-L}"
CURRENT_RUNS="$OUT/runs-L.jsonl"
: >"$CURRENT_RUNS"
for m in cold warm; do
  pass "$LFIX" 1 "$m" "${PERF_ITER_L:-10}" "${PERF_L_TIMEOUT_MS:-360000}" "-L"
done
cat "$CURRENT_RUNS" >>"$RUNS"
publish_perf_data L "$CURRENT_RUNS"
if [ "${PERF_HISTORY_STOP_AFTER:-}" = L ]; then
  echo "perf_history: simulated kill after L pass" >&2
  exit 1
fi

if [ -n "${PERF_OVERRIDE_REASON:-}" ]; then
  echo "{\"type\":\"override\",\"commit\":\"$(git rev-parse HEAD)\",\"date\":\"$(date -u +%FT%TZ)\",\"reason\":\"$PERF_OVERRIDE_REASON\"}" >"$OUT/override.json"
  publish_perf_data override "$OUT/override.json"
fi
