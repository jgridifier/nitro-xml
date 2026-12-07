// SPDX-License-Identifier: MIT
/**
 * Editing a long docx never shrinks the painted page stack (Chromium, built docx-full demo).
 * Opens a generated book of about 60 pages, scrolls page 20 into view, puts the caret in it and types
 * 5 characters. A MutationObserver plus a per-frame sampler run during the typing and keep the lowest
 * page count the DOM ever held; the caret's page has to stay in the DOM and the caret on screen after
 * every key.
 *
 * Run: bun ./docx-page-stack-edit.mjs   (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg)
 *
 * It also reads every page's "Page N of M" label: after the load, after Enter presses add a page, and after the
 * undo that takes it away again, all of them name the current total.
 *
 * Catches: stale "Page N of M" labels on the pages an edit did not repaint (a screen reader announcing the old total);
 * an edit's refresh dropping the painted-page record so the next frame repaints only the first
 * few pages; the document height collapses, the browser clamps scrollTop and the caret leaves the screen.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, mkdtempSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { generate } from '../../scripts/ci/perf/gen-large.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
const TARGET_PAGE = 20;
const KEYS = 'abcde';
// True once the page count is above `above` and every page is labelled "Page <its number> of <the page count>".
const labelsMatchTheCount = (above) => {
	const sr = document.querySelector('nitro-docx').shadowRoot;
	const count = Number(sr.querySelector('[data-page-count]').getAttribute('data-page-count'));
	const pages = [...sr.querySelectorAll('.dve-print-page')];
	return count > above && pages.length === count && pages.every((p, i) => p.getAttribute('aria-label') === `Page ${i + 1} of ${count}`);
};
// True once the DOM holds `total` pages and each one is labelled "Page <its number> of <total>".
const labelsAre = (total) => {
	const sr = document.querySelector('nitro-docx').shadowRoot;
	const pages = [...sr.querySelectorAll('.dve-print-page')];
	return pages.length === total && pages.every((p, i) => p.getAttribute('aria-label') === `Page ${i + 1} of ${total}`);
};

const work = mkdtempSync(join(tmpdir(), 'nitro-page-stack-'));
const site = join(work, 'site');
mkdirSync(join(site, 'fixtures'), { recursive: true });
cpSync(join(ROOT, 'demo'), site, { recursive: true });
rmSync(join(site, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(site, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(site, 'nitro-xml/pkg'), { recursive: true });
const [book] = generate(join(work, 'gen'), 'smoke', ['docx-book']);
cpSync(book.path, join(site, 'fixtures/doc.docx'));

const server = createServer((req, rsp) => {
	try {
		const f = normalize(join(site, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
		if (!f.startsWith(site) || !statSync(f).isFile()) throw new Error('404');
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
try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	page.on('pageerror', (e) => failures.push(`page error: ${e.message}`));
	await page.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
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
	// Loaded: the DOM holds every page the layout reports, and there are enough to scroll past 20.
	await page.waitForFunction((n) => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const total = Number(sr.querySelector('[data-page-count]')?.getAttribute('data-page-count') || 0);
		return total > n + 5 && sr.querySelectorAll('.dve-print-page').length === total;
	}, TARGET_PAGE, { timeout: 120_000 });

	// Loaded progressively, every page still reads the final total.
	const loadedTotal = await page.evaluate(() => Number(document.querySelector('nitro-docx').shadowRoot.querySelector('[data-page-count]').getAttribute('data-page-count')));
	await page.waitForFunction(`(${labelsAre})(${loadedTotal})`, null, { timeout: 60_000 }).catch(() => failures.push(`after the load, not every page is labelled "of ${loadedTotal}"`));

	const target = await page.evaluate((n) => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const pg = sr.querySelectorAll('.dve-print-page')[n - 1];
		pg.scrollIntoView({ block: 'start' });
		return { total: sr.querySelectorAll('.dve-print-page').length };
	}, TARGET_PAGE);
	// Page 20 on screen: its first line is laid out inside the viewport.
	await page.waitForFunction((n) => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const l = sr.querySelectorAll('.dve-print-page')[n - 1].querySelector('.dve-print-line');
		if (!l) return false;
		const r = l.getBoundingClientRect();
		return r.height > 0 && r.top >= 0 && r.bottom <= innerHeight;
	}, TARGET_PAGE, { timeout: 30_000 });
	const click = await page.evaluate((n) => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const l = sr.querySelectorAll('.dve-print-page')[n - 1].querySelector('.dve-print-line');
		const r = l.getBoundingClientRect();
		return { x: r.x + 1, y: r.y + r.height / 2 };
	}, TARGET_PAGE);
	await page.locator('nitro-docx').first().evaluate((el) => el.focus && el.focus());
	await page.mouse.click(click.x, click.y);
	await page.keyboard.press('Home');
	await page.waitForFunction(() => {
		const b = document.querySelector('nitro-docx').shadowRoot.querySelector('.nxc');
		return !!b && b.getBoundingClientRect().height > 0;
	}, null, { timeout: 30_000 });

	// Sampling runs from here through the last key: lowest page count seen, and a log of the caret after each key.
	await page.evaluate((total) => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const count = () => sr.querySelectorAll('.dve-print-page').length;
		const S = (window.__stack = { min: total, total, scrollMin: Infinity });
		const sample = () => {
			S.min = Math.min(S.min, count());
			const dom = sr.querySelector('.dom');
			if (dom) S.scrollMin = Math.min(S.scrollMin, dom.scrollTop);
		};
		new MutationObserver(sample).observe(sr, { subtree: true, childList: true });
		const loop = () => { sample(); requestAnimationFrame(loop); };
		requestAnimationFrame(loop);
	}, target.total);

	for (let i = 0; i < KEYS.length; i++) {
		await page.keyboard.press(KEYS[i]);
		// The key is in the document once the text is on the painted page (state wait, no timer).
		await page.waitForFunction(([k, n]) => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const pg = sr.querySelectorAll('.dve-print-page')[n - 1];
			return !!pg && (pg.textContent || '').includes(k);
		}, [KEYS.slice(0, i + 1), TARGET_PAGE], { timeout: 60_000 });
		const seen = await page.evaluate(() => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const bar = sr.querySelector('.nxc');
			const r = bar.getBoundingClientRect();
			const cy = r.top + r.height / 2;
			const pages = [...sr.querySelectorAll('.dve-print-page')];
			const at = pages.findIndex((p) => { const b = p.getBoundingClientRect(); return cy >= b.top && cy <= b.bottom; });
			return { pages: pages.length, caretPage: at + 1, top: r.top, bottom: r.bottom, h: innerHeight };
		});
		if (seen.caretPage < 1) failures.push(`key ${i + 1}: the caret is not over any page in the DOM (${JSON.stringify(seen)})`);
		if (!(seen.top >= 0 && seen.bottom <= seen.h)) failures.push(`key ${i + 1}: caret off screen (${JSON.stringify(seen)})`);
	}
	// Let the last repaint finish: the DOM is whole again, then read the lowest count seen.
	await page.waitForFunction(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const total = Number(sr.querySelector('[data-page-count]')?.getAttribute('data-page-count') || 0);
		return sr.querySelectorAll('.dve-print-page').length === total;
	}, null, { timeout: 60_000 });
	const S = await page.evaluate(() => window.__stack);
	console.log(`page stack: total=${S.total} lowest DOM page count during typing=${S.min}`);
	if (S.min < S.total) failures.push(`the page stack shrank to ${S.min} of ${S.total} pages while typing`);

	// An edit that adds a page: every page, repainted or not, names the new total.
	const total = S.total;
	const pageCount = () => page.evaluate(() => Number(document.querySelector('nitro-docx').shadowRoot.querySelector('[data-page-count]').getAttribute('data-page-count')));
	for (let i = 0; i < 120 && (await pageCount()) === total; i++) await page.keyboard.press('Enter');
	await page.waitForFunction((t) => Number(document.querySelector('nitro-docx').shadowRoot.querySelector('[data-page-count]').getAttribute('data-page-count')) > t, total, { timeout: 60_000 });
	// The Enters are done: the labels settle on whatever total the layout ends with (more than before).
	await page.waitForFunction(`(${labelsMatchTheCount})(${total})`, null, { timeout: 60_000 }).catch(async () => failures.push(`after an edit grew the book, the page labels do not all name the page count: ${JSON.stringify(await page.evaluate(() => { const sr = document.querySelector('nitro-docx').shadowRoot; return { count: sr.querySelector('[data-page-count]').getAttribute('data-page-count'), pages: sr.querySelectorAll('.dve-print-page').length, labels: [...new Set([...sr.querySelectorAll('.dve-print-page')].map((p) => p.getAttribute('aria-label').replace(/^Page \d+ /, '')))] }; }))}`));
	// Undo until the page is gone again: the labels read the old total.
	for (let i = 0; i < 200 && (await pageCount()) !== total; i++) {
		await page.keyboard.press('Control+z');
		await page.waitForFunction(() => document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-page').length > 0, null, { timeout: 30_000 });
	}
	await page.waitForFunction(`(${labelsAre})(${total})`, null, { timeout: 60_000 }).catch(() => failures.push(`after the undo, not every page is labelled "of ${total}" (page count ${total})`));
} catch (e) {
	failures.push(String(e && e.stack ? e.stack : e));
} finally {
	await browser.close();
	server.close();
	rmSync(work, { recursive: true, force: true });
}
if (failures.length) {
	console.error('FAIL docx page stack edit:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('docx page stack edit: ok');
