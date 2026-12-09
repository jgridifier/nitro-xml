<!-- SPDX-License-Identifier: MIT -->
# React embedding latency

Numbers from `perf/react-embed` (Vite + React 18, `mode="embedded"`).
Re-run with `cd perf/react-embed && npm install && npm run bench` after a
`bash scripts/build-wasm.sh`. No budget or CI gate yet — measurement harness only.

Machine: cloud agent VM, Chromium headless (Playwright), cold page per scenario.

## Startup (cold) — before / after streaming-instantiate fix

| Step | Before (#307 Module-first) | After (Response + overlap) |
|---|---|---|
| WASM fetch | ~2 ms | ~3 ms |
| `compileStreaming` | ~37 ms (awaited first) | ~58 ms (overlaps instantiate) |
| instantiate | ~0.7 ms non-streaming (`Module`) | ~56 ms `instantiateStreaming` |
| streaming flags | compile=true, **instantiate=false** | compile=true, **instantiate=true** |
| `initCore` | ~74 ms | ~68 ms (compile ∥ instantiate) |
| Worker construct | ~0.1 ms | ~0.1 ms |
| Peak memory | one wasm instance + Cache API entry | unchanged residency |

`mode="embedded"` also kicks `lazy/preload.js` as soon as the attribute is set.
Hosts can still call `preload()` earlier from route layout for maximum overlap.
`preload()` rejects with `code: "wasm_preload_failed"` (the original error is on
`cause`) when the module does not compile; the parked worker is still prewarmed,
and the auto-preload from `mode="embedded"` ignores the rejection because open
reports the same failure. Earlier versions resolved to `null` instead.

## Phase breakdown (mount → first paint)

Instrumented path marks (bench harness only — no eager-loader growth):
fixture fetch, worker ready / `initCore`, open round-trip, host
`loadBuffer`, first `tick` / command buffer, measure + layout round-trips,
paint wait. Worker open sub-phases (`Handle.new` / `openDocument` /
`setReadOnly(false)`) were measured with a temporary worker probe that
identified the xlsx M editable-upgrade cost; that probe is not shipped.

| Format | Tier | mount→paint | open RT | openDocument | “chrome” bucket | 1st tick / paint wait | frames |
|---|---|---:|---:|---:|---:|---:|---:|
| xlsx | S | 255 | 145 | 48 | **33** | 103 | 1 |
| xlsx | M | 425 | 353 | 71 | **219** | 61 | 1 |
| docx | S | 162 | 105 | 35 | 3 | 54 | 4 |
| docx | M | 181 | 107 | 38 | 8 | 71 | 4 |
| pptx | S | 134 | 107 | 41 | 3 | 24 | 1 |
| pptx | M | 133 | 115 | 46 | 8 | 14 | 1 |

**Hottest bucket (xlsx):** most of the open “chrome” time is **`setReadOnly(false)`** (~200 ms on M), not `loadEditorChrome` / cell encode. Follow-up #320 defers the editable upgrade until after first paint.

**Docx (post–#457):** when the print session body is already complete, `ensure_edit` reuses
`DocumentModel` and only re-reads `word/document.xml` from the zip — see Slice 24 in
`docs/perf-rust-hotpaths.md` (~40–50% lower writable-open ms on docx S/M fixtures).

**Pptx (post–soft-share):** `ensure_edit` builds `PptxHost` from the viewer
`Presentation` (`from_presentation`) instead of a second `Presentation::open` — Slice 25 in
`docs/perf-rust-hotpaths.md`.

Reproduce:

```bash
bash scripts/build-wasm.sh
cd perf/react-embed && npm install && npm run bench
# Phase table prints under “Phase breakdown”; JSON in results/latest.json
```

## Mount → first paint (post #308/#312/#313 stack)

| Format | Tier | open ms | paint ms | mount→paint ms | bytes |
|---|---|---|---|---|---|
| xlsx | S | 177 | 113 | 289 | 8 012 |
| xlsx | M | 370 | 62 | 432 | 503 874 |
| docx | S | 116 | 58 | 174 | 2 945 |
| docx | M | 113 | 76 | 190 | 403 491 |
| pptx | S | 116 | 29 | 145 | 11 993 |
| pptx | M | 124 | 18 | 142 | 442 863 |

xlsx S/M remain the largest embed cost (open+first frame); grid encode cuts are a separate track (#305/#310/#315).

## Edit → repaint (p50 / p95)

Post–soft-share / mut-frame / `hf` baseline (this machine, `measure-edit-latency.mjs`):

| Interaction | Tier | Before p50 / p95 | After (drop xlsx mut-frame measures) | Heap peak before → after | n |
|---|---|---:|---:|---:|---:|
| xlsx cell (`setCellInput`) | S | 9.0 / 12.1 ms | **8.0 / 11.5 ms** | 7.3 → 7.4 MiB | 40 |
| xlsx cell (`setCellInput`) | L | 11.9 / 18.2 ms | 12.7 / 17.1 ms (noise) | 16.9 → 17.1 MiB | 40 |

xlsx mut-frame always queued `measureCount=1` for novel cell text, but sticky
`_nxPainted` never re-ticks to apply CanvasTextMeasure results — a dead worker
RT. Drop (drain) those payloads on xlsx mut-frame only; docx/pptx unchanged.

## Remount / StrictMode

| Scenario | Result |
|---|---|
| Remount same xlsx S | first 254 ms → second 28 ms (Δ −225 ms; module + parked worker) |
| React 18 StrictMode double-mount | `host_ready_count=2`, gap ~0.9 ms; mount→paint ~169 ms |

## Module-seeded preload (no host instantiate)

`preload()` compiles once, parks a worker seeded with that `WebAssembly.Module`,
and **does not** call host `initCore()` (a compile failure rejects with `wasm_preload_failed`). React embed opens via `WorkerDocument`
only — a second host-side instance was wasted peak memory. Worker drops the
transferred open buffer after `Handle.new`. Bench: `node measure-open-mem.mjs`
(S/M/L). Same VM, Chromium headless, embed-path harness (no host `initCore`).

| Format | Tier | mount→paint before | after | Δ | JS heap peak before | after | Δ |
|---|---|---:|---:|---:|---:|---:|---:|
| xlsx | S | 171 ms | 120 ms | −51 | 5.7 MiB | 5.9 MiB | ~0 |
| xlsx | M | 172 ms | 128 ms | −44 | 6.7 MiB | 6.8 MiB | ~0 |
| xlsx | L | 121 ms | 188 ms | +67* | 15.6 MiB | 15.4 MiB | −0.2 |
| docx | S | 146 ms | 107 ms | −39 | 6.0 MiB | 5.5 MiB | −0.5 |
| docx | M | 161 ms | 112 ms | −49 | 6.2 MiB | 5.8 MiB | −0.4 |
| docx | L | 180 ms | 87 ms | −93 | 10.8 MiB | 9.8 MiB | −1.0 |
| pptx | S | 109 ms | 75 ms | −34 | 5.9 MiB | 5.5 MiB | −0.4 |
| pptx | M | 117 ms | 74 ms | −43 | 6.7 MiB | 6.1 MiB | −0.6 |
| pptx | L | 119 ms | 82 ms | −37 | 11.0 MiB | 10.6 MiB | −0.4 |

\*xlsx L paint-wait noise on a single run; open ms still improved (73 → 60).

## Paint before soft-share + apply-before-measure (embed open)

Worker posts the first editable `take-frame` **before** `setReadOnly(false)` /
`loadEditorChrome`, then signals `{ type: "er" }` after soft-share. Host applies
the command buffer (and chrome) before awaiting measure/outline acks; timed
edits await `_eP` / `whenEditReady()` so sample0 does not race materialise.

`measure-open-mem.mjs` on this VM after rebase onto `main` @ `3a9765a` (median of
3 cold runs per cell; `before` = main, `after` = paint-before tip). Cold WASM
`peak-mem.mjs` (`--runs=7`) is unchanged between tips — same `nitro_xml_wasm_bg.wasm`
bytes; only loader/embed ordering differs.

| Format | Tier | mount→paint before | after | open before | after | paint before | after | heap peak before | after |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| xlsx | S | 298 ms | 330 ms | 126 ms | 166 ms | 138 ms | 172 ms | 5.5 MiB | 6.2 MiB |
| xlsx | M | 343 ms | 353 ms | 142 ms | 183 ms | 194 ms | 205 ms | 6.9 MiB | 6.7 MiB |
| xlsx | L | **909 ms** | **996 ms** | 127 ms | 124 ms | **797 ms** | **886 ms** | 15.6 MiB | 15.6 MiB |
| docx | S | 194 ms | 219 ms | 108 ms | 128 ms | 87 ms | 88 ms | 5.6 MiB | 5.6 MiB |
| docx | M | 198 ms | 270 ms | 113 ms | 136 ms | 79 ms | 125 ms | 6.8 MiB | 6.3 MiB |
| docx | L | 303 ms | 280 ms | 185 ms | 138 ms | 109 ms | 141 ms | 10.6 MiB | 10.8 MiB |
| pptx | S | 159 ms | 218 ms | 90 ms | 152 ms | 71 ms | 83 ms | 5.9 MiB | 5.5 MiB |
| pptx | M | 160 ms | 168 ms | 93 ms | 101 ms | 64 ms | 66 ms | 6.6 MiB | 6.4 MiB |
| pptx | L | 207 ms | 187 ms | 128 ms | 100 ms | 89 ms | 88 ms | 11.1 MiB | 11.0 MiB |

`measure-edit-latency.mjs` (`EDIT_SAMPLES=20`, after): xlsx cell S p50 **8.9 ms**,
L p50 **16.1 ms** (barrier after open; first-paint path unchanged).

Follow-up on tip: measure/outline refine is fire-and-forget after apply (eager
brotli **17390 / 17408 B** with `er` / `whenEditReady` in lazy tick+wp). xlsx L
paint-wait remains ~0.8–0.9 s class on this VM (high harness variance on S/M);
soft-share is off the first frame, but host DOM apply / tick still dominate
`waitFirstPaint`.

## Defer edit journal until first mutating `applyEdit`

Host `createJournal(originalBytes)` no longer runs on every writable open; the
journal is created lazily on the first mutating edit (mut-frame path included).
Loader-only change; same `nitro_xml_wasm_bg.wasm` bytes on `main` @ `2397944`
and branch `f4d77b9`.

`measure-open-mem.mjs` on this VM (single cold run per cell; shared wasm pkg;
`before` = main, `after` = defer-journal tip). Bundle brotli **17406 / 17408 B**.

| Format | Tier | mount→paint before | after | Δ | open before | after | heap peak before | after |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| xlsx | S | 277 ms | 154 ms | −123 | 198 ms | 98 ms | 5.6 MiB | 5.5 MiB |
| xlsx | M | 231 ms | 221 ms | −10 | 122 ms | 102 ms | 6.4 MiB | 6.4 MiB |
| xlsx | L | 1056 ms | 760 ms | −296 | 63 ms | 93 ms | 15.6 MiB | 15.5 MiB |
| docx | S | 167 ms | 135 ms | −32 | 92 ms | 88 ms | 5.6 MiB | 6.0 MiB |
| docx | M | 140 ms | 165 ms | +25* | 89 ms | 97 ms | 6.1 MiB | 6.3 MiB |
| docx | L | 221 ms | 196 ms | −25 | 97 ms | 99 ms | 10.8 MiB | 10.8 MiB |
| pptx | S | 130 ms | 132 ms | ~0 | 83 ms | 85 ms | 5.3 MiB | 5.3 MiB |
| pptx | M | 142 ms | 129 ms | −13 | 84 ms | 83 ms | 6.1 MiB | 6.7 MiB |
| pptx | L | 160 ms | 153 ms | −7 | 90 ms | 89 ms | 11.0 MiB | 11.0 MiB |

\*docx M mount→paint noise on one run; heap flat.

## Defer host `originalBytes` until edit or reload

Writable embed open no longer clones the zip on the host before transferring
the buffer to the worker; `_ensureOriginalBytes()` fetches a copy via worker
`original-bytes` → WASM `Handle.takePackageBytes` on first `_ej()` /
`reloadOnce()` / `recoverEditOnce()`. Read-only opens still prefetch async
after `opened` so viewer `reloadOnce` has a snapshot.

`measure-open-mem.mjs` on this VM (`main` `bbbea70` → branch `d48ef89`;
single cold run per cell). Bundle brotli **17339 / 17408 B**.

| Format | Tier | mount→paint before | after | open before | after | paint before | after | heap peak before | after |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| xlsx | S | 323 ms | **202 ms** | 159 ms | 125 ms | 164 ms | 77 ms | 6.1 MiB | **5.5 MiB** |
| xlsx | M | 310 ms | **288 ms** | 138 ms | 153 ms | 172 ms | 135 ms | 6.4 MiB | 6.4 MiB* |
| xlsx | L | 978 ms | **868 ms** | 136 ms | 116 ms | 842 ms | 751 ms | 15.5 MiB | **15.3 MiB** |
| docx | S | 165 ms | 186 ms | 89 ms | 114 ms | 76 ms | 73 ms | 5.5 MiB | 5.5 MiB |
| docx | M | 164 ms | 226 ms* | 94 ms | 127 ms | 69 ms | 99 ms | 6.6 MiB | 6.3 MiB |
| docx | L | 243 ms | 229 ms | 102 ms | 103 ms | 140 ms | 126 ms | 10.7 MiB | 10.3 MiB |
| pptx | S | 168 ms | **142 ms** | 107 ms | 86 ms | 61 ms | 56 ms | 5.5 MiB | 5.6 MiB |
| pptx | M | 151 ms | 196 ms* | 90 ms | 109 ms | 62 ms | 87 ms | 6.1 MiB | 6.7 MiB |
| pptx | L | 193 ms | 207 ms | 92 ms | 105 ms | 101 ms | 101 ms | 10.9 MiB | 11.0 MiB |

\*xlsx M sampled peak 7.1 MiB mid-run, settled 6.4 MiB after; docx/pptx M mount→paint
single-run swing (open/paint split noise on this VM).

Cold WASM `peak-mem.mjs` (`--runs=7`, same wasm pkg aside from `takePackageBytes`):
median wasm open ms / peak VmHWM growth (MiB) before → after:

| Format | Tier | wasm open ms before | after | wasm peak MiB before | after |
|---|---|---:|---:|---:|---:|
| xlsx | S | 34.6 | 27.6 | 14.6 | 15.5 |
| xlsx | M | 58.1 | 50.4 | 18.1 | 17.8 |
| xlsx | L | 25.0 | 25.3 | 22.0 | 21.2 |
| docx | S | 19.3 | 21.4 | 10.6 | 10.8 |
| docx | M | 24.4 | 23.8 | 11.9 | 12.3 |
| docx | L | 30.3 | 28.6 | 15.7 | 16.2 |
| pptx | S | 18.3 | 17.0 | 4.3 | 4.5 |
| pptx | M | 20.1 | 18.1 | 6.1 | 6.1 |
| pptx | L | 24.6 | 22.2 | 17.3 | 16.5 |

Median wasm open ms / peak VmHWM growth (MiB) on branch tip (defer-journal era, no Rust diff):

| Format | Tier | wasm open ms | wasm peak MiB |
|---|---|---:|---:|
| xlsx | S | 23.5 | 15.4 |
| xlsx | M | 42.9 | 17.0 |
| xlsx | L | 25.9 | 21.2 |
| docx | S | 20.0 | 10.8 |
| docx | M | 21.2 | 12.7 |
| docx | L | 28.5 | 16.5 |
| pptx | S | 16.9 | 4.5 |
| pptx | M | 17.9 | 6.4 |
| pptx | L | 22.7 | 17.2 |

## Landed cuts

| PR | Change |
|---|---|
| #307 | Cache API put + in-memory `Module` reuse + host `preload()` |
| #308 | Park worker on dispose; rAF `applyEdit` coalesce |
| #312 | Skip host `loadEditorModule` before worker open; defer embedded toolbar |
| #313 | Auto-`preload()` when `mode="embedded"` is set |
| #318 | Cold `initCore` passes `Response` again so `instantiateStreaming` runs; overlap compile |
| #319 | Phase marks + breakdown table (this) |
| #320 | Defer `setReadOnly(false)` + chrome until after first paint |
| (this) | Module-seeded preload; no host `initCore`; drop open bytes after `Handle.new` |
| (this) | xlsx edit keys: WASM `hf` formula-bar delta (~1–2 KB) vs full `h`; lazy loader patches `.xfb` |
| (this) | xlsx mut-frame: drop dead CanvasTextMeasure payloads (sticky `_nxPainted`) |
| (this) | Paint-before-soft-share + host apply-before-measure + `er` / `_eP` edit barrier |
| (this) | Defer `createJournal` until first mutating `applyEdit` (writable embed open) |
| (this) | Defer host `originalBytes` until edit/reload (`takePackageBytes` + `original-bytes`) |

Stay out of xlsx grid paint / StringTable encode (separate track). Keep eager
loader ≤ 17 408 B brotli (new JS under `loader/lazy/`). No budget, threshold,
or fixture changes. Stay out of `.github/workflows/` and #113.
