#!/usr/bin/env node
// SPDX-License-Identifier: MIT
/**
 * Large-file perf harness. Opens generated large documents (see scripts/ci/perf/gen-large.mjs: a 300-page report, a
 * 100,000 x 20 sheet, a 50-sheet workbook, a 1,000,000-cell sheet, a 200-slide deck) in real Chromium with the release
 * wasm build and the shipped loader elements (editor mode, as the demo opens them), and records per document:
 *
 *   first_paint_ms       open() call -> first animation frame whose shadow DOM holds page lines / grid cells / a slide
 *   ready_ms, loaded_ms  nitro-ready / nitro-load events (first page usable / everything loaded), same t0
 *   tti_ms               first moment at or after loaded with no main-thread long task for 250 ms
 *   key_p50_ms, key_p95_ms, key_first_ms, key_unpainted
 *                        keydown -> second animation frame after the DOM mutation that shows the typed marker, 20 keys
 *                        90 ms apart (Playwright's own typing cadence). A first key slower than 2 s cuts the plan to 5 keys;
 *                        a key that never paints counts at its budget (25 s first key, 40 s the rest) and shows in key_unpainted.
 *   scroll_frame_p95_ms, scroll_long_tasks, scroll_long_task_ms
 *                        180 frames of programmatic scroll: xlsx wheel events (rows), docx .dom scrollTop (pages)
 *   switch_p50_ms, switch_p95_ms
 *                        20 sheet-tab (xlsx, workbooks with several sheets) or slide-tab (pptx) clicks until the content
 *                        changes and two frames have painted. The pptx slide strip is a row of tabs, not a scrollable
 *                        thumbnail rail, so slide switching is the pptx scroll test.
 *   peak_heap_used_bytes main-thread JS heap peak (CDP Runtime.getHeapUsage every 20 ms, whole run; the document lives in
 *                        the worker, so this is the DOM/JS side only)
 *   early_commit_ms         xlsx: paint latency of the session's first commit, made straight after open (engine possibly still building)
 *   wasm_memory_open_bytes / wasm_memory_commit_bytes  the same, right after open and after the commits
 *   peak_wasm_memory_bytes  linear memory of the loader's wasm instance at the end (it only grows)
 *   commit_first_ms, commit_p50_ms, commit_p95_ms, commit_unpainted
 *                        xlsx: Enter keydown -> second animation frame after the DOM mutation that shows the committed cell.
 *                        The first commit is the cell typed above (it builds the calc engine unless the idle ticks did);
 *                        12 more follow, each a number typed into a cell of column E (which the sheet's formulas read) at
 *                        a new row, 90 ms apart. A commit that never paints counts at 25 s.
 *   save_ms, save_edited_ms  el.save() before and after the typed edit
 *
 * State waits only: the harness never passes an async function to waitForFunction; every wait polls a synchronous
 * predicate over state the page writes from its own callbacks (events, rAF, observers). The only timers are Playwright's
 * typing cadence and the 20 ms heap sampler.
 *
 *   node tests/perf/large-files.mjs [--size smoke|full] [--only id,id] [--out dir] [--chrome path] [--root dir] [--keep]
 *
 * `--root dir` serves another checkout's packages/nitro-xml (a built pkg and loader) in place of this one's, for an
 * interleaved A/B of two builds with the same harness and the same fixtures.
 *
 * Writes <out>/large.{json,jsonl,md}. large.jsonl has rows in the perf/run.mjs shape (mode "large", engine "wasm"), which
 * scripts/ci/perf_history.sh appends to the history. Needs packages/nitro-xml/pkg (scripts/build-wasm.sh) and
 * perf/node_modules (Playwright).
 */
