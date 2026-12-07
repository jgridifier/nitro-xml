// SPDX-License-Identifier: MIT
/**
 * PowerPoint typing and nudge latency on the built pptx-full demo (Chromium), lane 10 of #557. A measurement, not a
 * gate, unless NX_LAT_GATE=1 (targets: typing key->paint p50 <= 20 / p95 <= 33 ms, 20-char burst visible <= 300 ms,
 * nudge to visual move <= 16 ms; meaningful on a release wasm only). Correctness always gates: no character lost.
 * Run: node tests/interaction/pptx-typing-latency.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * A/B: NX_LAT_LOADER=<dir of another loader checkout> NX_LAT_LABEL=base node tests/interaction/pptx-typing-latency.mjs
 * Other build: NX_LAT_PKG=<dir with nitro_xml_wasm.js and .wasm>. Other deck (its first slide must be the demo's "Nitro" title):
 * NX_LAT_DECK=<file.pptx>, e.g. one with 100+ slides to see that an edit costs the same however big the deck is.
 *
 * Catches: typing or a nudge getting slower than the target again (a worker round trip per key, a layout pass per DOM
 * patch), or the fast paths dropping, reordering or doubling characters.
 * Waits are on state (a page-side array filling up), never on a fixed delay; the gaps are the typist's, not waits.
 */
