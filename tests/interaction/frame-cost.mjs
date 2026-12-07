// SPDX-License-Identifier: MIT
/**
 * Per-frame cost of Excel arrow-key navigation on the full and embedded demos (Chromium only).
 * Run: node tests/interaction/frame-cost.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg;
 * PLAYWRIGHT_MODULE=<path to playwright/index.mjs> when parity/visual has no node_modules).
 *
 * Catches: a selection move rebuilding the whole grid again (about 9,400 DOM mutation records per arrow
 * before the overlay-only frame; the budget here is 1,500), and the hidden core ribbon coming back to the frame's
 * per-key work. The mutation count is a hard assertion (it does not depend on machine speed). Key-to-paint
 * times and long tasks are printed; a long task over the spec's 200 ms (PRODUCT_SPEC perf gate) fails only with
 * FRAME_COST_STRICT=1, because CI timing is noisy.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../..');
const MAX_MUTATIONS_PER_ARROW = 1500;
const LONG_TASK_LIMIT_MS = 200;
const ARROWS = 20;
const STRICT = process.env.FRAME_COST_STRICT === '1';

const pw = await import(pathToFileURL(process.env.PLAYWRIGHT_MODULE || join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch(process.env.HOST_API_CHROME ? { executablePath: process.env.HOST_API_CHROME } : {});
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const pctl = (a, p) => (a.length ? [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(p * a.length))] : null);

/** Refs the active cell visits: ARROWS/2 down from A1, then ARROWS/2 right. */
const route = (() => {
	const refs = [];
	const half = ARROWS / 2;
	for (let r = 1; r <= half; r++) refs.push({ key: 'ArrowDown', ref: `A${r + 1}` });
	for (let c = 1; c <= half; c++) refs.push({ key: 'ArrowRight', ref: `${String.fromCharCode(65 + c)}${half + 1}` });
	return refs;
})();

for (const mode of ['full', 'embedded']) {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	await page.addInitScript(() => {
		window.__lt = [];
		window.__k2p = [];
		window.__mut = 0;
		window.__pending = null;
		new PerformanceObserver((l) => l.getEntries().forEach((e) => window.__lt.push(e.duration))).observe({ type: 'longtask', buffered: true });
		window.addEventListener(
			'keydown',
			(e) => {
				window.__pending = e.timeStamp;
			},
			true,
		);
	});
	await page.goto(`${server.url}/xlsx-${mode}.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	// Sync predicate: the grid is painted and the Name Box (formula bar) is up.
	await page.waitForFunction(
		() => {
			const sr = document.querySelector('nitro-xlsx')?.shadowRoot;
			return !!(sr && sr.querySelector('.xg-c') && sr.querySelector('.xfb-name'));
		},
		null,
		{ timeout: 60_000 },
	);
	// Select A1 by clicking it (that also focuses the grid), then let the open-time work settle: no mutation for
	// 30 frames in a row.
	const a1 = await page.evaluate(() => {
		const hd = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-hdr-row .xg-hd').getBoundingClientRect();
		return { x: hd.right + 30, y: hd.top + 10 };
	});
	await page.mouse.click(a1.x, a1.y);
	await page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name')?.textContent === 'A1', null, { timeout: 30_000 });
	await page.evaluate(
		() =>
			new Promise((done) => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				let quiet = 0;
				let seen = false;
				const mo = new MutationObserver(() => (seen = true));
				mo.observe(sr, { subtree: true, childList: true, attributes: true, characterData: true });
				const frame = () => {
					quiet = seen ? 0 : quiet + 1;
					seen = false;
					if (quiet > 30) {
						mo.disconnect();
						done();
					} else requestAnimationFrame(frame);
				};
				requestAnimationFrame(frame);
			}),
	);
	// Count every mutation record under the viewer's shadow root, and time key -> first DOM change -> two frames.
	await page.evaluate(() => {
		window.__lt.length = 0;
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const mo = new MutationObserver((recs) => {
			window.__mut += recs.length;
			const t0 = window.__pending;
			if (t0 == null) return;
			window.__pending = null;
			requestAnimationFrame(() => requestAnimationFrame((t) => window.__k2p.push(t - t0)));
		});
		mo.observe(sr, { subtree: true, childList: true, attributes: true, characterData: true });
		window.__mo = mo;
	});

	for (const step of route) {
		await page.keyboard.press(step.key);
		await page.waitForFunction((ref) => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name')?.textContent === ref, step.ref, { timeout: 30_000 });
	}
	// The engine's frame for the last key lands after the Name Box already shows it: wait for the grid to go quiet.
	await page.evaluate(
		() =>
			new Promise((done) => {
				let last = window.__mut;
				let quiet = 0;
				const frame = () => {
					quiet = window.__mut === last ? quiet + 1 : 0;
					last = window.__mut;
					if (quiet > 20) done();
					else requestAnimationFrame(frame);
				};
				requestAnimationFrame(frame);
			}),
	);
	const { mut, k2p, lt } = await page.evaluate(() => {
		window.__mo.disconnect();
		return { mut: window.__mut, k2p: window.__k2p.slice(), lt: window.__lt.slice() };
	});
	const perArrow = Math.round(mut / ARROWS);
	const ltMax = lt.length ? Math.round(Math.max(...lt)) : 0;
	console.log(
		`frame-cost xlsx-${mode}: ${perArrow} mutation records per arrow (${mut} over ${ARROWS}), key->paint p50 ${pctl(k2p, 0.5)?.toFixed(0)} ms / p95 ${pctl(k2p, 0.95)?.toFixed(0)} ms, ${lt.length} long task(s), longest ${ltMax} ms`,
	);
	check(perArrow < MAX_MUTATIONS_PER_ARROW, `xlsx-${mode}: ${perArrow} mutation records per arrow (limit ${MAX_MUTATIONS_PER_ARROW})`);
	if (ltMax > LONG_TASK_LIMIT_MS) {
		const msg = `xlsx-${mode}: long task ${ltMax} ms over the ${LONG_TASK_LIMIT_MS} ms limit`;
		if (STRICT) failures.push(msg);
		else console.warn(`frame-cost: ${msg} (informational; FRAME_COST_STRICT=1 fails on it)`);
	}
	await page.close();
}

await browser.close();
server.close();
if (failures.length) {
	console.error('frame-cost FAIL:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('frame-cost PASS');
