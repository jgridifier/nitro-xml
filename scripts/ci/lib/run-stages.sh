#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Run a list of CI stage scripts with sharding and visible retries (#1319).
#
#   bash scripts/ci/lib/run-stages.sh STAGE.sh [STAGE.sh ...]
#
# Env:
#   STAGE_SHARD     "K/N": run only the stages whose 0-based position p has p % N == K-1.
#                   Default "1/1" (every stage). The list order is the caller's (sorted).
#   STAGE_RETRIES   Extra attempts after a failure (default 1). A stage that fails and then
#                   passes is reported as FLAKY, never silently as a pass.
#   STAGE_RESULTS   Path of a JSON file with one record per stage run on this shard
#                   (name, status pass|flaky|fail, attempts, seconds). Default: none.
#   STAGE_LABEL     Heading used in the step summary (default "Stages").
#   GITHUB_STEP_SUMMARY  When set, a table of flaky and failed stages is appended to it.
#
# Every stage on the shard runs, even after a failure, so one red run lists every broken
# stage instead of the first. Exit status: 1 if any stage failed all its attempts, else 0.
set -euo pipefail

shard="${STAGE_SHARD:-1/1}"
retries="${STAGE_RETRIES:-1}"
label="${STAGE_LABEL:-Stages}"
if ! [[ "$shard" =~ ^([0-9]+)/([0-9]+)$ ]] || [ "${BASH_REMATCH[2]}" -lt 1 ] \
  || [ "${BASH_REMATCH[1]}" -lt 1 ] || [ "${BASH_REMATCH[1]}" -gt "${BASH_REMATCH[2]}" ]; then
  echo "run-stages: STAGE_SHARD must be K/N with 1 <= K <= N, got '$shard'" >&2
  exit 2
fi
k="${BASH_REMATCH[1]}"
n="${BASH_REMATCH[2]}"
if ! [[ "$retries" =~ ^[0-9]+$ ]]; then
  echo "run-stages: STAGE_RETRIES must be a whole number, got '$retries'" >&2
  exit 2
fi

names=()
statuses=()
attempts_of=()
seconds_of=()
pos=0
for stage in "$@"; do
  p=$pos
  pos=$((pos + 1))
  [ $((p % n)) -eq $((k - 1)) ] || continue
  name="$(basename "$stage" .sh)"
  attempt=0
  status=fail
  start=$SECONDS
  while [ "$attempt" -le "$retries" ]; do
    attempt=$((attempt + 1))
    if [ "$attempt" -gt 1 ]; then
      echo "run-stages: $name failed; retry $((attempt - 1)) of $retries" >&2
    fi
    if bash "$stage"; then
      if [ "$attempt" -eq 1 ]; then status=pass; else status=flaky; fi
      break
    fi
  done
  names+=("$name")
  statuses+=("$status")
  attempts_of+=("$attempt")
  seconds_of+=($((SECONDS - start)))
  echo "run-stages: $name ${status^^} (attempts $attempt, $((SECONDS - start))s)"
done

failed=0
flaky=0
passed=0
for s in "${statuses[@]+"${statuses[@]}"}"; do
  case "$s" in
    fail) failed=$((failed + 1)) ;;
    flaky) flaky=$((flaky + 1)) ;;
    *) passed=$((passed + 1)) ;;
  esac
done
total=${#names[@]}
echo "run-stages: shard $k/$n ran $total stage(s): $passed passed, $flaky flaky, $failed failed"

if [ -n "${STAGE_RESULTS:-}" ]; then
  mkdir -p "$(dirname "$STAGE_RESULTS")"
  {
    printf '{"shard":"%s","retries":%s,"stages":[' "$k/$n" "$retries"
    for i in "${!names[@]}"; do
      [ "$i" -eq 0 ] || printf ','
      printf '{"name":"%s","status":"%s","attempts":%s,"seconds":%s}' \
        "${names[$i]}" "${statuses[$i]}" "${attempts_of[$i]}" "${seconds_of[$i]}"
    done
    printf ']}\n'
  } >"$STAGE_RESULTS"
fi

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo "## $label (shard $k/$n)"
    echo
    echo "$total stage(s): $passed passed, $flaky flaky (passed on a retry), $failed failed."
    if [ $((flaky + failed)) -gt 0 ]; then
      echo
      echo "| Stage | Result | Attempts | Seconds |"
      echo "|---|---|---|---|"
      for i in "${!names[@]}"; do
        case "${statuses[$i]}" in
          flaky | fail)
            echo "| ${names[$i]} | ${statuses[$i]^^} | ${attempts_of[$i]} | ${seconds_of[$i]} |"
            ;;
        esac
      done
    fi
  } >>"$GITHUB_STEP_SUMMARY"
fi

[ "$failed" -eq 0 ]
