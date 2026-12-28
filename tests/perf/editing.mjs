#!/usr/bin/env node
// SPDX-License-Identifier: MIT
/**
 * What editing feels like, in milliseconds: the full Excel and PowerPoint demos (ribbon, rail, status bar) in real
 * Chromium, driven with real key and mouse input on the product-test files and on large generated ones.
 *
 * Catches: an edit that is fast in the engine and slow on the screen (the native drivers in tools/product-test time the
 * engine only; they cannot see a ribbon rebuild, an extra worker round trip or a second layout pass).
 *
 * Per action, over N repeats:
 *   seen     input event -> end of the first frame that shows the result (p50 / p95). At 60 Hz the best possible is one
 *            frame, about 17 ms.
 *   settled  input event -> end of the last frame that changed anything on the page (ribbon state, status bar, thumbnail)
 *   long     main-thread tasks over 50 ms during the action
 *
 *   node tests/perf/editing.mjs [--only xlsx|pptx|<scenario id>] [--out dir] [--chrome path] [--no-large]
 *
 * Needs packages/nitro-xml/pkg (scripts/build-wasm.sh) and perf/node_modules. Informational: a scenario that cannot run
 * prints FAIL and the rest go on; exit 1 only when nothing could be measured. Waits are on page state; the 250 ms of quiet
 * that ends an action is part of what "settled" means.
 */
import { createServer } from 'node:http';
import { createReadStream, mkdirSync, mkdtempSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';
import { generate } from '../../scripts/ci/perf/gen-large.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../..');
const { chromium } = createRequire(join(ROOT, 'perf/package.json'))('playwright-core');
const argv = process.argv.slice(2);
const flag = (n) => (argv.includes(n) ? argv[argv.indexOf(n) + 1] : null);
const ONLY = flag('--only');
const OUT = flag('--out') ?? join(tmpdir(), `nitro-editing-${process.pid}`);
const CHROME = flag('--chrome') ?? process.env.PERF_CHROME ?? null;
const LARGE = !argv.includes('--no-large');
const N = 15; // repeats per action
const PT = join(ROOT, 'fixtures/product-test');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.json': 'application/json', '.svg': 'image/svg+xml' };

/** The demo site with its sample file swapped for `file`, so the page under test is exactly the shipped one. */
function serve(file) {
	const roots = [['/demo/nitro-xml/', join(ROOT, 'packages/nitro-xml')], ['/demo/', join(ROOT, 'demo')]];
	return new Promise((res) => {
		const s = createServer((req, rsp) => {
			const p = decodeURIComponent(new URL(req.url, 'http://x').pathname);
			let f = null;
			if (/^\/demo\/samples\/(sample|deck)\.(xlsx|pptx)$/.test(p)) f = file;
			else for (const [prefix, dir] of roots) if (p.startsWith(prefix)) { f = normalize(join(dir, p.slice(prefix.length))); if (!f.startsWith(dir)) f = null; break; }
			try {
				if (!f || !statSync(f).isFile()) throw new Error('404');
				rsp.writeHead(200, { 'content-type': MIME[extname(f)] ?? 'application/octet-stream', 'cache-control': 'no-store' });
				createReadStream(f).pipe(rsp);
			} catch { rsp.writeHead(404).end('not found'); }
		});
		s.listen(0, '127.0.0.1', () => res({ url: `http://127.0.0.1:${s.address().port}/demo`, close: () => s.close() }));
	});
}

