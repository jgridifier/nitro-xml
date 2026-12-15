# Formula coverage

Upstream `FUNCTION_CATALOG` (`ChristopherVR/ooxml` @ `e66aaec`) has **481** functions. Rust `get_function` / `formula::fns::registered_functions` implements all 481 plus 14 extension functions (`fns/extra.rs`, listed in `scripts/formula_coverage/rust_extensions.txt`). The catalog gap is **0**.

`scripts/ci/editor_recalc.sh` rechecks this inventory. A name that appears in the catalog and is not registered fails the gate, and so does a registered name that is neither in the catalog nor in `rust_extensions.txt`. The audit block below is generated: `python3 scripts/formula_coverage/generate.py --names <(xlsx_editor_recalc --names)` (the gate runs it with `--check`). The reference list is `scripts/formula_coverage/excel_functions.tsv`.

<!-- BEGIN GENERATED: scripts/formula_coverage/generate.py -->

## Excel coverage audit

Reference: Microsoft's "Excel functions by category" list (500 functions; web, cloud and add-in functions such as STOCKHISTORY, IMAGE, WEBSERVICE, CUBE*, RTD are excluded).

| Category | Excel | Implemented | Partial | Missing | Implemented before extra.rs |
|---|---:|---:|---:|---:|---:|
| Math & Trig | 81 | 81 | 0 | 0 | 81 |
| Statistical | 149 | 145 | 0 | 4 | 145 |
| Lookup & Reference | 37 | 34 | 0 | 3 | 34 |
| Text | 47 | 44 | 3 | 0 | 43 |
| Logical | 19 | 19 | 0 | 0 | 19 |
| Date & Time | 25 | 25 | 0 | 0 | 25 |
| Financial | 55 | 55 | 0 | 0 | 50 |
| Information | 21 | 18 | 2 | 1 | 19 |
| Engineering | 54 | 54 | 0 | 0 | 50 |
| Database | 12 | 12 | 0 | 0 | 12 |
| **Total** | **500** | **487** | **5** | **8** | **478** |

Callable (implemented + partial): 492 of 500 (98.4%), up from 478 (95.6%).

### Dynamic array family

31 of 33 implemented: missing GROUPBY, PIVOTBY. Spill, `#SPILL!` on obstruction, spill references (`A1#`), `_xlfn.`/`_xlws.` prefixes and the `cm` / XLDAPR metadata are covered in the next section.

### Missing

| Function | Category | Why |
|---|---|---|
| FORECAST.ETS | Statistical | AAA exponential smoothing; Excel's optimiser is not published, so results cannot be matched |
| FORECAST.ETS.CONFINT | Statistical | same as FORECAST.ETS |
| FORECAST.ETS.SEASONALITY | Statistical | same as FORECAST.ETS |
| FORECAST.ETS.STAT | Statistical | same as FORECAST.ETS |
| GETPIVOTDATA | Lookup & Reference | needs pivot tables in the calc engine |
| GROUPBY | Lookup & Reference | 365 only; needs the eta-reduced LAMBDA aggregate forms and a header/total layout engine |
| ISOMITTED | Information | LAMBDA optional parameters ([x]) are not parsed, so no parameter can be omitted |
| PIVOTBY | Lookup & Reference | 365 only; same as GROUPBY |

### Partial

| Function | Gap |
|---|---|
| ASC | returns the text unchanged, as Excel does without a double-byte language installed |
| CELL | info types address, row, col, contents, type, sheet only; `filename` returns the sheet name (no path or [book]); no format, color, parentheses, prefix, protect, width (needs cell styles) |
| DBCS | returns the text unchanged, as Excel does without a double-byte language installed |
| INFO | release, system, osversion, recalc, origin, numfile only; directory is #N/A (no file system in the viewer) |
| PHONETIC | returns the cell text; phonetic (furigana) strings are not read from the file |

### Usage-weighted priority list

48 of 48 implemented in full: SUMIFS, COUNTIFS, AVERAGEIFS, XLOOKUP, XMATCH, INDEX, MATCH, VLOOKUP, HLOOKUP, IFERROR, IFS, SWITCH, TEXT, TEXTJOIN, CONCAT, LEFT, RIGHT, MID, LEN, TRIM, SUBSTITUTE, DATE, EDATE, EOMONTH, NETWORKDAYS, WORKDAY, ROUND, ROUNDUP, ROUNDDOWN, MROUND, CEILING, FLOOR, SUMPRODUCT, UNIQUE, FILTER, SORT, SORTBY, SEQUENCE, LET, LAMBDA, TEXTSPLIT, VSTACK, HSTACK, PMT, NPV, IRR, XNPV, XIRR.

### Registry extensions beyond upstream

Upstream `FUNCTION_CATALOG` has 481 functions. The Rust registry has 495: the 481 plus 14 in `fns/extra.rs`: AMORDEGRC, ASC, BAHTTEXT, BESSELI, BESSELJ, BESSELK, BESSELY, DBCS, INFO, ODDFPRICE, ODDFYIELD, ODDLPRICE, ODDLYIELD, PHONETIC.

<!-- END GENERATED -->

