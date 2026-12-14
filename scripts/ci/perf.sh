#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Perf track. Usage:
#   perf.sh gate   — PR job (perf-gate): S/M/L × xlsx/docx/pptx openDocument + peak mem
#   perf.sh record — main/nightly/dispatch (perf-record): same measurements, write JSON under
#                    /tmp (perf-data branch append + 4× CPU + XL remain TODO(#8))
#
# Every commit posts its numbers to the job summary. Default PERF_GATE_MODE=report so the
# job stays green while losses are still measured and shown; set PERF_GATE_MODE=enforce to
# fail on any non-excepted LOSS / TIE/LOSS (PRODUCT_SPEC §5 bar unchanged). Documented
# M1 known-loss cells (xlsx S + docx S/M peak_mem; Jared comment on #30) stay LOSS with
# numbers and do not fail enforce — see perf_beats_ts.sh.
#
# #8: after the WASM-beats-TS measurements, perf_history.sh runs the run.mjs harness, gates PRs
# against the last 5 main entries (perf/gate.mjs) and, on record, appends to perf-data.
# PERF_HISTORY=0 skips it. Agents never edit .github/workflows/.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib/skip-if-docs-only.sh"
cd "$(dirname "$0")/../.."
ROOT=$PWD

# shellcheck source=versions.env
. scripts/ci/versions.env
export PATH="$HOME/.cargo/bin:$HOME/.bun/bin:$PATH"

mode="${1:-gate}"
case "$mode" in gate|record) ;; *)
  echo "perf.sh: usage: perf.sh gate|record" >&2
  exit 2
esac

MODE="${PERF_GATE_MODE:-report}"
TIERS="${PERF_BEATS_TIERS:-S,M,L}"
SHA=$(git rev-parse HEAD)
SHORT=$(git rev-parse --short HEAD)
OUT_DIR="${PERF_OUT:-/tmp/perf-$mode-$SHORT}"
mkdir -p "$OUT_DIR"

echo "perf.sh mode=$mode gate_mode=$MODE tiers=$TIERS sha=$SHA"
echo "out=$OUT_DIR"

# Install bun once so the first format doesn't pay install under set -e races.
if ! command -v bun >/dev/null 2>&1; then
  echo "perf.sh: installing bun"
  . "$(dirname "${BASH_SOURCE[0]}")/lib/install-bun.sh"
  export PATH="$HOME/.bun/bin:$PATH"
fi
if ! command -v rustup >/dev/null 2>&1; then
  echo "perf.sh: rustup missing (needed for wasm build)" >&2
  exit 1
fi
rustup toolchain install --no-self-update >/dev/null

# One wasm build for all formats in this job.
echo "perf.sh: building wasm package (shared by formats)"
bash "$ROOT/scripts/build-wasm.sh"


# Combined summary header
{
  echo "## perf.sh \`$mode\` (**${MODE^^} MODE**)"
  echo ""
  if [ "$MODE" = "report" ]; then
    echo "> **REPORT MODE** — numbers posted; LOSS does not fail the job. Bar unchanged (CI upper &lt; 1.0). Jared: \`PERF_GATE_MODE=enforce\` to arm (#8)."
  else
    echo "> **ENFORCE MODE** — any non-excepted LOSS / TIE/LOSS from \`perf_beats_ts.sh\` fails this job. Documented known-loss cells stay printed as LOSS."
  fi
  echo ""
  echo "Tiers: \`$TIERS\` · formats: xlsx, docx, pptx · metrics: openDocument time + peak VmHWM"
  echo ""
} | tee "$OUT_DIR/header.md"

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  cat "$OUT_DIR/header.md" >> "$GITHUB_STEP_SUMMARY"
fi

overall_status=0
for fmt in xlsx docx pptx; do
  fmt_out="$OUT_DIR/$fmt"
  mkdir -p "$fmt_out"
  echo "perf.sh: running perf_beats_ts.sh $fmt → $fmt_out"
  # Always inherit PERF_GATE_MODE so report/enforce is consistent across formats.
  if ! PERF_BEATS_OUT="$fmt_out" PERF_BEATS_TIERS="$TIERS" \
      PERF_BEATS_SKIP_WASM_BUILD=1 \
      bash "$ROOT/scripts/ci/perf_beats_ts.sh" "$fmt"; then
    overall_status=1
  fi
  # Copy per-format JSONs into the aggregate out dir (already under fmt_out).
  if [ -f "$fmt_out/ts-vs-wasm.json" ]; then
    cp "$fmt_out/ts-vs-wasm.json" "$OUT_DIR/${fmt}-ts-vs-wasm.json"
  fi
  if [ -f "$fmt_out/peak-mem.json" ]; then
    cp "$fmt_out/peak-mem.json" "$OUT_DIR/${fmt}-peak-mem.json"
  fi
done