import { createServer } from 'node:http';
import { createReadStream, mkdirSync, readFileSync, mkdtempSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';
import { generate, FIXTURES } from '../../scripts/ci/perf/gen-large.mjs';
import { hostFingerprint } from '../../perf/host.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const argv = process.argv.slice(2);
const flag = (n) => (argv.includes(n) ? argv[argv.indexOf(n) + 1] : null);
// Playwright and the fixtures come from this checkout; the served build can come from another.
const SERVE_ROOT = flag('--root') ?? ROOT;
// Playwright comes from perf/ (the same pinned playwright-core the history runs use).
const { chromium } = createRequire(join(ROOT, 'perf/package.json'))('playwright-core');

const SIZE = flag('--size') ?? 'full';
const ONLY = flag('--only')?.split(',') ?? null;
const OUT = flag('--out') ?? join(tmpdir(), `nitro-large-${process.pid}`);
const CHROME = flag('--chrome') ?? process.env.PERF_CHROME ?? null;
const KEYS = 20;
const KEY_GAP_MS = 90;
const TIMEOUT = 240_000;
const TYPE_BUDGET_MS = 40_000; // after the last key is sent, how long to wait for the remaining keys to paint
const COMMITS = 12; // xlsx commits after the first
const COMMIT_BUDGET_MS = 25_000; // how long a commit may take to paint before it is recorded as stalled
const FIRST_KEY_BUDGET_MS = 25_000; // how long the first key may take to paint before typing is recorded as stalled
const SLOW_KEY_MS = 2_000; // a first key slower than this cuts the plan to SLOW_KEYS keys
const SLOW_KEYS = 5;

// What each fixture is: viewer tag, content selector that proves a first paint, scroll plan.
const KIND = {
  'docx-book': { tag: 'nitro-docx', paint: '.dve-print-line' },
  'xlsx-100kx20': { tag: 'nitro-xlsx', paint: '.xg-c' },
  'xlsx-50sheets': { tag: 'nitro-xlsx', paint: '.xg-c' },
  'xlsx-1m': { tag: 'nitro-xlsx', paint: '.xg-c' },
  'pptx-200': { tag: 'nitro-pptx', paint: '[aria-roledescription=slide]' },
};

const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.wasm': 'application/wasm', '.json': 'application/json' };

const HOST_HTML = readFileSync(join(HERE, 'large-host.html'), 'utf8');

function startServer(fxDir) {
  return new Promise((res) => {
    const s = createServer((req, rsp) => {
      const p = decodeURIComponent(new URL(req.url, 'http://x').pathname);
      let f = null;
      if (p === '/host.html') { rsp.writeHead(200, { 'content-type': 'text/html' }).end(HOST_HTML); return; }
      if (p.startsWith('/fx/')) f = join(fxDir, p.slice(4));
      else if (p.startsWith('/packages/nitro-xml/') || p.startsWith('/perf/pages/')) f = join(SERVE_ROOT, p);
      f = f && normalize(f);
      try {
        if (!f || f.includes('..') || !statSync(f).isFile()) throw new Error('404');
        rsp.writeHead(200, { 'content-type': MIME[extname(f)] ?? 'application/octet-stream', 'cache-control': 'no-store' });
        createReadStream(f).pipe(rsp);
      } catch { rsp.writeHead(404).end('not found'); }
    });
    s.listen(0, '127.0.0.1', () => res({ origin: `http://127.0.0.1:${s.address().port}`, close: () => s.close() }));
  });
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms)); // the heap sampler's interval only
const pct = (xs, p) => {
  if (!xs.length) return null;
  const a = [...xs].sort((x, y) => x - y);
  const i = (a.length - 1) * p, lo = Math.floor(i);
  return a[lo] + (a[Math.ceil(i)] - a[lo]) * (i - lo);
};
const round = (x) => (x == null ? x : Math.round(x * 100) / 100);

/** Linear memory of the loader's wasm instance now (it only grows). */
async function wasmMemory(page) {
  await page.evaluate(() => { window.__lf.wasmMemory = undefined; return window.__wasmMemory(); });
  await until(page, () => window.__lf.wasmMemory !== undefined, null, 'wasm memory');
  return page.evaluate(() => window.__lf.wasmMemory);
}

/** Wait until a synchronous page predicate holds. `fn` must not be async. */
const until = (page, fn, arg, what) =>
  page.waitForFunction(fn, arg, { timeout: TIMEOUT, polling: 100 }).catch((e) => { throw new Error(`${what}: ${e.message.split('\n')[0]}`); });

