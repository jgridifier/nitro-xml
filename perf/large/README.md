# Large-file time + memory baseline

Harness for the speed/memory workstream (large-xlsx first view first). Fixtures are
built on demand by `fixtures/gen/generate.py` — L/XL packages are **not** committed.

## Generate fixtures

```bash
python3 fixtures/gen/generate.py \
  --id gen-xlsx-cells-100k \
  --id gen-xlsx-cells-1m \
  --id gen-docx-pages-500 \
  --id gen-pptx-slides-200
```

## Native baseline (time + peak RSS)

```bash
cargo run --release --manifest-path perf/large/Cargo.toml -- \
  --xlsx-small fixtures/generated/xlsx/cells_100k.xlsx \
  --xlsx fixtures/generated/xlsx/cells_1m.xlsx \
  --docx fixtures/generated/docx/pages_500.docx \
  --pptx fixtures/generated/pptx/slides_200.pptx \
  --runs 7
```

Run one fixture per process when comparing RSS (VmHWM is process-lifetime).

## WASM open baseline

```bash
bash scripts/build-wasm.sh
node perf/large/wasm-baseline.mjs fixtures/generated/xlsx/cells_1m.xlsx 5
```

## TS vs WASM cold open (report-only)

Compares upstream ooxml-core open/parse entry points with Nitro `Handle.openDocument`
on the S/M/L/XL fixtures. Emits medians and a 95% bootstrap CI of the WASM/TS ratio.
**Does not arm** `perf_beats_ts.sh`.

```bash
node --expose-gc perf/large/ts-vs-wasm.mjs
# or via the M1 collector (also runs native/wasm/bundle):
bash perf/large/collect-m1-report.sh
```

## Streaming first-paint harness (#733, internal numbers only)

Yardstick for the streaming tickets (#622): time to first painted grid and bytes fetched before
first paint for a workbook served (a) by a Range-capable local HTTP server and (b) from a local
path in Node. Today's loader does a full `fetch` + `arrayBuffer()`, so bytes-before-paint equals
the file size; later tickets move that number. Not CI-gated; do not quote in README/Pages.

```bash
bash scripts/build-wasm.sh && (cd perf && npm ci)
python3 fixtures/gen/generate.py --id gen-xlsx-cells-1m --id gen-xlsx-xl-a

node perf/large/range-first-paint.mjs fixtures/generated/xlsx/cells_1m.xlsx --runs 10
node perf/large/range-first-paint.mjs fixtures/generated/xlsx/xl_a.xlsx --runs 10 --rtt-ms 40 --kbps 20000
```

Options: `--mode=http|file|both`, `--rtt-ms` / `--kbps` (injected latency and bandwidth cap, passed
to the server), `--port` (default 4560), `--bootstrap`, `--seed`, `--chromium-path`.

- **http**: Chromium via Playwright (fresh context per run, cache disabled). Timed from the
  `loadUrl()` call (WASM init excluded) to the first of the `nitro-ready` event (#614, used when
  the loader emits it) or the first `.xg-root` in the element's shadow DOM. Bytes are CDP
  `dataReceived` for the fixture up to that moment.
- **file**: Node reads the path, then `Handle.openDocument` + first `prepareFrame()`.
- Peak JS heap is main-thread only (CDP `Runtime.getHeapUsage` sampled every 25 ms in http; `heapUsed`
  in file). WASM memory is the main-thread instance's linear memory at paint; the worker's
  instance is not observable from the page.
- Output: JSON on stdout (median, 95% percentile-bootstrap CI via `perf/stats.mjs`, raw samples);
  a summary on stderr. A failed load throws with `first_paint_failed`; nothing is retried.

`range-server.mjs` is standalone too: `node perf/large/range-server.mjs --root=<dir> --port=4560
--rtt-ms=40 --kbps=20000` (GET/HEAD, single Range, 206/416, ETag, If-Range, If-None-Match).
Its tests (`node --test perf/large/range-first-paint.test.mjs`) run from `scripts/ci/bundle_budget.sh`.