# Aggregate win/loss rollup for the job summary
node - "$OUT_DIR" <<'JS' | tee "$OUT_DIR/rollup.md"
const fs = require("fs");
const path = require("path");
const outDir = process.argv[2];
const rows = [];
const readiness = [];
for (const fmt of ["xlsx", "docx", "pptx"]) {
  const openPath = path.join(outDir, `${fmt}-ts-vs-wasm.json`);
  const memPath = path.join(outDir, `${fmt}-peak-mem.json`);
  const readyPath = path.join(outDir, fmt, "enforce-readiness.json");
  if (fs.existsSync(readyPath)) {
    readiness.push(JSON.parse(fs.readFileSync(readyPath, "utf8")));
  }
  if (fs.existsSync(openPath)) {
    const open = JSON.parse(fs.readFileSync(openPath, "utf8"));
    for (const r of open.rows || []) {
      rows.push({
        format: r.format,
        tier: r.tier,
        metric: "openDocument",
        ratio: r.wasm_over_ts_median,
        ci: r.wasm_over_ts_ci95,
        verdict: r.verdict,
      });
    }
  }
  if (fs.existsSync(memPath)) {
    const mem = JSON.parse(fs.readFileSync(memPath, "utf8"));
    for (const r of mem.rows || []) {
      rows.push({
        format: r.format,
        tier: r.tier,
        metric: "peak_mem",
        ratio: r.wasm_over_ts_mem,
        ci: r.wasm_over_ts_mem_ci95,
        verdict: r.verdict,
      });
    }
  }
}
const wins = rows.filter((r) => r.verdict === "WIN").length;
const losses = rows.filter((r) => r.verdict !== "WIN");
const knownLossKeys = new Set();
for (const r of readiness) {
  for (const k of r.knownLossExceptions || []) {
    knownLossKeys.add(`${k.format}|${k.tier}|${k.metric}`);
  }
}
const decision =
  (readiness.find((r) => r.knownLossDecision) || {}).knownLossDecision ||
  "https://github.com/jgridifier/nitro-xml/issues/30#issuecomment-6341154384";
const lines = [];
lines.push("### perf.sh rollup");
lines.push("");
lines.push(
  `**${wins}/${rows.length} WIN** · **${losses.length} LOSS/TIE** (known-loss exceptions still counted as LOSS)`,
);
lines.push("");
if (losses.length) {
  lines.push("| Format | Tier | Metric | WASM/TS | 95% CI | Verdict | Note |");
  lines.push("|---|---|---|---:|---:|---|---|");
  for (const r of losses) {
    const lo = r.ci && Number.isFinite(r.ci.lo) ? r.ci.lo.toFixed(3) : "—";
    const hi = r.ci && Number.isFinite(r.ci.hi) ? r.ci.hi.toFixed(3) : "—";
    const ratio = Number.isFinite(r.ratio) ? r.ratio.toFixed(3) : "—";
    const key = `${r.format}|${r.tier}|${r.metric}`;
    const note = knownLossKeys.has(key)
      ? `[known-loss](${decision})`
      : "blocking";
    lines.push(
      `| ${r.format} | ${r.tier} | ${r.metric} | ${ratio} | [${lo}, ${hi}] | **${r.verdict}** | ${note} |`,
    );
  }
  lines.push("");
}
if (readiness.length) {
  lines.push("### Enforce readiness (per format)");
  lines.push("");
  lines.push("| Format | Ready? | Wins | Blockers | Known-loss (still LOSS) |");
  lines.push("|---|---|---:|---|---|");
  for (const r of readiness) {
    const blockers = (r.blockers || []).length
      ? r.blockers.join("; ")
      : "—";
    const known = (r.knownLossExceptions || []).length
      ? r.knownLossExceptions.map((k) => k.label).join("; ")
      : "—";
    lines.push(
      `| ${r.format} | ${r.enforceReady ? "**READY**" : "NOT READY"} | ${r.wins}/${r.total} | ${blockers} | ${known} |`,
    );
  }
  lines.push("");
  lines.push(
    `Known-loss decision: [Jared on #30](${decision}). Exceptions stay measured/printed as LOSS; they do not block READY or ENFORCE. Any other LOSS still fails.`,
  );
  lines.push("");
  lines.push(
    "Jared: flip `PERF_GATE_MODE=enforce` only for formats marked READY (bar unchanged). Agents do not edit workflows or branch protection.",
  );
  lines.push("");
  fs.writeFileSync(
    path.join(outDir, "enforce-readiness.json"),
    JSON.stringify({ schema: 1, knownLossDecision: decision, formats: readiness }, null, 2) + "\n",
  );
}
lines.push(
  "TODO(#8 follow-up): XL tier, scroll/view-query and wasm-memory metrics in the history gate.",
);
process.stdout.write(lines.join("\n") + "\n");
JS

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  cat "$OUT_DIR/rollup.md" >> "$GITHUB_STEP_SUMMARY"
fi

history_status=0
if [ "${PERF_HISTORY:-1}" = "1" ]; then
  bash "$ROOT/scripts/ci/perf_history.sh" "$mode" "$OUT_DIR" || history_status=1
fi
[ "$history_status" -eq 0 ] || overall_status=1

# Open-stage timings, main vs this commit (report only, never fails the job).
bash "$ROOT/scripts/ci/stages.sh"

if [ "$overall_status" -ne 0 ]; then
  # Non-zero from perf_beats_ts is either ENFORCE LOSSes or an infra/setup error
  # (report mode exits 0 on measurement LOSS). Always fail the job here.
  echo "perf.sh: one or more formats failed (gate_mode=$MODE)" >&2
  exit 1
fi

# On record runs, produce the full M1 WASM-vs-TS comparison (all tiers, all formats).
# compare_wasm_ts.sh writes docs/perf/wasm-vs-ts.{md,json} and appends to the CI step summary.
if [ "$mode" = "record" ]; then
  echo "perf.sh: compare_wasm_ts.sh (M1 closeout, record mode)"
  if ! COMPARE_TIERS=S,M,L,XL \
       COMPARE_SKIP_WASM_BUILD=1 \
       COMPARE_SKIP_TS_BUILD=1 \
       bash "$ROOT/scripts/perf/compare_wasm_ts.sh"; then
    echo "perf.sh: compare_wasm_ts.sh failed" >&2
    overall_status=1
  fi
fi

if [ "$overall_status" -ne 0 ]; then
  echo "perf.sh: compare_wasm_ts.sh failed (mode=$mode)" >&2
  exit 1
fi

echo "perf.sh: done (mode=$mode gate_mode=$MODE)"
exit 0