/** Page side: one action at a time. `__arm(what)` starts a watch; the first input event after it sets the clock. */
const RECORDER = () => {
	const ch = new MessageChannel();
	const due = [];
	ch.port1.onmessage = () => { const now = performance.now(); for (const fn of due.splice(0)) fn(now); };
	// A task posted from inside rAF runs once that frame has been rendered.
	const painted = (fn) => requestAnimationFrame(() => { due.push(fn); ch.port2.postMessage(0); });
	const longs = [];
	new PerformanceObserver((l) => { for (const e of l.getEntries()) longs.push([e.startTime, e.duration]); }).observe({ type: 'longtask', buffered: true });
	let w = null;
	const input = (e) => { if (w && w.t0 === null && (w.on === null || w.on.includes(e.type))) w.t0 = e.timeStamp; };
	for (const t of ['keydown', 'mousedown', 'pointerdown', 'pointermove', 'wheel']) window.addEventListener(t, input, { capture: true, passive: true });
	const probes = {
		any: () => ++window.__n,
		name: () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name')?.value,
		edit: () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-edit')?.textContent,
		cells: () => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-c')].map((c) => c.outerHTML).join('|'),
		slide: () => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-element-id]')].map((e) => { const r = e.getBoundingClientRect(); return `${e.getAttribute('data-element-id')}:${e.textContent.length}:${Math.round(r.x * 4)},${Math.round(r.y * 4)},${Math.round(r.width * 4)}`; }).join('|'),
		slidehtml: () => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-element-id]')].map((e) => e.outerHTML).join('').replace(/blob:[^"']*/g, ''),
		menu: () => [...document.querySelectorAll('[role=menu],[role=listbox],[role=dialog]')].filter((m) => m.getClientRects().length).length,
	};
	window.__n = 0;
	const check = () => {
		if (!w || w.t0 === null) return;
		const me = w;
		if (me.first === null && !me.seeing && probes[me.what]() !== me.before) {
			me.seeing = true;
			painted((now) => { me.first = now; });
		}
		if (!me.marking) { me.marking = true; painted((now) => { me.last = now; me.marking = false; }); }
	};
	const mo = new MutationObserver(check);
	const opts = { subtree: true, childList: true, attributes: true, characterData: true };
	window.__watch = () => { mo.disconnect(); mo.observe(document, opts); for (const e of document.querySelectorAll('nitro-xlsx,nitro-pptx')) mo.observe(e.shadowRoot, opts); };
	window.__arm = (what, on) => { w = { what, on: on ?? null, before: probes[what](), t0: null, first: null, last: null, seeing: false, marking: false }; };
	window.__quiet = () => { if (!w || w.t0 === null) return false; const now = performance.now(); return !w.marking && now - Math.max(w.t0, w.last ?? 0) > 250; };
	window.__done = () => { const r = w; w = null; const end = r.last ?? r.t0; return { seen: r.first === null ? null : r.first - r.t0, settled: r.last === null ? null : r.last - r.t0, long: longs.filter(([s, d]) => s + d > r.t0 && s < end).map(([, d]) => d) }; };
	// Frame gaps while something continuous (a drag, a scroll) runs.
	window.__frames = () => { const g = []; let last = null, on = true; const f = (t) => { if (last !== null) g.push(t - last); last = t; if (on) requestAnimationFrame(f); }; requestAnimationFrame(f); return () => { on = false; return g; }; };
};

const T = { timeout: 60_000, polling: 'raf' };
const pct = (xs, p) => { const a = [...xs].sort((x, y) => x - y); return a.length ? a[Math.min(a.length - 1, Math.floor(a.length * p))] : null; };
const rows = [];

function actions(page, file) {
	return async (name, what, act, n = N, on = null) => {
		const seen = [], settled = [], long = [];
		let missed = 0;
		try {
			for (let i = 0; i < n; i++) {
				await page.evaluate(([w, o]) => window.__arm(w, o), [what, on]);
				await act(i);
				await page.waitForFunction(() => window.__quiet(), null, { timeout: 20_000, polling: 'raf' });
				const r = await page.evaluate(() => window.__done());
				if (r.seen === null) missed++; else seen.push(r.seen);
				if (r.settled !== null) settled.push(r.settled);
				long.push(...r.long);
			}
		} catch (e) { console.error(`FAIL ${file} ${name}: ${String(e.message).split('\n')[0]}`); }
		if (!seen.length) { console.error(`FAIL ${file} ${name}: nothing seen (${missed} of ${n} without a visible change)`); return; }
		const r = { file, name, n: seen.length, missed, seen_p50: pct(seen, 0.5), seen_p95: pct(seen, 0.95), settled_p50: pct(settled, 0.5), settled_p95: pct(settled, 0.95), long: long.length, long_max: long.length ? Math.max(...long) : 0 };
		rows.push(r);
		console.log(`editing ${file} | ${name}: seen p50 ${r.seen_p50.toFixed(0)} p95 ${r.seen_p95.toFixed(0)} | settled p50 ${r.settled_p50.toFixed(0)} p95 ${r.settled_p95.toFixed(0)} | long ${r.long} (max ${r.long_max.toFixed(0)})${missed ? ` | ${missed} missed` : ''}`);
	};
}
async function smooth(page, file, name, act) {
	try {
		await page.evaluate(() => { window.__stop = window.__frames(); });
		await act();
		const g = await page.evaluate(() => window.__stop());
		const r = { file, name, n: g.length, frame_p50: pct(g, 0.5), frame_p95: pct(g, 0.95), frame_max: Math.max(...g), dropped: g.filter((x) => x > 25).length };
		rows.push(r);
		console.log(`editing ${file} | ${name}: frames ${r.n}, p50 ${r.frame_p50.toFixed(1)} p95 ${r.frame_p95.toFixed(1)} max ${r.frame_max.toFixed(1)} ms, ${r.dropped} over 25 ms`);
	} catch (e) { console.error(`FAIL ${file} ${name}: ${String(e.message).split('\n')[0]}`); }
}