## Dynamic arrays and spill

- **Calc.** `FILTER`, `SORT`, `SORTBY`, `UNIQUE`, `SEQUENCE`, `RANDARRAY`, `TEXTSPLIT`, `VSTACK`, `HSTACK`, `TAKE`, `DROP` and the rest of the family spill into neighbouring cells. A value, formula or merged cell in the way gives `#SPILL!` on the anchor and the blocked footprint is remembered, so clearing the obstruction spills again. `A1#` follows the footprint, and a cell that reads a spilled cell depends on the anchor, so a changed anchor recalculates its readers.
- **Save.** `_xlfn.` and `_xlfn._xlws.` (`FILTER`, `SORT`) prefixes are added on save and stripped on read. A formula that can return more than one value (`FILTER`, `SORT`, `SORTBY`, `UNIQUE`, `SEQUENCE`, `RANDARRAY`, `TEXTSPLIT`, `VSTACK`, `HSTACK`, `TAKE`, `DROP`, `CHOOSECOLS`, `CHOOSEROWS`, `TOCOL`, `TOROW`, `WRAPCOLS`, `WRAPROWS`, `EXPAND`, `MAKEARRAY`, `MAP`, `BYROW`, `BYCOL`, `SCAN`, `XLOOKUP`, or any cell that spilled) is written as `<f t="array" ref="E121:E123" aca="false">` with `cm="1"`, and `xl/metadata.xml` declares the `XLDAPR` type when the source workbook has none. Excel therefore opens it as a dynamic array with no `@`. `ref` is the whole spill footprint, as Excel writes it; the spilled cells are written as plain cached values.
- **Not done.** The blue spill border overlay is not drawn (the grid has no overlay layer for it). `GROUPBY` and `PIVOTBY` are missing.

## Recalculation timing

`cargo run --release -p nitro-xml-xlsx --example xlsx_recalc_bench [formulas] [family]` builds a book with 1,000 data rows and four formula families, then times `prepare` and `recalculate_all`. 100,000 formulas (25,000 each of `=A*2+B`, exact `VLOOKUP` over 1,000 rows, `SUMIFS` over 1,000 rows, `IFERROR(TEXT())`): 7.8 s before, 3.5 s after the changes below (single thread, x86-64 container). The remainder is almost all `SUMIFS`: about 100 microseconds per call, 2,000 cell reads at about 50 ns each.

- Criteria matching borrowed matrices instead of cloning two full copies per call.
- The calc engine's cell map, formula-node map and pending sets used SipHash; they now use a cheap integer hasher with a bucket spread (`SpreadHasher`; the plain `FastHasher` collapses keys that are multiples of 16384 into one bucket and was three times slower).


## Ported families

| Family | Catalog | Rust | Issue |
|---|---:|---:|---|
| Math & Trig | 79 | 79 | #73 |
| Statistical | 145 | 145 | #73 |
| Logical | 19 | 19 | #74 |
| Text | 44 | 44 | #74 |
| Information | 19 | 19 | #74 |
| Date & Time | 25 | 25 | #74 |
| Lookup & Reference | 38 | 38 | #75 |
| Financial | 50 | 50 | #75 |
| Engineering | 50 | 50 | #75 |
| Database | 12 | 12 | #75 |
| **Total** | **481** | **481** | |

Lookup & Reference includes the dynamic-array functions (`FILTER`, `SORT`, `UNIQUE`, `SEQUENCE`, and the rest of that family).

Database is fully registered (`DAVERAGE`, `DCOUNT`, `DCOUNTA`, `DGET`, `DMAX`, `DMIN`, `DPRODUCT`, `DSTDEV`, `DSTDEVP`, `DSUM`, `DVAR`, `DVARP`). There is no remaining catalog gap.

## Editor recalculation

`rs/crates/nitro-xml-xlsx/src/editor/` ports `session-calc.ts`. After each xlsx edit step (apply, undo, redo) the session calculator runs:

- cell edits: `recalculate_from` on the cells the step touched
- structural edits (row/column insert and delete, sheet add/rename/delete, batch): full reload of the host grid, `invalidate`, then `recalculate_all`

Rust `CalcEngine` has no `shift_cells` or `rename_sheet`, so a shift or rename hint cannot move the graph in place. Reloading the cells the host already shifted and recalculating everything is the follow path for those hints.

Formula and spill values are copied back onto `XlsxHost` sheets. `model_snapshot` and undo snapshots therefore show the calculated result instead of the null left when a formula is typed. Manual calculation mode (`calcMode: manual`) keeps that null until Calculate Now.

Workbook recalculation evaluates registered calls (`FormulaAst::Call` and `Invoke`) through `formula::fns`. A name that is not in the catalog, or a formula that did not parse, keeps a stored value when one exists and is `#NAME?` otherwise. `NOW` and `TODAY` read the live clock (an editable open replaces the saved values once the background build of the engine is done, a viewer-only open shows them as saved, and every recalculation and F9 recalculates them); only the function harness (`dump_fn_cases`) and the parity examples pin it to 2026-10-03 12:00 (`pin_harness_clock`). `RAND` uses the seeded random sequence.
