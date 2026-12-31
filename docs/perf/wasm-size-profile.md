# WASM size profile (#632 M1)

`node scripts/perf/wasm-size-report.mjs <file.wasm> [--json out.json]` splits a `.wasm` into sections and
attributes each function body in the code section to its Rust crate, read from the `name` section.
Needs a binary with names kept; a stripped release gets the section table and one `unattributed` row.
Unit tests: `node --test scripts/perf/wasm-size-report.test.mjs`.

## First measurement

Artifact: `cargo build --release --target wasm32-unknown-unknown -p nitro-xml-wasm` (names kept, no
wasm-opt, not the shipped package), main at `e901c3b`. Raw 10,813,861 B; the shipped `pkg/` binary is
8.3 MB after wasm-opt and `name` stripping, so use the table for **shares**, not absolute bytes.

| crate | code bytes | share of code |
|---|---:|---:|
| nitro_xml_xlsx | 1,527,930 | 18.6% |
| core | 1,116,949 | 13.6% |
| nitro_xml_docx | 1,067,951 | 13.0% |
| nitro_xml_pptx | 891,462 | 10.9% |
| alloc | 700,426 | 8.5% |
| nitro_xml_opc | 499,663 | 6.1% |
| nitro_xml_wasm | 373,113 | 4.5% |
| serde_json | 280,025 | 3.4% |
| regex_automata + regex_syntax | 354,755 | 4.3% |
| nitro_xml_render | 181,298 | 2.2% |

Code is 8.20 MB of the file; data is 1.20 MB. Word plus PowerPoint crates are about 24% of code before
shared `core`/`alloc` monomorphisations, which bounds what an Excel-only viewer build can drop. The
editor and formula engine are inside `nitro_xml_xlsx`, `nitro_xml_docx` and `nitro_xml_wasm` and are not
yet separable in this profile; M1 continues with per-format Cargo features, then M2 sizes the split.

No performance claim is made here: these are byte counts of one local build.
