// SPDX-License-Identifier: MIT
/**
 * Key-to-paint latency of typing into a Word document on the built docx-full demo (Chromium).
 * Types 20 characters 90 ms apart at the start of the document (or of page `--caret-page`) of `--fixture`, or of the generated `docx-book` (`--book`, the large-file generator: smoke about 60 pages, full about 300), once the
 * whole document is laid out and painted, records in the page how long each key took to reach the
 * painted line (the first animation frame after the line holds the character), and prints p50 / p95
 * over the characters of every round, and the first key of each round (which pays the one-time switch
 * from the open view to the edited one) on its own.
 *
 * Run: node tests/interaction/docx-typing-latency.mjs [--fixture <docx>] [--rounds N]
 *        [--book smoke|full] [--caret-page P] [--max-first MS] [--max-p50 MS] [--max-p95 MS] [--pkg label=<dir with the wasm pkg>]...
 *        (several --pkg values run interleaved, A/B; --max-first / --max-p50 / --max-p95 fail when the last --pkg's p95 over the
 *        keys after the first exceeds MS)
 * Needs scripts/build-wasm.sh output in packages/nitro-xml/pkg unless --pkg is given.
 *
 * Catches: a per-keystroke cost that grows with the document (a typed character reaching the
 * screen only after the whole package is saved and parsed again), and typed characters that never
 * reach the painted line.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, mkdtempSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { generate } from '../../scripts/ci/perf/gen-large.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

const args = process.argv.slice(2);
const opt = (name, fallback) => {
	const i = args.indexOf(name);
	return i >= 0 ? args[i + 1] : fallback;
};
const book = opt('--book', '');
const fixture = book
	? generate(mkdtempSync(join(tmpdir(), 'nitro-typing-latency-')), book, ['docx-book'])[0].path
	: resolve(opt('--fixture', join(ROOT, 'demo/samples/sample.docx')));
const rounds = Number(opt('--rounds', '3'));
const caretPage = Number(opt('--caret-page', '0'));
const maxFirst = opt('--max-first', '') === '' ? null : Number(opt('--max-first', ''));
const maxP50 = opt('--max-p50', '') === '' ? null : Number(opt('--max-p50', ''));
const maxP95 = opt('--max-p95', '') === '' ? null : Number(opt('--max-p95', ''));
const pkgs = args.flatMap((a, i) => (args[i - 1] === '--pkg' ? [a] : [])).map((s) => {
	const [label, dir] = s.split('=');
	return { label, dir: resolve(dir) };
});
if (!pkgs.length) pkgs.push({ label: 'built', dir: join(ROOT, 'packages/nitro-xml/pkg') });

const CHARS = 20;
const GAP_MS = 90;

function site(label, pkgDir) {
	const dir = join(HERE, 'out', `docx-typing-latency-${label}`);
	rmSync(dir, { recursive: true, force: true });
	mkdirSync(join(dir, 'fixtures'), { recursive: true });
	cpSync(join(ROOT, 'demo'), dir, { recursive: true });
	rmSync(join(dir, 'nitro-xml'), { recursive: true, force: true });
	cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(dir, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
	cpSync(pkgDir, join(dir, 'nitro-xml/pkg'), { recursive: true });
	cpSync(fixture, join(dir, 'fixtures/doc.docx'));
	return dir;
}

const servers = [];
async function serve(dir) {
	const server = createServer((req, rsp) => {
		try {
			const f = normalize(join(dir, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
			if (!f.startsWith(dir) || !statSync(f).isFile()) throw new Error('404');
			rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
			createReadStream(f).pipe(rsp);
		} catch {
			rsp.writeHead(404).end();
		}
	});
	await new Promise((r) => server.listen(0, '127.0.0.1', r));
	servers.push(server);
	return `http://127.0.0.1:${server.address().port}/demo`;
}

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];
const samples = Object.fromEntries(pkgs.map((p) => [p.label, []]));
const relayout = Object.fromEntries(pkgs.map((p) => [p.label, []]));
const bases = {};
for (const p of pkgs) bases[p.label] = await serve(site(p.label, p.dir));

const pct = (xs, q) => {
	const s = [...xs].sort((a, b) => a - b);
	return s.length ? s[Math.min(s.length - 1, Math.ceil(q * s.length) - 1)] : NaN;
};

async function round(label) {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	page.on('pageerror', (e) => failures.push(`${label}: page error: ${e.message}`));
	if (process.env.TYPING_LATENCY_DEBUG) page.on('console', (m) => console.log(`[console ${m.type()}] ${m.text().slice(0, 300)}`));
	try {
		await page.goto(`${bases[label]}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-docx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
		}, null, { timeout: 60_000 });
		await page.evaluate(async () => {
			const el = document.querySelector('nitro-docx');
			const ready = new Promise((r) => el.addEventListener('nitro-parse-complete', r, { once: true }));
			await el.loadBuffer(await (await fetch('./fixtures/doc.docx')).arrayBuffer(), 'doc.docx');
			await ready;
		});
		await page.waitForFunction(() => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const line = sr.querySelector('.dve-print-line');
			return !!line && (line.textContent || '').trim().length > 0;
		}, null, { timeout: 60_000 });
		// Let the whole document be laid out and painted first: the keys measure editing, not the open.
		await page.waitForFunction((needPages) => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const root = sr.querySelector('.dve-print-pages');
			const now = sr.querySelectorAll('.dve-print-page').length;
			const want = root ? Number(root.getAttribute('data-page-count')) : 0;
			const w = window;
			if (now !== w.__seen) { w.__seen = now; w.__seenAt = performance.now(); }
			return now > needPages && now === want && performance.now() - w.__seenAt > 1500;
		}, caretPage, { timeout: 180_000, polling: 250 });
		// Page side: a keydown stamps the time; once the first printed line holds the typed prefix, the
		// next animation frame is the paint that shows the key. The latency array is read back by length.
		await page.evaluate(
			([n, pageIndex]) => {
				const sr = document.querySelector('nitro-docx').shadowRoot;
				const lat = (window.__lat = []);
				const stamps = [];
				let keys = 0;
				addEventListener('keydown', (e) => {
					if (e.key.length === 1) stamps.push({ t0: performance.now(), want: ++keys });
				}, true);
				const first = () => sr.querySelectorAll(`.dve-print-page[data-page-index="${pageIndex}"] .dve-print-block`)[pageIndex ? 1 : 0]?.querySelector('.dve-print-line');
				const check = () => {
					while (stamps.length && (first()?.textContent || '').startsWith(window.__prefix(stamps[0].want))) {
						const s = stamps.shift();
						requestAnimationFrame(() => lat.push(performance.now() - s.t0));
					}
				};
				window.__prefix = (k) => 'abcdefghijklmnopqrstuvwxyz'.slice(0, k);
				new MutationObserver(check).observe(sr, { subtree: true, childList: true, characterData: true });
				// Keys may paint without a DOM mutation the observer sees first: poll as well.
				const tick = () => { check(); if (lat.length < n) requestAnimationFrame(tick); };
				requestAnimationFrame(tick);
			},
			[CHARS, caretPage],
		);
		// Caret to the start of the document (or, on a later page, of the page's second block, so the typed characters
		// start a visual line of a paragraph and the first block may be a continuation), then type 20 distinct characters 90 ms apart.
		await page.locator('nitro-docx').first().evaluate((el) => el.focus && el.focus());
		const line = await page.evaluate((pageIndex) => {
			const l = document.querySelector('nitro-docx').shadowRoot.querySelectorAll(`.dve-print-page[data-page-index="${pageIndex}"] .dve-print-block`)[pageIndex ? 1 : 0]?.querySelector('.dve-print-line');
			if (!l) {
				const sr = document.querySelector('nitro-docx').shadowRoot;
				throw new Error(`no printed line on page ${pageIndex}: ${sr.querySelectorAll('.dve-print-page').length} pages, page node ${sr.querySelector(`.dve-print-page[data-page-index="${pageIndex}"]`) ? 'present' : 'missing'}`);
			}
			l.scrollIntoView({ block: 'center' });
			const r = l.getBoundingClientRect();
			return { x: r.x + 1, y: r.y + r.height / 2 };
		}, caretPage);
		await page.waitForTimeout(500);
		const at = await page.evaluate((pageIndex) => {
			const l = document.querySelector('nitro-docx').shadowRoot.querySelectorAll(`.dve-print-page[data-page-index="${pageIndex}"] .dve-print-block`)[pageIndex ? 1 : 0]?.querySelector('.dve-print-line');
			const r = l.getBoundingClientRect();
			return { x: r.x + 1, y: r.y + r.height / 2 };
		}, caretPage);
		await page.mouse.click(at.x, at.y);
		await page.keyboard.press('Home');
		if (caretPage === 0) await page.keyboard.press('Control+Home');
		const text = 'abcdefghijklmnopqrstuvwxyz'.slice(0, CHARS);
		await page.keyboard.type(text, { delay: GAP_MS });
		try {
			await page.waitForFunction((n) => window.__lat.length >= n, CHARS, { timeout: 120_000 });
		} catch (e) {
			const painted = await page.evaluate(() => window.__lat.length);
			const state = await page.evaluate((pageIndex) => {
				const sr = document.querySelector('nitro-docx').shadowRoot;
				const first = sr.querySelectorAll(`.dve-print-page[data-page-index="${pageIndex}"] .dve-print-block`)[pageIndex ? 1 : 0]?.querySelector('.dve-print-line');
				const hit = [...sr.querySelectorAll('.dve-print-line')].findIndex((l) => l.textContent.includes('abcde'));
				return `typed text on painted line #${hit} (-1 = nowhere); pages=${sr.querySelectorAll('.dve-print-page').length} caret-page first line=${JSON.stringify(first && first.textContent.slice(0, 40))}`;
			}, caretPage);
			throw new Error(`${state}: only ${painted} of ${CHARS} typed characters reached the painted line: ${e.message}`);
		}
		// Ask the worker for its re-layout counters, reading the reply straight off the worker (the loader's request
		// queue pairs replies with requests in order, and other shell requests are in flight). A build without the
		// diagnostic (the A/B base) answers with an error: nothing to report.
		const stats = await page.evaluate(
			() =>
				new Promise((resolve) => {
					const worker = document.querySelector('nitro-docx').document._worker;
					const done = (v) => {
						worker.removeEventListener('message', on);
						resolve(v);
					};
					const on = (e) => {
						if (e.data?.type === 'sa' && String(e.data.result).startsWith('{"stats"')) done(JSON.parse(e.data.result).stats);
						else if (e.data?.type === 'error') done(null);
					};
					worker.addEventListener('message', on);
					worker.postMessage({ type: 'sa', op: 'docx-relayout-stats', arg: '' });
					setTimeout(() => done(null), 5000);
				}),
		);
		if (stats) relayout[label].push(stats);
		return await page.evaluate(() => window.__lat.slice());
	} finally {
		await page.close();
	}
}

try {
	for (let r = 0; r < rounds; r++) {
		for (const p of pkgs) samples[p.label].push(...(await round(p.label)));
	}
	for (const p of pkgs) {
		const xs = samples[p.label];
		const firsts = xs.filter((_, i) => i % CHARS === 0);
		const rest = xs.filter((_, i) => i % CHARS !== 0);
		const f = (v) => v.toFixed(1);
		console.log(
			`${p.label}: page=${caretPage} all n=${xs.length} p50=${f(pct(xs, 0.5))}ms p95=${f(pct(xs, 0.95))}ms max=${f(Math.max(...xs))}ms | ` +
				`after first key n=${rest.length} p50=${f(pct(rest, 0.5))}ms p95=${f(pct(rest, 0.95))}ms | first key median=${f(pct(firsts, 0.5))}ms`,
		);
	}
	for (const p of pkgs) {
		const all = relayout[p.label];
		if (!all.length) continue;
		const sum = (k) => all.reduce((n, s) => n + s[k], 0);
		const fallbacks = {};
		for (const s of all) for (const [k, v] of Object.entries(s.fallbacks)) fallbacks[k] = (fallbacks[k] || 0) + v;
		console.log(
			`${p.label}: re-layout edits=${sum('edits')} incremental=${sum('incremental')} converged=${sum('converged')} ranToEnd=${sum('ranToEnd')} pagesRelaid=${sum('pagesRelaid')} probeRestarts=${sum('probeRestarts')} fallbacks=${JSON.stringify(fallbacks)}`,
		);
	}
	if (maxFirst !== null) {
		const last = pkgs[pkgs.length - 1].label;
		const firsts = samples[last].filter((_, i) => i % CHARS === 0);
		const median = pct(firsts, 0.5);
		console.log(`${last}: first key median ${median.toFixed(1)}ms (bound ${maxFirst}ms)`);
		if (!(median <= maxFirst)) failures.push(`${last}: median first key ${median.toFixed(1)}ms exceeds ${maxFirst}ms`);
	}
	if (maxP50 !== null) {
		const last = pkgs[pkgs.length - 1].label;
		const rest = samples[last].filter((_, i) => i % CHARS !== 0);
		if (!(pct(rest, 0.5) <= maxP50)) failures.push(`${last}: p50 after the first key ${pct(rest, 0.5).toFixed(1)}ms exceeds ${maxP50}ms`);
	}
	if (maxP95 !== null) {
		const last = pkgs[pkgs.length - 1].label;
		const rest = samples[last].filter((_, i) => i % CHARS !== 0);
		if (!(pct(rest, 0.95) <= maxP95)) failures.push(`${last}: p95 after the first key ${pct(rest, 0.95).toFixed(1)}ms exceeds ${maxP95}ms`);
	}
} catch (e) {
	failures.push(String(e && e.stack ? e.stack : e));
} finally {
	await browser.close();
	for (const s of servers) s.close();
}
if (failures.length) {
	console.error('FAIL docx typing latency:\n  ' + failures.join('\n  '));
	process.exit(1);
}