async function open(browser, format, file) {
	const site = await serve(file);
	const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
	const page = await ctx.newPage();
	page.on('dialog', (d) => d.accept().catch(() => {}));
	await page.addInitScript(RECORDER);
	await page.goto(`${site.url}/${format}-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction((f) => {
		const sr = document.querySelector(`nitro-${f}`)?.shadowRoot;
		return !!sr && (f === 'xlsx' ? sr.querySelector('.xg-c') && sr.querySelector('.xfb-name') : sr.querySelector('.pptxv-para span')) && document.querySelector('.ox [role=tab]');
	}, format, T);
	// Open-time work is over when no main-thread mutation shows for a second (the calc engine warms in the worker).
	await page.evaluate(() => { window.__watch(); window.__arm('any', ['none']); });
	await page.waitForTimeout(3000);
	return { page, close: async () => { await ctx.close().catch(() => {}); site.close(); } };
}

const nameBox = async (page, ref) => {
	const nb = page.locator('nitro-xlsx .xfb-name');
	await nb.click();
	await nb.fill(ref);
	await page.evaluate(() => { window.__went = null; document.querySelector('nitro-xlsx').addEventListener('nitro-goto', (e) => { window.__went = e.detail.target; }, { once: true }); });
	await nb.press('Enter');
	// The box shows what was typed, and the sheet has the focus, from the start: the go-to is done when the page says so. Keys typed
	// sooner wait for it, which would count its time as theirs.
	try {
		await page.waitForFunction((r) => { const sr = document.querySelector('nitro-xlsx').shadowRoot; const nb = sr.querySelector('.xfb-name'); return nb && window.__went === r && sr.activeElement !== nb && [r, r.split(':')[0]].includes(nb.value); }, ref, { ...T, timeout: 10_000 });
	} catch {
		const seen = await page.evaluate(() => { const sr = document.querySelector('nitro-xlsx').shadowRoot; const d = document.querySelector('dialog[open]'); return { name: sr.querySelector('.xfb-name')?.value, focus: sr.activeElement?.className ?? null, edit: sr.querySelector('.xg-edit')?.textContent ?? null, message: d ? d.textContent.slice(0, 120) : null }; });
		throw new Error(`the Name Box did not go to ${ref}: ${JSON.stringify(seen)}`);
	}
};

/** `input` is a cell the model reads (a commit there ripples); `text` a free cell; `range` a block to format. */
async function xlsx(browser, id, file, { sheet, input, values, text, range, large = false }) {
	const { page, close } = await open(browser, 'xlsx', file);
	try {
		const act = actions(page, id);
		const tab = async (name) => page.locator('.ox [role=tab]', { hasText: name }).last().click();
		if (sheet) { await tab(sheet); await page.waitForTimeout(500); }
		await nameBox(page, text);
		await act('move with an arrow key', 'name', (i) => page.keyboard.press(i % 2 ? 'ArrowUp' : 'ArrowDown'));
		await nameBox(page, text);
		await act('type a character in a cell', 'edit', (i) => page.keyboard.press('abcdefghijklmnopqrstuvwxyz'[i]));
		await page.keyboard.press('Escape');
		await act('commit a value the model uses', 'cells', async (i) => {
			await nameBox(page, input);
			await page.keyboard.type(String(values[i % values.length]));
			await page.evaluate(() => window.__arm('cells', ['keydown'])); // the clock starts at Enter
			await page.keyboard.press('Enter');
		}, 10);
		await act('undo that', 'cells', () => page.keyboard.press('Control+z'), 5);
		await nameBox(page, range);
		await act('bold a range (Ctrl+B)', 'cells', () => page.keyboard.press('Control+b'), 10);
		await act('open the Borders menu', 'menu', async (i) => { if (i) { await page.keyboard.press('Escape'); await page.evaluate(() => window.__arm('menu', ['pointerdown', 'mousedown'])); } await page.locator('.ox button[aria-label^="Borders options"]').click(); }, 8);
		await page.keyboard.press('Escape');
		await nameBox(page, input);
		if (!large) await act('insert a row', 'cells', async () => { await page.keyboard.press('Shift+Space'); await page.evaluate(() => window.__arm('cells', ['keydown'])); await page.keyboard.press('Control+Shift+Equal'); }, 6);
		if (!large) await act('switch sheet', 'cells', (i) => page.keyboard.press(i % 2 ? 'Control+PageUp' : 'Control+PageDown'), 8);
		const box = await page.locator('nitro-xlsx').boundingBox();
		await smooth(page, id, 'scroll with the wheel', async () => { await page.mouse.move(box.x + 500, box.y + 350); for (let i = 0; i < 60; i++) { await page.mouse.wheel(0, 100); await page.waitForTimeout(8); } });
		await smooth(page, id, 'drag to select cells', async () => { await page.mouse.move(box.x + 200, box.y + 150); await page.mouse.down(); for (let i = 0; i < 60; i++) await page.mouse.move(box.x + 200 + i * 10, box.y + 150 + i * 5); await page.mouse.up(); });
	} finally { await close(); }
}
async function pptx(browser, id, file, { slide }) {
	const { page, close } = await open(browser, 'pptx', file);
	try {
		const act = actions(page, id);
		const sr = 'nitro-pptx';
		for (let i = 0; i < slide; i++) { await page.keyboard.press('PageDown'); await page.waitForTimeout(200); }
		const text = await page.evaluate(() => { const t = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-element-id] .pptxv-para span')].filter((e) => e.textContent.trim().length > 6).sort((a, b) => b.textContent.length - a.textContent.length)[0].getBoundingClientRect(); return { x: t.left + Math.min(30, t.width / 2), y: t.top + t.height / 2 }; });
		await page.mouse.click(text.x, text.y);
		await page.waitForTimeout(600);
		await act('type a character', 'slide', (i) => page.keyboard.press('abcdefghijklmnopqrstuvwxyz'[i]));
		await act('new bullet (Enter)', 'slidehtml', () => page.keyboard.press('Enter'), 4);
		await page.keyboard.press('Control+a');
		await act('bold the text (Ctrl+B)', 'slidehtml', () => page.keyboard.press('Control+b'), 8);
		await page.keyboard.press('Escape');
		await page.waitForTimeout(300);
		await act('nudge a shape (arrow)', 'slide', () => page.keyboard.press('ArrowRight'));
		await act('undo', 'slide', () => page.keyboard.press('Control+z'), 8);
		await act('duplicate a shape (Ctrl+D)', 'slide', () => page.keyboard.press('Control+d'), 6);
		await smooth(page, id, 'drag a shape', async () => {
			const b = await page.evaluate(() => { const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel'); const r = s.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + 1 }; });
			await page.mouse.move(b.x, b.y); await page.mouse.down();
			for (let i = 0; i < 90; i++) await page.mouse.move(b.x + i * 2, b.y + i);
			await page.mouse.up();
		});
		// While the dragged shape is still selected: with nothing selected the button is off.
		await act('open Shape Fill', 'menu', async (i) => { if (i) { await page.keyboard.press('Escape'); await page.evaluate(() => window.__arm('menu', ['pointerdown', 'mousedown'])); } await page.locator('.ox button[aria-label^="Shape Fill"], .ox button[aria-label^="Shape fill"]').filter({ visible: true }).last().click({ timeout: 4000 }); }, 6);
		await page.keyboard.press('Escape');
		await act('new slide (Ctrl+M)', 'slide', () => page.keyboard.press('Control+m'), 4);
		await act('change slide (PageUp)', 'slide', () => page.keyboard.press('PageUp'), 8);
	} finally { await close(); }
}

mkdirSync(OUT, { recursive: true });
const tmp = mkdtempSync(join(tmpdir(), 'nitro-editing-'));
const want = (id, f) => !ONLY || ONLY === id || ONLY === f;
if (LARGE) generate(tmp, 'full', ['xlsx-100kx20', 'pptx-200'].filter((x) => want(x, x.slice(0, 4))));
const browser = await chromium.launch({ headless: true, ...(CHROME ? { executablePath: CHROME } : { channel: 'chromium' }), args: ['--no-sandbox', '--disable-renderer-backgrounding'] });
const chrome = browser.version();
const jobs = [
	['three-statement', 'xlsx', (id) => xlsx(browser, id, join(PT, 'xlsx/three_statement.xlsx'), { input: 'F4', values: [0.13, 0.11, 0.14, 0.12], text: 'L20', range: 'F4:J11' })],
	['dcf', 'xlsx', (id) => xlsx(browser, id, join(PT, 'xlsx/dcf.xlsx'), { input: 'B6', values: [0.041, 0.043, 0.045, 0.042], text: 'L30', range: 'A4:F14' })],
	['pitch-deck', 'pptx', (id) => pptx(browser, id, join(PT, 'pptx/pitch_deck.pptx'), { slide: 1 })],
	['analytics-review', 'pptx', (id) => pptx(browser, id, join(PT, 'pptx/analytics_review.pptx'), { slide: 1 })],
	...(LARGE ? [
		['xlsx-100kx20', 'xlsx', (id) => xlsx(browser, id, join(tmp, 'xlsx-100kx20.xlsx'), { input: 'E5', values: [11, 12, 13, 14], text: 'W20', range: 'B4:H40', large: true })],
		['pptx-200', 'pptx', (id) => pptx(browser, id, join(tmp, 'pptx-200.pptx'), { slide: 0 })],
	] : []),
];
try {
	for (const [id, f, run] of jobs) {
		if (!want(id, f)) continue;
		const t = Date.now();
		// One scenario that hangs (a crashed tab, a wait nothing answers) must not take the others' time.
		const late = new Promise((_, no) => setTimeout(no, 240_000, new Error('not finished in 240 s')).unref());
		try { await Promise.race([run(id), late]); } catch (e) { console.error(`FAIL ${id}: ${String(e.message).split('\n')[0]}`); }
		console.log(`editing ${id}: took ${((Date.now() - t) / 1000).toFixed(0)} s`);
	}
} finally {
	await browser.close();
	rmSync(tmp, { recursive: true, force: true });
}
const f0 = (x) => (x == null ? '-' : Math.round(x));
const md = [`### Editing in the browser (Chromium ${chrome}, informational)`, '', '| file | action | seen p50 / p95 ms | settled p50 / p95 ms | long tasks (max ms) |', '|---|---|--:|--:|--:|',
	...rows.filter((r) => r.seen_p50 !== undefined).map((r) => `| ${r.file} | ${r.name} | ${f0(r.seen_p50)} / ${f0(r.seen_p95)} | ${f0(r.settled_p50)} / ${f0(r.settled_p95)} | ${r.long} (${f0(r.long_max)}) |`),
	'', '| file | motion | frame p50 / p95 / max ms | over 25 ms |', '|---|---|--:|--:|',
	...rows.filter((r) => r.frame_p50 !== undefined).map((r) => `| ${r.file} | ${r.name} | ${f0(r.frame_p50)} / ${f0(r.frame_p95)} / ${f0(r.frame_max)} | ${r.dropped} of ${r.n} |`)].join('\n') + '\n';
writeFileSync(join(OUT, 'editing.json'), JSON.stringify({ chrome, date: new Date().toISOString(), rows }, null, 2));
writeFileSync(join(OUT, 'editing.md'), md);
console.log(md);
if (!rows.length) process.exit(1);