import { createServer } from 'node:http';
import { copyFileSync, cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const LABEL = process.env.NX_LAT_LABEL || 'head';
const LOADER = process.env.NX_LAT_LOADER || join(ROOT, 'packages/nitro-xml/loader');
const SITE = join(HERE, `out/pptx-typing-latency-site-${LABEL}`);
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
const T = { timeout: 60_000, polling: 'raf' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(LOADER, join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(process.env.NX_LAT_PKG || join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
if (process.env.NX_LAT_DECK) copyFileSync(process.env.NX_LAT_DECK, join(SITE, 'samples/deck.pptx'));
const server = createServer((req, rsp) => {
	const f = normalize(join(SITE, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
	try {
		if (!f.startsWith(SITE) || !statSync(f).isFile()) throw new Error('404');
		rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
		createReadStream(f).pipe(rsp);
	} catch {
		rsp.writeHead(404).end();
	}
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}/demo`;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
const pct = (a, p) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor((a.length * p) / 100))];
const out = {};

/** Page-side: stamp `fn(now)` once the frame holding the current DOM has been painted (a task after its rAF). */
const RECORDER = () => {
	const sr = () => document.querySelector('nitro-pptx').shadowRoot;
	const tops = () => [...sr().querySelectorAll('[data-element-id]')].filter((e) => !e.parentElement.closest('[data-element-id]'));
	const ch = new MessageChannel();
	const waiting = [];
	ch.port1.onmessage = () => waiting.shift()?.(performance.now());
	// A task after the frame's rendering: the DOM change that frame showed is on screen by then.
	window.__inFrame = (fn) => {
		waiting.push(fn);
		ch.port2.postMessage(0);
	};
	window.__afterPaint = (fn) => requestAnimationFrame(() => window.__inFrame(fn));
	window.__titleId = () => tops().find((e) => e.textContent.includes('Nitro'))?.getAttribute('data-element-id');
	window.__len = () => {
		const e = tops().find((n) => n.getAttribute('data-element-id') === window.__id);
		return e ? e.textContent.length : -1;
	};
	window.__x = () => {
		const e = tops().find((n) => n.getAttribute('data-element-id') === window.__id);
		return e ? e.getBoundingClientRect().x : NaN;
	};
};

const open = async () => {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	const errors = [];
	page.on('pageerror', (e) => errors.push(String(e)));
	page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
	await page.addInitScript(RECORDER);
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span') && window.__titleId();
	}, null, T);
	await page.evaluate(() => (window.__id = window.__titleId()));
	return { page, errors };
};

/** Click into the title, caret to its end; resolves with the title's text length. */
const intoTitle = async (page) => {
	const pt = await page.evaluate(() => {
		for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
			if (s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro')) {
				const r = document.createRange();
				r.setStart(s.firstChild, 0);
				r.setEnd(s.firstChild, 3);
				const b = r.getBoundingClientRect();
				return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
			}
		}
		return null;
	});
	await page.mouse.click(pt.x, pt.y);
	await page.waitForFunction(() => {
		const c = document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxpc');
		return c && getComputedStyle(c).display !== 'none';
	}, null, T);
	await page.keyboard.press('End');
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		const k = e._nxPptxKeys;
		return !k || !k.busy;
	}, null, T);
	return page.evaluate(() => window.__len());
};

/** Record every typed key's key->paint latency and the time the last of them was visible. */
const arm = (page, base, n) =>
	page.evaluate(([b, total]) => {
		window.__lat = [];
		window.__vis = [];
		const pending = [];
		let seen = 0;
		window.addEventListener('keydown', (e) => e.key.length === 1 && pending.push(performance.now()), true);
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		new MutationObserver(() => {
			const upTo = window.__len() - b;
			while (seen < upTo && seen < pending.length) {
				const t0 = pending[seen++];
				window.__afterPaint((now) => {
					window.__lat.push(now - t0);
					window.__vis.push(now);
				});
			}
		}).observe(sr, { childList: true, subtree: true, characterData: true });
		window.__t0s = pending;
	}, [base, n]);

try {
	// Typing, 90 ms between keys.
	{
		const { page, errors } = await open();
		const len0 = await intoTitle(page);
		await arm(page, len0, 20);
		await page.keyboard.type('abcdefghijklmnopqrst', { delay: 90 });
		await page.waitForFunction(() => window.__lat.length === 20, null, T);
		const lat = await page.evaluate(() => window.__lat);
		out.typing = { p50: pct(lat, 50), p95: pct(lat, 95), max: Math.max(...lat) };
		check((await page.evaluate(() => window.__len())) === len0 + 20, 'paced typing lost characters');
		// Burst: 20 more with no gap, timed from the first key to the last character visible.
		await page.evaluate(() => {
			window.__burst = { t0: 0, done: 0 };
			window.addEventListener('keydown', (e) => e.key.length === 1 && !window.__burst.t0 && (window.__burst.t0 = performance.now()), true);
			const want = window.__len() + 20;
			new MutationObserver(() => {
				if (!window.__burst.done && window.__len() >= want) window.__afterPaint((now) => (window.__burst.done = now));
			}).observe(document.querySelector('nitro-pptx').shadowRoot, { childList: true, subtree: true, characterData: true });
		});
		await page.keyboard.type('ABCDEFGHIJKLMNOPQRST', { delay: 0 });
		await page.waitForFunction(() => window.__burst.done > 0, null, T);
		out.burst20 = await page.evaluate(() => window.__burst.done - window.__burst.t0);
		check((await page.evaluate(() => window.__len())) === len0 + 40, 'burst lost characters');
		check(errors.length === 0, `page errors: ${errors.slice(0, 3).join(' | ')}`);
		await page.close();
	}
	// Nudge: select the title by its border, then ArrowRight ten times, each timed to the visual move.
	{
		const { page, errors } = await open();
		const b = await page.evaluate(() => {
			const s = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-element-id]')].find((n) => n.getAttribute('data-element-id') === window.__id).getBoundingClientRect();
			return { x: s.left + 4, y: s.top + s.height / 2 };
		});
		await page.mouse.click(b.x, b.y);
		await page.waitForFunction(() => {
			const n = document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel');
			return n && n.dataset.mode === 'select';
		}, null, T);
		const x0 = await page.evaluate(() => window.__x());
		await page.evaluate(() => {
			window.__lat = [];
			const pending = [];
			let last = window.__x();
			window.addEventListener('keydown', (e) => e.key === 'ArrowRight' && pending.push(performance.now()), true);
			const poll = () => {
				const x = window.__x();
				if (x > last + 0.5 && pending.length > window.__lat.length) {
					last = x;
					const t0 = pending[window.__lat.length];
					window.__lat.push(-1);
					const i = window.__lat.length - 1;
					window.__inFrame((now) => (window.__lat[i] = now - t0));
				}
				requestAnimationFrame(poll);
			};
			requestAnimationFrame(poll);
		});
		// Each press waits for the previous one's move to show: the typist's gap is the move itself.
		for (let i = 0; i < 10; i++) {
			await page.keyboard.press('ArrowRight');
			await page.waitForFunction((n) => window.__lat.length === n && window.__lat[n - 1] >= 0, i + 1, T);
		}
		const lat = await page.evaluate(() => window.__lat);
		out.nudge = { p50: pct(lat, 50), p95: pct(lat, 95), max: Math.max(...lat) };
		const x1 = await page.evaluate(() => window.__x());
		out.nudgeDx = x1 - x0;
		check(errors.length === 0, `page errors: ${errors.slice(0, 3).join(' | ')}`);
		await page.close();
	}
} finally {
	await browser.close();
	server.close();
}
const f = (n) => n.toFixed(1);
console.log(`[${LABEL}] typing key->paint p50 ${f(out.typing.p50)} p95 ${f(out.typing.p95)} max ${f(out.typing.max)} ms | burst of 20 visible after ${f(out.burst20)} ms | nudge->visual move p50 ${f(out.nudge.p50)} p95 ${f(out.nudge.p95)} max ${f(out.nudge.max)} ms (dx ${f(out.nudgeDx)})`);
if (process.env.NX_LAT_GATE === '1') {
	check(out.typing.p50 <= 20 && out.typing.p95 <= 33, 'typing key->paint over target (p50 <= 20, p95 <= 33)');
	check(out.burst20 <= 300, 'burst of 20 over 300 ms');
	check(out.nudge.p95 <= 16, 'nudge over 16 ms');
}
if (failures.length) {
	console.error('FAIL pptx typing latency:\n  ' + failures.join('\n  '));
	process.exit(1);
}
