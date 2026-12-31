# Compatibility with Office

Part of #641. This page states what we measure, how, and where the measurement
stops. Only milestone 1 (recalculation) exists so far; the rendering comparison
(M3) and the per-function table on the scoreboard with a regression gate (M2)
are not built yet.

## Calculation: Excel-saved values as the oracle

Every formula cell in an xlsx file stores the value its producer computed.
`bash scripts/ci/excel_oracle.sh` loads each xlsx fixture in
`fixtures/manifest.json`, records those stored values, recalculates every formula
with Nitro's engine, and compares.

- Numbers match within a relative tolerance of 1e-9. Errors, text and booleans
  must match exactly.
- Excluded: volatile formulas (`NOW`, `RAND`, …), formulas Nitro keeps cached as
  unsupported (for example What-if data tables), and cells with no stored value.
- Files are split by producer (`docProps/app.xml`). Only files saved by Excel
  count in the "Saved by Excel" columns; other producers can store stale or wrong
  values.
- Output: `target/excel-oracle/report.md` and `report.json` (per function, per
  fixture, every mismatch with stored and computed values).
- Status: **report only**. Nothing fails on a mismatch, and no mismatch is
  suppressed. Mismatches are a to-do list, not an allow-list.

### Limits

- The corpus is the fixture set, not all of Excel. A function with no fixture
  cell has no row.
- A formula using several functions counts under each of them, so per-function
  rows do not sum to the cell total.
- A stored value only proves what that Excel version computed at save time.
