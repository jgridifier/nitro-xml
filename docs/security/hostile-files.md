<!-- SPDX-License-Identifier: MIT -->
# Hostile files: threat model and limits (Part of #557)

Opening any file, including a malicious or broken one, must be safe, bounded and helpful. Every threat
below ends in one of two outcomes: **(a)** the file opens, bounded in time and memory, or **(b)** it is
refused with a named error code whose message names the part, the limit and the observed value. The
document is never executed, never fetched from, and never written to disk by the viewer.

Tests: `rs/crates/nitro-xml/tests/hostile.rs` (one sequential test, every file built in memory, nothing
expanded to disk), the zip unit tests in `nitro-xml-opc`, and `tests/interaction/hostile-files.mjs`
(browser). Fuzz targets already in `rs/fuzz` (see `docs/fuzz-report-2026-11.md`).

## Limits and how a host changes them

Set `el.limits = { ... }` before `loadBuffer` / `loadFile` / `loadUrl` (an element option, zero eager
bytes: it rides the lazy font-loading path to the worker's `setLimits`). Unset keys keep the default; an
unknown key rejects the load with `invalid_limits`.

| Key | Default | Over the limit |
|---|---|---|
| `maxInputBytes` | 50 MiB | refuse `input_too_large` |
| `maxParts` | 50 000 (upstream: 10 000; raised in #1355 because decks with a few thousand slides pass 10 000) | refuse `too_many_parts` |
| `maxPartBytes` | 200 MiB (docx `word/document.xml`: 25 MiB) | refuse `part_too_large`, `part` + `limit` + `actual` |
| `maxTotalBytes` | 300 MiB declared inflated | refuse `total_too_large` |
| `maxCompressionRatio` | 1000x per part of 10 MiB or more (`0` disables) | refuse `compression_ratio` |
| `maxCfBlocks` | 50 000 per sheet | open, first N loaded, `limit_truncated` warning `{code, part, limit, actual}` |
| `maxShapesPerTree` | 50 000 per shape tree (a slide, layout, master or group; not per slide) | open, first N loaded, `limit_truncated` warning `{code, part, limit, actual}` |
| `maxImagePixels` | 67 108 864 (TIFF to PNG conversion) | picture not decoded, `limit_truncated` warning `{code, part, limit, actual}` |
| `maxCalcWork` | 20 000 000 dependency edges per recalculation (ordinary evaluation reads are not counted; a 100k-formula workbook uses about 25 000) | recalculation does not run, the stored values stay on screen, a visible toolbar notice and a `limit_truncated` warning say so |

Fixed: XML depth 4096 (`depth`), DTD or entity declarations refused (`dtd`).
Host events: package limits map to `nitro-error` code `over_limit`; the other refusals below map to
`corrupt` (`password_protected` for an encrypted entry). The error card shows part, found and limit.

## Threat table

"Before" is the behaviour at origin/main 97e3d3e2.

| Threat | Before | After | Test |
|---|---|---|---|
| Zip bomb, ratio | refused `compression_ratio` | same | `hostile_corpus` (ratio bomb, 100 MiB in 100 KiB) |
| Zip bomb, total inflated | refused `total_too_large` | same | total bomb (33 x 9.9 MB) |
| Entry count | refused `too_many_parts` | same | `MAX_PARTS + 1` entries |
| Data-descriptor / size lie (header smaller than stream) | rejected while inflating (`size_mismatch`) | same | `under_declared_part_is_rejected_while_reading` (opc) |
| Overlapping entries (one stream under many names) | opened | refused `overlapping_entries` | aliased bytes |
| Duplicate names, exact, case-insensitive or differing only by `\` vs `/` | last copy silently won | refused `duplicate_part` (behaviour change; repair-on-open will revisit) | both cases |
| Path traversal names (`../`, `//abs`, drive letter, control chars) | kept verbatim and written back on save (zip-slip for downstream tools) | refused `unsafe_part_name` | five names |
| Backslash names (`xl\worksheets\sheet1.xml`, written by some Windows generators; Office opens them) | opened | still opens; read as `/` and saved with `/` names | `hostile_corpus` backslash case |
| Encrypted entries | opened with the sheet silently empty | refused `encrypted_entry` | flagged entry |
| ZIP64 / EOCD lies (65535 entries claimed, directory offset past EOF) | `invalid_archive` | same, no large allocation | both |
| Billion laughs, XXE | DTD/entity refused (`dtd`) | same; nothing is ever fetched or expanded | both |
| Deep nesting | refused `depth` at 4096 | same (browser: `wasm_deep_nest.sh`) | 5000 deep |
| 200 000 attributes on one element | linear | same | time and heap asserted |
| Huge attribute value | bounded by the part cap and ratio guard | same | ratio bomb |
| **`<dimension ref="A1:XFD1048576"/>`** | **reserved 17 GB, allocator abort (tab crash)** | reservation capped by the XML length | `dimension` case, heap < 100 MB |
| Column widths 1e9, row height 1e9 | opens | same | `huge widths` |
| 10^6 merge cells | 1.2 s, 290 MB | same (linear, bounded by the part cap) | measured |
| 10^6 conditional formats | 9.5 s, **5.1 GB** | first 50 000 loaded, notice | `maxCfBlocks` truncation |
| 10^6 shared strings | 0.95 s, 390 MB | same | measured |
| **100 000 shapes on a slide** | **154 s (quadratic child lookup), 1.3 GB** | linear (4 s), capped at 50 000 with notice | superlinear guard + `maxShapesPerTree` |
| 10^6 runs in a document | 4 s, 710 MB | same; bounded by the 25 MiB `document.xml` cap | measured |
| TIFF claiming 100k x 100k | decoded up to the tiff crate default | header read only; skipped above `maxImagePixels` with a note | `huge_tiff_is_skipped_with_a_structured_note` |
| PNG/JPEG claiming 100k x 100k | the browser decodes (data URL); it refuses oversized images itself | unchanged; not decoded by Rust | n/a |
| Relationship loops | resolved by part name, never recursively followed on open | same | `bad-target` probe |
| Missing rel targets | typed error or empty sheet | same; repair notice is PR 2 | probe |
| `TargetMode="External"` | never fetched (no network code in Rust; the loader's only `fetch` calls are the wasm, a font mirror and the spell dictionary); hyperlinks pass `safe_href` | same; links need a user gesture and the `hyperlink_policy` hook | `safe_href` fuzz target |
| Macros (`vbaProject.bin`) | opaque part, never parsed or run, byte-identical on save, warned as macro | same | `vba_is_opaque_passthrough_on_dirty_save` |
| OLE / ActiveX | opaque parts, shown as placeholders, never activated | same | review |
| **Formula DoS** (formulas each `SUM(A:A)+SUM(whole grid)`) | 44 s at 20 000 formulas (quadratic dependency ordering), worker busy | ranges shared by many formulas become one ordering node, so this is linear and runs under the defaults; formulas that each read a different huge range still trip `maxCalcWork`, stored values kept, notice | `hostile_corpus` (storm and ladder), `recalc_scale` |
| Deep recursion in formulas | parser nesting 64 functions, nested compute depth 40, cycles detected | same | existing |
| Volatile storm (`RAND()` x 100 000) | linear, 114 ms per 20 000 | same | measured |
| Embedded fonts | not parsed or used by the Rust core | same | review |
| Content-type spoofing | the main part's declared content type must be an allow-listed Office type, else `unsupported_format` | same | `bad-target` probe |

## Known gaps (follow-ups)

- A part that fails to parse (truncated XML, DTD, unreadable stream) in a *worksheet* loads as an empty
  sheet without a notice. That is the "repair on open" work (PR 2): list what was dropped, emit
  `nitro-repaired`, and save a valid file.
- A 25 MiB `document.xml` of tiny runs can still use about 1 GB in wasm (see the fuzz report). Hosts that
  embed in small tabs should lower `maxPartBytes`.
- Cancelling a running open needs the chunked open driver (#736); until then the host terminates the worker,
  which the loader already does on abort.
