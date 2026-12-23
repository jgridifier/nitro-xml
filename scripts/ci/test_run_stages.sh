#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Test for scripts/ci/lib/run-stages.sh (#1319): sharding, visible retries, run-all-then-fail.
# Catches: a flaky stage reported as a plain pass, a failed stage hidden by a retry, a red
# stage stopping the rest of the shard, or a shard that runs stages of another shard.
set -euo pipefail
cd "$(dirname "$0")/../.."
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
unset GITHUB_STEP_SUMMARY STAGE_SHARD STAGE_RETRIES STAGE_RESULTS STAGE_LABEL
fail() { echo "FAIL: $*" >&2; exit 1; }

mk() { printf '#!/usr/bin/env bash\nset -euo pipefail\necho "ran %s" >> "%s/log"\n%s\n' "$1" "$T" "$2" > "$T/$1.sh"; }
mk 10-ok 'exit 0'
# Fails on its first run only: a flake.
mk 20-flaky "if [ ! -f \"$T/flaked\" ]; then touch \"$T/flaked\"; exit 1; fi"
mk 30-broken 'exit 3'
mk 40-ok 'exit 0'
stages=("$T"/10-ok.sh "$T"/20-flaky.sh "$T"/30-broken.sh "$T"/40-ok.sh)
run() { bash scripts/ci/lib/run-stages.sh "${stages[@]}" >"$T/out" 2>&1; }

# 1. Default (all stages, one retry): the broken stage fails the run, the flake is FLAKY,
#    and the stage after the broken one still runs.
: > "$T/log"; rm -f "$T/flaked"
if STAGE_RESULTS="$T/r.json" GITHUB_STEP_SUMMARY="$T/sum.md" run; then fail "a broken stage passed the run"; fi
grep -q 'ran 40-ok' "$T/log" || fail "the stage after a failure did not run"
[ "$(grep -c 'ran 30-broken' "$T/log")" -eq 2 ] || fail "broken stage not retried exactly once"
python3 - "$T/r.json" <<'PY' || fail "results JSON wrong"
import json, sys
r = {s["name"]: s for s in json.load(open(sys.argv[1]))["stages"]}
assert r["10-ok"]["status"] == "pass" and r["10-ok"]["attempts"] == 1, r
assert r["20-flaky"]["status"] == "flaky" and r["20-flaky"]["attempts"] == 2, r
assert r["30-broken"]["status"] == "fail" and r["30-broken"]["attempts"] == 2, r
assert r["40-ok"]["status"] == "pass", r
PY
grep -q '| 20-flaky | FLAKY | 2 |' "$T/sum.md" || fail "flaky stage missing from the step summary"
grep -q '| 30-broken | FAIL | 2 |' "$T/sum.md" || fail "failed stage missing from the step summary"
grep -q '10-ok' "$T/sum.md" && fail "passing stage listed in the summary table"

# 2. Negative control: with no retries the flake is a failure, not hidden.
: > "$T/log"; rm -f "$T/flaked"
stages=("$T"/10-ok.sh "$T"/20-flaky.sh)
if STAGE_RETRIES=0 STAGE_RESULTS="$T/r0.json" run; then fail "with no retries a failing stage passed"; fi
grep -q '"name":"20-flaky","status":"fail","attempts":1' "$T/r0.json" || fail "no-retry flake not a fail"

# 3. A clean set passes and reports no table.
stages=("$T"/10-ok.sh "$T"/40-ok.sh)
GITHUB_STEP_SUMMARY="$T/sum2.md" run || fail "clean stages failed the run"
grep -q '2 passed, 0 flaky, 0 failed' "$T/out" || fail "clean run counts wrong"
grep -q '^| Stage' "$T/sum2.md" && fail "clean run printed a table"

# 4. Shards split the list round-robin, with no stage in two shards and none dropped.
stages=("$T"/10-ok.sh "$T"/20-flaky.sh "$T"/30-broken.sh "$T"/40-ok.sh)
: > "$T/log"; touch "$T/flaked"
: > "$T/log"
STAGE_SHARD=2/2 run || fail "shard 2/2 (20-flaky after its flake, 40-ok) failed"
[ "$(sort "$T/log" | tr '\n' ' ')" = "ran 20-flaky ran 40-ok " ] || fail "shard 2/2 ran $(cat "$T/log")"
: > "$T/log"
if STAGE_SHARD=1/2 run; then fail "shard 1/2 holds 30-broken and passed"; fi
[ "$(sort -u "$T/log" | tr '\n' ' ')" = "ran 10-ok ran 30-broken " ] || fail "shard 1/2 ran $(cat "$T/log")"

# 5. A bad shard spec is refused, not treated as "run everything".
for bad in 0/2 3/2 2 a/b 1/0; do
  if STAGE_SHARD=$bad run; then fail "shard '$bad' accepted"; fi
  grep -q 'STAGE_SHARD must be' "$T/out" || fail "shard '$bad' gave no reason"
done

echo "test_run_stages: OK"
