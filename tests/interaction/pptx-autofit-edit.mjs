// SPDX-License-Identifier: MIT
/**
 * Typing into a "resize shape to fit text" (a:spAutoFit) PowerPoint text box refits the box (Chromium).
 * Run: node tests/interaction/pptx-autofit-edit.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: typing that wraps onto new lines overflowing a fixed-height box; the grown height missing from the saved
 * a:ext/@cy or from a reopen; Ctrl+Z needing a second press, or restoring the text but not the height; deleting the
 * lines leaving the box tall.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-autofit-edit-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
const server = createServer((req, rsp) => {
	try {
		const f = normalize(join(SITE, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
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
const TITLE = '[data-element-id="ppt/slides/slide1.xml-shape-0"]';
const ORIGINAL = 'Nitro XML';
const EXTRA = ' abcdefghij abcdefghij';

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	const state = () =>
		page.evaluate((sel) => {
			const t = document.querySelector('nitro-pptx').shadowRoot.querySelector(sel);
			return { text: t.textContent, height: parseFloat(t.style.height) };
		}, TITLE);
	/** Wait for the title's painted text and height to satisfy `ok` (a sync predicate over `{ text, height }`). */
	const until = (ok, what) =>
		page
			.waitForFunction(
				([sel, src]) => {
					const t = document.querySelector('nitro-pptx').shadowRoot.querySelector(sel);
					return !!t && new Function('s', `return (${src})(s)`)({ text: t.textContent, height: parseFloat(t.style.height) });
				},
				[TITLE, ok.toString()],
				{ timeout: 30_000 },
			)
			.catch(() => failures.push(`timed out waiting for ${what}`));
	const open = async () => {
		await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction((sel) => {
			const t = document.querySelector('nitro-pptx')?.shadowRoot?.querySelector(sel);
			return !!t && t.textContent === 'Nitro XML' && t.style.height === '154px';
		}, TITLE, { timeout: 60_000 });
		const box = await page.evaluate((sel) => {
			const t = document.querySelector('nitro-pptx').shadowRoot.querySelector(sel);
			const s = [...t.querySelectorAll('.pptxv-para span')].find((e) => e.firstChild && e.firstChild.data.startsWith('Nitro'));
			const rng = document.createRange();
			rng.setStart(s.firstChild, 0);
			rng.setEnd(s.firstChild, 3);
			const b = rng.getBoundingClientRect();
			return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
		}, TITLE);
		await page.mouse.dblclick(box.x, box.y);
		await page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxpc'), null, { timeout: 30_000 });
		await page.keyboard.press('End');
	};
	/** One key at a time, each confirmed by the painted text, so no keystroke races the worker. */
	const typeKeys = async (chars) => {
		let want = (await state()).text;
		for (const ch of chars) {
			want += ch;
			await page.keyboard.type(ch);
			await page.waitForFunction(([sel, w]) => document.querySelector('nitro-pptx').shadowRoot.querySelector(sel).textContent === w, [TITLE, want], { timeout: 30_000 });
		}
	};
	const savedCy = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		const xml = zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
		return { bytes, cy: +/<a:ext cx="\d+" cy="(\d+)"/.exec(xml)[1] / 9525 };
	};

	// ---- Typing that wraps grows the box; the grown cy is saved and a reopen paints it ----
	await open();
	await typeKeys(EXTRA);
	// Save at once after the last keystroke: save must flush the pending refit itself, so nothing waits on the painted height first.
	const saved = await savedCy();
	check(saved.cy > 154, `a save right after typing wrote cy ${saved.cy}px, expected the grown box`);
	await until((s) => s.height > 154, 'the box to grow past its authored 154px');
	const grown = await state();
	check(Math.abs(saved.cy - grown.height) < 1, `saved cy is ${saved.cy}px, the session paints ${grown.height}px`);
	await page.evaluate(async (a) => {
		const el = document.querySelector('nitro-pptx');
		await el.loadBuffer(new Uint8Array(a).buffer, 'grown.pptx');
	}, Array.from(saved.bytes));
	await until((s) => s.text.length > 9, 'the reopened file');
	check((await state()).height === grown.height, `reopen paints ${(await state()).height}px, the session painted ${grown.height}px`);

	// ---- A save in the same task as a text edit still writes the grown cy (no tick in between) ----
	await open();
	const immediate = await page.evaluate(async (chars) => {
		const el = document.querySelector('nitro-pptx');
		for (const key of chars) await el._d.editorKey({ key }, false);
		return Array.from(await el.save());
	}, [...EXTRA]);
	const immediateXml = zipEntries(Buffer.from(immediate))['ppt/slides/slide1.xml']().toString('utf8');
	const immediateCy = +/<a:ext cx="\d+" cy="(\d+)"/.exec(immediateXml)[1] / 9525;
	check(immediateCy > 154, `a save in the same task as the edit wrote cy ${immediateCy}px, expected the grown box`);

	// ---- An edit on slide 2, a switch to slide 1 before its refit lands, then a save: slide 2's cy is the one a direct edit and save writes ----
	const SLIDE2 = '[data-element-id="ppt/slides/slide2.xml-shape-0"]';
	const editSlide2 = async (switchAway) => {
		const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
		await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => !!document.querySelector('nitro-pptx')?.shadowRoot?.querySelector('[data-element-id="ppt/slides/slide1.xml-shape-0"]'), null, { timeout: 60_000 });
		await page.evaluate(() => document.querySelector('nitro-pptx').setPosition({ slide: 1 }));
		await page.waitForFunction((sel) => !!document.querySelector('nitro-pptx').shadowRoot.querySelector(sel), SLIDE2, { timeout: 30_000 });
		// The first click can land before the edit session exists; click again until the shape is selected.
		for (let attempt = 0; ; attempt++) {
			const c = await page.evaluate((sel) => {
				const b = document.querySelector('nitro-pptx').shadowRoot.querySelector(sel).getBoundingClientRect();
				return { x: b.left + 30, y: b.top + b.height / 2 };
			}, SLIDE2);
			await page.mouse.click(c.x, c.y);
			const selected = await page
				.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === 1, null, { timeout: 4_000 })
				.then(() => true, () => false);
			if (selected) break;
			if (attempt >= 5) throw new Error('slide 2 title never became selected');
		}
		const bytes = await page.evaluate(
			async ([chars, away]) => {
				const el = document.querySelector('nitro-pptx');
				for (const key of chars) await el._d.editorKey({ key }, false);
				// No tick between the last key and the switch or the save, so the refit cannot have landed.
				if (away) await el._d._request('sa', () => el._d._worker.postMessage({ type: 'sa', op: 'sheet', arg: '0' }));
				return Array.from(await el.save());
			},
			[[...EXTRA], switchAway],
		);
		const xml = zipEntries(Buffer.from(bytes))['ppt/slides/slide2.xml']().toString('utf8');
		await page.close();
		return +/<a:ext cx="\d+" cy="(\d+)"/.exec(xml)[1];
	};
	const direct = await editSlide2(false);
	const switched = await editSlide2(true);
	check(direct !== 1463040 && direct > 0, `a direct edit on slide 2 left cy at ${direct}`);
	check(switched === direct, `slide 2 saved cy ${switched} after switching away, ${direct} when saved directly`);

	// ---- One Ctrl+Z reverts the text and the height ----
	await open();
	await typeKeys(EXTRA);
	await until((s) => s.height > 154, 'the box to grow');
	await page.keyboard.press('Control+z');
	await until((s) => s.text === 'Nitro XML' && s.height === 154, 'one Ctrl+Z to restore the text and the 154px height');

	// ---- Deleting the lines shrinks the box back ----
	await open();
	await typeKeys(EXTRA);
	await until((s) => s.height > 154, 'the box to grow');
	const tall = (await state()).height;
	for (let n = EXTRA.length; n > 0; n--) {
		const want = ORIGINAL + EXTRA.slice(0, n - 1);
		await page.keyboard.press('Backspace');
		await page.waitForFunction(([sel, w]) => document.querySelector('nitro-pptx').shadowRoot.querySelector(sel).textContent === w, [TITLE, want], { timeout: 30_000 });
	}
	await until((s) => s.text === 'Nitro XML' && s.height < 154, 'the box to shrink once the extra lines are deleted');
	check((await state()).height < tall, 'deleting the lines did not shrink the box');
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx autofit edit:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx autofit edit: typing grows the box, saved cy and reopen match, one Ctrl+Z reverts both, deleting shrinks');