async function measure(browser, origin, id, fxBytes) {
  const T0 = Date.now();
  const phase = (what) => console.log(`  ${id} ${what} (+${((Date.now() - T0) / 1000).toFixed(1)} s)`);
  const kind = KIND[id];
  const early = kind.tag === 'nitro-xlsx' ? await earlyRun(browser, origin, id) : null;
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 1000 }, deviceScaleFactor: 1 });
  const page = await ctx.newPage();
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('Runtime.enable');
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e.message).slice(0, 200)));
  if (process.env.LF_CONSOLE) page.on('console', (msg) => console.log(`  [page ${msg.type()}] ${msg.text().slice(0, 300)}`));
  let peakHeap = 0, sampling = true;
  const sampler = (async () => {
    while (sampling) {
      try { peakHeap = Math.max(peakHeap, (await cdp.send('Runtime.getHeapUsage')).usedSize); } catch { /* page closing */ }
      await sleep(20);
    }
  })();
  const m = { fixture_bytes: fxBytes };
  if (early != null) m.early_commit_ms = early;
  try {
    await page.goto(`${origin}/host.html?tag=${kind.tag}&paint=${encodeURIComponent(kind.paint)}&fx=${encodeURIComponent(`/fx/${id}.${FIXTURES[id].ext}`)}`, { waitUntil: 'commit' });
    await until(page, () => window.__lf && (window.__lf.phase === 'open' || window.__lf.error), null, `${id} open`);
    const L = await page.evaluate(() => ({ events: window.__lf.events, error: window.__lf.error }));
    if (L.error) throw new Error(`${id}: ${L.error}`);
    Object.assign(m, { first_paint_ms: L.events.first_paint, ready_ms: L.events.ready, loaded_ms: L.events.loaded, tti_ms: L.events.tti });

    phase('open');
    m.wasm_memory_open_bytes = await wasmMemory(page);
    await probe(page, kind.tag, m);
    await saveTime(page, m, 'save_ms');
    phase('saved');
    await scroll(page, kind.tag, m);
    phase('scrolled');
    await typing(page, kind.tag, m);
    phase('typed');
    if (kind.tag === 'nitro-xlsx') {
      await commits(page, m);
      phase('committed');
      m.wasm_memory_commit_bytes = await wasmMemory(page);
    }
    await saveTime(page, m, 'save_edited_ms');
    await page.evaluate(() => window.__wasmMemory());
    await until(page, () => window.__lf.wasmMemory !== undefined, null, 'wasm memory');
    m.peak_wasm_memory_bytes = await page.evaluate(() => window.__lf.wasmMemory);
  } finally {
    sampling = false;
    await sampler;
    m.peak_heap_used_bytes = peakHeap;
    await ctx.close().catch(() => {});
  }
  if (errors.length) m.page_errors = errors.length;
  return m;
}

// ---- per-format probes, scroll, typing, save ---------------------------------------------------------------
/** Size of the document as the viewer sees it (sanity numbers, not metrics): pages / rows / slides. */
async function probe(page, tag, m) {
  const v = await page.evaluate((t) => {
    const sr = window.__el.shadowRoot;
    if (t === 'nitro-docx') return { pages: sr.querySelectorAll('.dve-print-page').length };
    if (t === 'nitro-pptx') return { thumbs: sr.querySelectorAll('[data-testid^="slide-thumb-"]').length };
    return { cells: sr.querySelectorAll('.xg-c').length };
  }, tag);
  m.probe = v;
}

async function scroll(page, tag, m) {
  await page.evaluate(() => { window.__lfScroll(); });
  await until(page, () => window.__lf.scroll && window.__lf.scroll.done, null, 'scroll');
  const r = await page.evaluate(() => window.__lf.scroll);
  if (r.error) throw new Error(`scroll: ${r.error}`);
  Object.assign(m, { scroll_frame_p95_ms: r.frame_p95_ms, scroll_frame_max_ms: r.frame_max_ms, scroll_long_tasks: r.long_tasks, scroll_long_task_ms: r.long_task_ms, scroll_moved: r.moved });
  if (r.switch_n !== undefined) Object.assign(m, { switch_p50_ms: r.switch_p50_ms, switch_p95_ms: r.switch_p95_ms, switch_n: r.switch_n });
}

