#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# docx_load memory guard (issue #1148; finding in docs/fuzz-report-2026-11.md).
#
# Replays every docx_load fuzz corpus file once, each in a fresh process, with the real libFuzzer
# binary that cargo-fuzz builds (AddressSanitizer + SanitizerCoverage, release), and fails if any
# peaks at 1 GiB RSS or more, or if libFuzzer reports out-of-memory (its -rss_limit_mb=1024).
# The corpus is rs/fuzz/seed/docx_load/* plus fixtures/fuzz/docx/*; repeated-paragraphs-150k.docx
# must be present, so it cannot be quietly demoted.
#
# Why the libFuzzer binary and not a cargo test: a plain `-Zsanitizer=address` test build of the
# same loader peaks around 955 MiB on main, while the libFuzzer build peaks at 1026 MB and is
# killed by the 1 GiB limit. Only the libFuzzer binary reproduces the finding.
#
# Needs: nightly toolchain, cargo-fuzz, a C++ compiler (libfuzzer-sys).
# Agents never edit .github/workflows/; ask Jared to wire this script into a job.
# Heavy: callers on the shared box run it under `flock /tmp/nitro-heavy.lock`.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
FUZZ_DIR="$ROOT/rs/fuzz"
LIMIT_MB=1024
MUST_INCLUDE="repeated-paragraphs-150k.docx"

command -v cargo-fuzz >/dev/null 2>&1 || { echo "cargo-fuzz not installed; install with: cargo install cargo-fuzz"; exit 1; }
command -v c++ >/dev/null 2>&1 || { echo "a C++ compiler (c++) is required to build libfuzzer-sys"; exit 1; }

FILES=()
for dir in "$FUZZ_DIR/seed/docx_load" "$ROOT/fixtures/fuzz/docx"; do
  [[ -d "$dir" ]] || { echo "missing corpus dir: $dir"; exit 1; }
  while IFS= read -r f; do FILES+=("$f"); done < <(find "$dir" -maxdepth 1 -type f | sort)
done
found=0
for f in "${FILES[@]}"; do [[ "$(basename "$f")" == "$MUST_INCLUDE" ]] && found=1; done
[[ $found == 1 ]] || { echo "$MUST_INCLUDE must stay in the docx_load guard corpus"; exit 1; }

echo "## docx_load RSS guard (libFuzzer + ASAN, limit ${LIMIT_MB} MB)"
(cd "$FUZZ_DIR" && cargo fuzz build --features libfuzzer docx_load)
BIN="$FUZZ_DIR/target/x86_64-unknown-linux-gnu/release/docx_load"
[[ -x "$BIN" ]] || { echo "libFuzzer binary not found: $BIN"; exit 1; }

worst=0; worst_name=""; over=()
for f in "${FILES[@]}"; do
  name="$(basename "$f")"
  set +e
  out="$("$BIN" -runs=0 -rss_limit_mb="$LIMIT_MB" -print_final_stats=1 "$f" 2>&1)"
  rc=$?
  set -e
  peak="$(printf '%s\n' "$out" | sed -n 's/^stat::peak_rss_mb:[[:space:]]*\([0-9][0-9]*\).*/\1/p' | tail -1)"
  if [[ -z "$peak" ]]; then
    echo "no peak_rss_mb reported for $name (exit $rc):"
    printf '%s\n' "$out" | tail -20
    exit 1
  fi
  oom=0
  printf '%s\n' "$out" | grep -q 'out-of-memory' && oom=1
  printf 'docx_load peak RSS %6s MB  %s%s\n' "$peak" "$name" "$([[ $oom == 1 ]] && echo '  (libFuzzer out-of-memory)')"
  if (( peak > worst )); then worst=$peak; worst_name=$name; fi
  if (( peak >= LIMIT_MB )) || [[ $oom == 1 ]]; then
    over+=("$name: ${peak} MB")
  elif (( rc != 0 )); then
    # A crash / timeout that is not an OOM is still a failure; never swallow it.
    echo "libFuzzer exited $rc on $name:"
    printf '%s\n' "$out" | tail -20
    exit 1
  fi
done

echo "docx_load max peak RSS ${worst} MB (${worst_name}) over ${#FILES[@]} files, limit ${LIMIT_MB} MB"
if (( ${#over[@]} > 0 )); then
  echo "FAIL: docx_load peak RSS must stay under 1 GiB; over the limit: ${over[*]}"
  exit 1
fi
echo "PASS: docx_load corpus max RSS under 1 GiB"
