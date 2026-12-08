#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# docx_load memory guard (fuzz finding in docs/fuzz-report-2026-11.md): load every docx_load
# fuzz corpus file in a fresh process under AddressSanitizer and fail if any peaks at 1 GiB RSS or
# more (libFuzzer's -rss_limit_mb=1024). Runs the test
# rs/crates/nitro-xml-docx/tests/docx_load_rss_guard.rs, which also runs natively in `cargo test`.
# Agents never edit .github/workflows/; ask Jared to wire this script into a job.
# Heavy: callers on the shared box run it under `flock /tmp/nitro-heavy.lock`.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT/rs"

if ! rustup toolchain list | grep -q '^nightly'; then
  echo "nightly toolchain required for -Zsanitizer=address"
  exit 1
fi

TARGET="$(rustc +nightly -vV | sed -n 's/^host: //p')"
export RUSTFLAGS="${RUSTFLAGS:-} -Zsanitizer=address"
# The test measures RSS itself; leak detection would only add noise to a process that exits.
export ASAN_OPTIONS="${ASAN_OPTIONS:-detect_leaks=0}"
# Separate target dir: ASAN and normal builds must not share artifacts.
export CARGO_TARGET_DIR="${DOCX_RSS_GUARD_TARGET_DIR:-$ROOT/rs/target/asan-rss-guard}"

echo "## docx_load RSS guard (ASAN, limit 1024 MiB)"
cargo +nightly test -p nitro-xml-docx --test docx_load_rss_guard --target "$TARGET" \
  -- --nocapture --test-threads=1