/** Put the caret / editor where typing lands, wait until the input proxy has focus (a sync state), then type. */
async function typing(page, tag, m) {
  const target = await page.evaluate((t) => {
    const sr = window.__el.shadowRoot;
    const centre = (e) => { const r = e.getBoundingClientRect(); return { x: r.x + Math.min(40, r.width / 2), y: r.y + r.height / 2 }; };
    if (t === 'nitro-xlsx') { // a cell near the top of whatever the grid shows now (the scroll step left it mid-sheet)
      const c = [...sr.querySelectorAll('.xg-c')].find((x) => { const r = x.getBoundingClientRect(); return r.y > 250 && r.width > 20; }); const r = c.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, dbl: false }; }
    if (t === 'nitro-pptx') { const n = [...sr.querySelectorAll('.pptxv-text')]; const c = n.find((x) => x.textContent.length > 20) || n[0]; const r = c.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, dbl: true }; }
    const d = sr.querySelector('.dom').getBoundingClientRect();
    const l = [...sr.querySelectorAll('.dve-print-line')].find((x) => { const r = x.getBoundingClientRect(); return x.textContent.length > 3 && r.y > d.y + 10 && r.bottom < d.bottom - 10; });
    return { ...centre(l), dbl: false };
  }, tag);
  const engaged = () => window.__el.shadowRoot.activeElement?.tagName === 'TEXTAREA';
  for (let attempt = 0; attempt < 3; attempt++) {
    await (target.dbl ? page.mouse.dblclick(target.x, target.y) : page.mouse.click(target.x, target.y));
    if (await page.waitForFunction(engaged, null, { timeout: 5000, polling: 50 }).then(() => true, () => false)) break;
  }
  await page.evaluate(() => window.__lfTypeArm());
  const t0 = Date.now();
  const painted = (n, ms) => page.waitForFunction((k) => window.__lf.typing.painted.length >= k, n, { timeout: Math.max(1000, ms), polling: 50 }).then(() => true, () => false);
  // Key 1 alone first: an editor that needs seconds per key (a very long document re-laid out per edit) would otherwise queue
  // 20 keys behind each other for minutes. Slow editors get 5 keys; the rest of the plan (20 keys, 90 ms apart) is unchanged.
  await page.keyboard.press('Z');
  const first = await painted(1, FIRST_KEY_BUDGET_MS);
  let planned = KEYS;
  if (first) {
    const k1 = await page.evaluate(() => window.__lf.typing.painted[0] - window.__lf.typing.keys[0]);
    if (k1 > SLOW_KEY_MS) planned = SLOW_KEYS;
    await page.keyboard.type('Z'.repeat(planned - 1), { delay: KEY_GAP_MS });
    await painted(planned, TYPE_BUDGET_MS);
  } else planned = 1;
  const T = await page.evaluate(() => ({ keys: window.__lf.typing.keys, painted: window.__lf.typing.painted }));
  const lat = T.painted.map((p, i) => p - T.keys[i]);
  m.keys_planned = planned;
  m.key_unpainted = planned - lat.length;
  // A key that never painted within the budget counts at the budget (censored), so a stalled editor shows as a large number
  // in the history instead of a missing one.
  const cens = [...lat, ...Array(planned - lat.length).fill(first ? TYPE_BUDGET_MS : FIRST_KEY_BUDGET_MS)];
  m.key_first_ms = cens[0];
  m.key_p50_ms = pct(cens, 0.5);
  m.key_p95_ms = pct(cens, 0.95);
  m.key_max_ms = Math.max(...cens);
  m.typing_total_ms = Date.now() - t0;
}

