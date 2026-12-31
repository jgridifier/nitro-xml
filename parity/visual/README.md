<!-- SPDX-License-Identifier: MIT -->
# Visual gate (#45)

Pixelmatch harness: upstream TS oracle vs Rust at **DPR 1 and 2**, plus **print-to-PDF** (PDF emitted, page 1 rasterized, then pixelmatched). Thresholds from `docs/PRODUCT_SPEC.md` §5.

## What is covered today

| Registration | Source | Notes |
|---|---|---|
| `xlsx-view-ir` | CellItem view-IR (#18) painted by a shared canvas painter | TS dump vs Rust dump |
| `xlsx-viewer` | Live `<nitro-xlsx>` vs upstream `<xlsx-editor>` | Same fixture; **hard** ≤0.1% (0.0000% dpr1/dpr2/print after #150). Grid painters + `GRID_CSS` (visual-only) + Liberation Sans `#121` mirror + lightTheme tokens. Shell chrome hidden; host flex for `#149` `.chrome` hide. |
| `chart-svg` | Chart S1 SVG (#28) hosted in a fixed viewport | TS `chart_ref` vs Rust `chart_render_svg` |
| `pptx-viewer` | Live `<nitro-pptx>` vs upstream `renderSlideStage` | Corpus from `pptx-corpus.mjs` (S/M redistributable); **≤0.5% hard + tile guard** (no 32 px tile, scaled by DPR, over 20% mismatched at DPR1 / 12% at DPR2) for allow-listed fixtures (`PPTX_HARD_FIXTURE_IDS`), rest informational; Liberation `#121` mirror; DPR 1/2; print skipped until painters converge |
| `docx` | — | `ready: false` — add a registry row when hosted |

### Exception: PivotTables are compared as plain cells (PR #1054)

The upstream TS oracle never paints PivotTables: it draws a pivot's cached cells as ordinary cells.
Excel draws them in the pivot's built-in style (`PivotStyleLight16` for the default: tinted bold header
band over a rule, bold grand total, field buttons), and Nitro does the same. So the `xlsx-viewer` page
(`pages/xlsx-viewer.html`) switches the Rust side to plain cached cells before it paints
(`shellAction('xlsx-pivots', 'hide')`, a test-only worker switch, never set by the viewer), and every
`xlsx-viewer` case stays a hard 0.10% gate for everything else on the sheet. The pivot look itself is
gated by `rs/crates/nitro-xml-xlsx/tests/pivot_look.rs` and `tests/interaction/xlsx-pivot.mjs`
(`selection_parity.d/105-xlsx-pivot.sh`). The view-IR dump does the same with `hide_pivots`.

### Exception: paragraph spacing in Word documents

The upstream TS oracle draws the space before a paragraph under it, adds it to the space after the one above, and leaves
gaps between list items whose style says none (`w:contextualSpacing`). Word draws it above, keeps the larger of the two and
leaves no gap, and so does Nitro. The `docx-viewer` page (`pages/docx-viewer.html`) switches the Rust side to the oracle's
spacing (`shellAction('docx-spacing', 'reference')`, a test-only worker switch, never set by the viewer), and the layout and
page-count dumps do the same (`SpacingRule::Reference`), so each case stays exact for everything else on the page. Word's
own spacing is gated by the tests in `rs/crates/nitro-xml-docx/src/layout/keep_rules.rs`.

The headless static server + Playwright runner is the minimal host slice of #6 (no perf metrics). See the note on issue #6.

`xlsx-viewer` / `pptx-viewer` prepare builds upstream `ooxml-core` + `ooxml-ui` when their `dist/` is missing, then `bun build`s the host entry into `out/bundles/`. Nitro side needs `bash scripts/build-wasm.sh` (already run by `scripts/ci/parity.sh`).

Cap the pptx corpus locally with `VISUAL_PPTX_MAX=N` (unset = full S/M pool).

### Intended differences (`intended-diffs.json`)

Where the upstream TS reference is wrong and Rust matches the spec or Office, the case is
listed in `intended-diffs.json` (Jared, Dec 14 2026). Each entry carries the issue, a `reason`,
`matches` (the ECMA-376 section or Office behaviour), the measured difference, and per-DPR
`ceilings` set just above it. The case stays hard: those ceilings replace the mismatch limit and
the pptx tile-guard limit for TS-vs-Rust comparisons only, so a new regression on top of the
intended difference still fails. The summary tags those rows `[intended #N]`.
`test/intended-diffs.test.mjs` rejects an entry without a reason or spec reference, or one whose
case no longer exists. Remove the entry once the reference is fixed.

### Oracle input fix: Office-visible docx wrappers (#1390)

Word shows the runs inside inline content controls, smart tags and inline custom XML; the
upstream reference drops them. Every docx oracle (styles/body, shell, layout, and this visual
gate's TS side) gets a copy with those wrappers unwrapped (`parity/oracle/office_visible_docx.py`),
so the rest of each comparison stays exact. For the layout gate and this one the copy also spells out the paragraph
spacing a table style gives (Word applies it, the reference does not; poi-Bug54849.docx, Table Grid). Rust reads the original file and its output is the
same on both copies. Today this touches poi-Bug54849.docx, poi-drawing.docx,
poi-form_footnotes.docx and poi-60316.dotx; the docx gate notes list them on every run.

## Local run

```bash
cd parity/visual
bun install
bunx playwright install chromium
bun run prepare-payloads
bun run visual
```

Or via CI script (builds release examples, installs Playwright Chromium if needed):

```bash
bash scripts/ci/parity.sh
```

Outputs land in `parity/visual/out/` (`shots/`, `diffs/`, `pdfs/`, `summary.txt`).

## Adding a format

1. Add a `ready: true` row in `registry.mjs` with `kind`, fixture, viewport size (pptx corpus rows come from `pptx-corpus.mjs`).
2. Teach `prepare.mjs` how to emit `out/payloads/{id}-{ts,rust}.*` (or live-serve a fixture for viewer kinds).
3. Extend `pages/host.html` or add a `pages/*-viewer.html` if a new `kind` needs a different host mount.
