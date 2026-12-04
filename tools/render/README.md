<!-- SPDX-License-Identifier: MIT -->
# nitro-render: headless PNG / PDF of .docx, .xlsx, .pptx (#223, part 1)

Lets an agent look at a document. It opens the file in the shipped viewer (the same Rust/WASM painters) in headless Chromium, one page, slide or sheet at a time.

```bash
python3 tools/render/nitro_render.py deck.pptx   --out out --range 2-4 --format png,pdf
python3 tools/render/nitro_render.py report.docx --out out --format pdf
python3 tools/render/nitro_render.py book.xlsx   --out out --viewport 1440x900 --scale 2
```

Or from Python: `from nitro_render import render; render(path, out_dir, ('png', 'pdf'), '1-3')` returns the files written.

| Format | Unit | PNG | PDF |
|---|---|---|---|
| docx | page | one per page, the page box | one file, the selected pages (print CSS, page size of the first page) |
| pptx | slide | one per slide at native size (`--scale` for DPR) | one file per slide |
| xlsx | sheet | the first viewport of each sheet (`--viewport`) | one file per sheet |

`--range` is 1-based (`2-4,7`); out-of-range is an error. Chrome uses Playwright's matching headless shell or full Chromium when installed, then an executable Chromium in the configured/default Playwright cache (headless shells preferred, newest revision first), then a system Chrome/Chromium on `PATH`. If none exists, Playwright reports its normal browser-install error. Set `NITRO_RENDER_CHROME` (or `HOST_API_CHROME`) to use another binary; an explicit path takes precedence and launch errors are not retried with a different browser. Needs `packages/nitro-xml/pkg` (`bash scripts/build-wasm.sh`) and the Python `playwright` package.

## Not done yet (why the issue stays open)
- **A browser is still required.** The painters emit DOM, so a browser-free renderer would need a Rust rasteriser for the command buffer, a separate and much larger piece of work.
- xlsx renders the first viewport of each sheet, not the whole used range, and shows the A1 selection.
- docx waits for layout to settle (tens of seconds on big files) and fails loudly when it does not (`poi-bug65649.docx` times out in `setPosition`).
- PDFs per slide/sheet are not merged (no PDF library dependency).

Test: `python3 scripts/e2e/host-api/headless_render.py` (also runs in `host-api-e2e`).

Browser discovery regression tests (no browser or WASM build needed): `python3 -m unittest discover -s tools/render -p 'test_*.py'`.