/** xlsx commits: Enter on the cell typed by `typing`, then COMMITS numbers typed into column E, one cell lower each time. */
async function commits(page, m) {
  const spot = await page.evaluate(() => {
    const sr = window.__el.shadowRoot;
    const e = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => h.textContent.trim() === 'E');
    const cells = [...sr.querySelectorAll('.xg-c')].map((c) => c.getBoundingClientRect()).filter((r) => r.y > 250 && r.width > 20);
    if (!e || !cells.length) return null;
    const r = e.getBoundingClientRect();
    return { x: r.x + r.width / 2, y: cells[0].y + cells[0].height / 2 + 2 * cells[0].height, h: cells[0].height };
  });
  if (!spot) throw new Error('commits: no column E header or grid cell to click');
  await page.evaluate(() => window.__lfCommitArm());
  const painted = (n) => page.waitForFunction((k) => window.__lf.commit.painted.length >= k, n, { timeout: COMMIT_BUDGET_MS, polling: 20 }).then(() => true, () => false);
  await page.keyboard.press('Enter');
  let ok = await painted(1);
  for (let k = 1; ok && k <= COMMITS; k++) {
    await page.mouse.click(spot.x, spot.y + k * spot.h);
    await page.keyboard.type(`Z${k}`, { delay: KEY_GAP_MS });
    await page.keyboard.press('Enter');
    ok = await painted(k + 1);
  }
  const C = await page.evaluate(() => ({ enters: window.__lf.commit.enters, painted: window.__lf.commit.painted }));
  const lat = C.painted.map((p, i) => p - C.enters[i]);
  const planned = COMMITS + 1;
  m.commit_unpainted = planned - lat.length;
  const cens = [...lat, ...Array(planned - lat.length).fill(COMMIT_BUDGET_MS)];
  m.commit_first_ms = cens[0];
  m.commit_p50_ms = pct(cens.slice(1), 0.5);
  m.commit_p95_ms = pct(cens.slice(1), 0.95);
}

/**
 * The first commit of the session, straight after open: the cell is typed and Enter pressed while a calculation
 * engine, if the build has one, is still being made. Records how long the committed cell takes to paint.
 */
async function earlyCommit(page) {
  const spot = await page.evaluate(() => {
    const sr = window.__el.shadowRoot;
    const e = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => h.textContent.trim() === 'E');
    const cells = [...sr.querySelectorAll('.xg-c')].map((c) => c.getBoundingClientRect()).filter((r) => r.y > 250 && r.width > 20);
    if (!e || !cells.length) return null;
    const r = e.getBoundingClientRect();
    return { x: r.x + r.width / 2, y: cells[0].y + cells[0].height / 2 + 6 * cells[0].height };
  });
  if (!spot) throw new Error('earlyCommit: no column E header or grid cell to click');
  await page.evaluate(() => window.__lfCommitArm());
  await page.mouse.click(spot.x, spot.y);
  await page.keyboard.type('Z0', { delay: KEY_GAP_MS });
  await page.keyboard.press('Enter');
  const ok = await page.waitForFunction(() => window.__lf.commit.painted.length >= 1, null, { timeout: COMMIT_BUDGET_MS, polling: 20 }).then(() => true, () => false);
  const C = await page.evaluate(() => ({ enter: window.__lf.commit.enters[0], painted: window.__lf.commit.painted[0] }));
  return ok ? C.painted - C.enter : COMMIT_BUDGET_MS;
}

/** The early commit on a page of its own: an edited document is slow to save, which would colour everything after it. */
async function earlyRun(browser, origin, id) {
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 1000 }, deviceScaleFactor: 1 });
  try {
    const page = await ctx.newPage();
    await page.goto(`${origin}/host.html?tag=${KIND[id].tag}&paint=${encodeURIComponent(KIND[id].paint)}&fx=${encodeURIComponent(`/fx/${id}.${FIXTURES[id].ext}`)}`, { waitUntil: 'commit' });
    await until(page, () => window.__lf && (window.__lf.phase === 'open' || window.__lf.error), null, `${id} early open`);
    return await earlyCommit(page);
  } finally {
    await ctx.close().catch(() => {});
  }
}

async function saveTime(page, m, key) {
  const r = await page.evaluate(() => window.__lfSave());
  m[key] = r.ms;
  m[key.replace('_ms', '_bytes')] = r.bytes;
}

