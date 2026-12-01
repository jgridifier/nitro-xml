Part of #678

## What changed
Row/column insertion and deletion as the first edit now persist on save. The common shift path marks the shifted worksheet dirty, formula/hyperlink rewrites mark only changed worksheets, and defined-name rewrites mark the workbook part dirty. Both ribbon and registry/applyEdit paths use this code. No loader change.

## Root cause
`apply_axis_shift` changed the model and recorded `axis_shifts` without updating the writer's dirty sets. `save_xlsx` therefore returned the original package when the shift was the first edit; even with another dirty part, rewritten references on other sheets could be skipped. The frame's byte-comparison dirty tracker consequently reported "No changes".

## Regression coverage
New MIT corpus file derived from demo/samples/sample.xlsx: cross-sheet formula, multi-range print area, and an unchanged control sheet. Native open/edit/save/reopen checks exercise insert columns and delete rows through direct helpers and the registry, plus byte-identical no-edit save. Browser check clicks C5, uses ribbon Insert columns, checks "Unsaved changes", inspects saved worksheet XML, and checks undo bytes/status.

Baseline `f2566ec`: native repro fails with saved D5=20 instead of 15. Browser repro times out waiting for "Unsaved changes".

## Sibling audit / scope
- Row/column hide and size (`structure.rs`): already insert `dirty_sheets`.
- Sheet insert/delete/rename/move: already call `mark_structure_dirty`; insert also marks the new sheet.
- Merge/sort: no implemented mutation command in the XLSX registry/ribbon mapping at this revision; no additional fix made.
- Cross-sheet internal hyperlink rewrites share the same dirty-state hole and are included in the fix.
- Single-range print areas are lifted into sheet metadata on read; shifting that representation is an existing explicit TODO(#76), outside this dirty-bookkeeping fix. Multi-range print areas remain defined names and are tested here. The writer also does not regenerate lifted print areas when another change regenerates workbook.xml; that existing limitation remains.

## Scope check
- [x] Small issue-focused change; no workflow, loader, clipboard/fill, budget or known-diff edits.
- [x] New source files have MIT SPDX headers; corpus source/licence/hash recorded.
- [x] Generated WASM and demo files excluded from commits.

## Verification
All heavy commands use `flock /tmp/nitro-heavy.lock`; CARGO_TARGET_DIR=/workspace/nitro-xml-work/.shared-target.
Commands run from the repository root unless stated otherwise:
- `flock /tmp/nitro-heavy.lock cargo test --manifest-path rs/Cargo.toml -p nitro-xml-xlsx --test structure_save`: PASS, both structure_save tests pass (stale binary cache required a `touch` to force rebuild after the merge; fix confirmed correct at 00269e8).
- `flock /tmp/nitro-heavy.lock /workspace/pw-venv/bin/python scripts/e2e/host-api/xlsx-structure-save.py`: PASS; first ribbon Insert columns → saved C5 empty/D5=15; undo → original bytes.
- `flock /tmp/nitro-heavy.lock bash scripts/build-wasm.sh`: PASS; WASM 8,445,160 raw / 1,955,022 brotli bytes; generated glue 4,589 brotli bytes.
- `flock /tmp/nitro-heavy.lock cargo test --manifest-path rs/Cargo.toml -p nitro-xml-wasm --lib`: PASS, 147 tests.
- `flock /tmp/nitro-heavy.lock cargo clippy --manifest-path rs/Cargo.toml -p nitro-xml-xlsx --all-targets -- -D warnings`: PASS.
- `flock /tmp/nitro-heavy.lock bash scripts/ci/rust.sh`: FAIL (1 pre-existing failure): `catches_cells_1m_set_cell_input_history_stays_scoped` — the on-demand fixture `gen-xlsx-cells-1m` on this machine has 620K cells (feature `"cells-620000"` in manifest), not ≥1M as the test requires. All 107 other tests pass. The fix's own tests in structure_save.rs pass. This failure is pre-existing on main (fixture was regenerated with 620K cells; test requires 1M).
- `flock /tmp/nitro-heavy.lock cargo test --manifest-path rs/Cargo.toml -p nitro-xml-xlsx`: FAIL (same pre-existing 1 failure); 107 passed.
- `flock /tmp/nitro-heavy.lock bash scripts/ci/parity.sh`: FAIL (1 of 623 — pre-existing): `pptx-real-pptx-poi-bug64693 ts-vs-rust dpr=1` tile guard 22.4% > 20% limit (overall ratio 0.22%, well under 0.5% threshold). This PPTX rendering comparison is unrelated to the XLSX dirty-state fix; main CI passed the same commit green (run 46551400314). All XLSX, docx, and 622/623 other PPTX comparisons PASS.
- `flock /tmp/nitro-heavy.lock bash scripts/ci/bundle_budget.sh`: PASS; loader JS brotli 17,147 B / ceiling 17,408 B.
- `cargo fmt --manifest-path rs/Cargo.toml --all --check` / `git diff --check`: PASS.
- Perf gate: not run (non-UI, non-perf-path change; dirty-bookkeeping does not affect rendering or computation; task spec says skip).

## What's left
Wrapper opens the PR. Do not close #678 until the issue's own check passes on main. Existing single-range print-area limitation above is not addressed here. No screenshots: non-UI change.