// ---- main --------------------------------------------------------------------------------------------------
mkdirSync(OUT, { recursive: true });
const fxDir = mkdtempSync(join(tmpdir(), 'nitro-large-fx-'));
const gen = generate(fxDir, SIZE, ONLY);
for (const g of gen) console.log(`generated ${g.id} ${(g.bytes / 1048576).toFixed(1)} MiB in ${g.ms} ms`);
const server = await startServer(fxDir);
const browser = await chromium.launch({
  headless: true,
  ...(CHROME ? { executablePath: CHROME } : { channel: 'chromium' }),
  args: ['--enable-precise-memory-info', '--no-sandbox', '--disable-renderer-backgrounding', '--disable-background-timer-throttling', '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'],
});
const chromeVersion = browser.version();
const results = {};
let failed = 0;
try {
  for (const g of gen) {
    const t0 = Date.now();
    try {
      results[g.id] = await measure(browser, server.origin, g.id, g.bytes);
      console.log(`${g.id}: ${JSON.stringify(results[g.id])} (${((Date.now() - t0) / 1000).toFixed(0)} s)`);
    } catch (e) {
      failed++;
      console.error(`FAIL ${g.id}: ${e.message}`);
    }
  }
} finally {
  await browser.close();
  server.close();
  if (!argv.includes('--keep')) rmSync(fxDir, { recursive: true, force: true });
}

const host = hostFingerprint(chromeVersion);
// History fixture ids: large-<id> at full size, large-smoke-<id> at smoke size (different bytes must never share an id).
const histId = (id) => `large-${SIZE === 'full' ? '' : `${SIZE}-`}${id}`;
const rows = Object.entries(results).map(([id, m]) => {
  const { probe: _p, fixture_bytes: _b, ...metrics } = m;
  return { fixture: histId(id), format: KIND[id].tag.slice(6), tier: 'LARGE', engine: 'wasm', mode: 'large', cpuThrottle: 1, iteration: 0, chrome: chromeVersion, host, metrics: Object.fromEntries(Object.entries(metrics).filter(([, v]) => typeof v === 'number').map(([k, v]) => [k, round(v)])) };
});
writeFileSync(join(OUT, 'large.json'), JSON.stringify({ size: SIZE, chrome: chromeVersion, date: new Date().toISOString(), results }, null, 2));
writeFileSync(join(OUT, 'large.jsonl'), rows.map((r) => JSON.stringify(r)).join('\n') + (rows.length ? '\n' : ''));

// Job-summary table: one row per document, informational (no gate reads it).
const f0 = (x) => (x == null ? '-' : Math.round(x).toLocaleString('en-US'));
const mib = (x) => (x == null ? '-' : (x / 1048576).toFixed(0));
const md = [`### Large-file perf (${SIZE}, informational: no gate yet)`, '',
  '| document | size MiB | first paint ms | loaded ms | TTI ms | key p50 / p95 ms | keys unpainted | commit first / p50 / p95 ms | scroll frame p95 ms | scroll long tasks | switch p50 / p95 ms | save ms | peak JS heap MiB | wasm mem MiB |',
  '|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|'];
for (const [id, m] of Object.entries(results)) {
  md.push(`| ${histId(id)} | ${mib(m.fixture_bytes)} | ${f0(m.first_paint_ms)} | ${f0(m.loaded_ms)} | ${f0(m.tti_ms)} | ${f0(m.key_p50_ms)} / ${f0(m.key_p95_ms)} | ${m.key_unpainted ?? '-'} | ${m.commit_first_ms == null ? '-' : `${f0(m.commit_first_ms)} / ${f0(m.commit_p50_ms)} / ${f0(m.commit_p95_ms)}`} | ${f0(m.scroll_frame_p95_ms)} | ${m.scroll_long_tasks ?? '-'} | ${m.switch_p50_ms == null ? '-' : `${f0(m.switch_p50_ms)} / ${f0(m.switch_p95_ms)}`} | ${f0(m.save_ms)} | ${mib(m.peak_heap_used_bytes)} | ${mib(m.peak_wasm_memory_bytes)} |`);
}
writeFileSync(join(OUT, 'large.md'), md.join('\n') + '\n');
console.log(`wrote ${join(OUT, 'large.jsonl')} (${rows.length} rows)`);
if (failed) process.exit(1);
