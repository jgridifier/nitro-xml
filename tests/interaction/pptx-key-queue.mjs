// SPDX-License-Identifier: MIT
/**
 * PowerPoint key queue on the built pptx-full demo (Chromium), lane 10 of #557: characters and arrow nudges that pile
 * up behind a slow commit are sent as one engine key. A 6x CPU slowdown on the page makes keys pile up; the typist is
 * not slowed (keys go out back to back).
 * Run: node tests/interaction/pptx-key-queue.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a ribbon command (Format Painter paste) run while keys are still in flight acting on the selection from before
 * them, so a whole-text selection made by Ctrl+Shift+Home behind a typed character was refused as "part of a text box"; a folded burst losing, doubling or reordering characters around Backspace, Enter and arrow keys; a typed run
 * becoming more than one undo step; ten fast Arrow presses ending anywhere but exactly +10 nudges, one undo reverting
 * more or less than one nudge, or the nudge preview offset left on the shape after the paint.
 * Waits are on state, never on a fixed delay.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-key-queue-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
const T = { timeout: 30_000, polling: 'raf' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(process.env.NX_LAT_LOADER || join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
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

/** Page-side helpers: the title shape's paragraphs and its painted box. */
const HELPERS = () => {
	const sr = () => document.querySelector('nitro-pptx').shadowRoot;
	const title = () => [...sr().querySelectorAll('[data-element-id]')].find((e) => !e.parentElement.closest('[data-element-id]') && e.getAttribute('data-pptx-kind') === 'text');
	window.__paras = () => [...title().querySelectorAll('.pptxv-para')].map((p) => p.textContent);
	window.__box = () => {
		const e = title();
		return { left: parseFloat(e.style.left), top: parseFloat(e.style.top), shift: e.style.translate, selShift: sr().querySelector('.pptx-sel')?.style.translate ?? '' };
	};
	// Count the keys that reach the engine, to show the burst really was folded.
	window.__posts = 0;
	const hook = () => {
		const el = document.querySelector('nitro-pptx');
		const w = el.document && el.document._worker;
		if (!w || w.__hooked) return !!w;
		w.__hooked = 1;
		const post = w.postMessage.bind(w);
		w.postMessage = (m, ...r) => {
			if (m && m.type === 'mut-frame' && m.op === 'k') {
				window.__posts++;
				if (window.__hold) return void setTimeout(() => post(m, ...r), window.__hold); // a slow engine: keys stay in flight
			}
			return post(m, ...r);
		};
		return true;
	};
	window.__hook = hook;
};

const open = async () => {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	const errors = [];
	page.on('pageerror', (e) => errors.push(String(e)));
	page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
	await page.addInitScript(HELPERS);
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span') && window.__hook();
	}, null, T);
	await (await page.context().newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: 6 });
	return { page, errors };
};
const waitParas = async (page, want, what) => {
	try {
		await page.waitForFunction((w) => JSON.stringify(window.__paras()) === w, JSON.stringify(want), T);
	} catch (e) {
		throw new Error(`${what}: want ${JSON.stringify(want)}, have ${JSON.stringify(await page.evaluate(() => window.__paras()))}`, { cause: e });
	}
};
const clickTitleEnd = async (page) => {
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
};
const savedTitle = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
};

try {
	// ---- A burst with Backspace, Enter, arrows and Home/End mixed in lands exactly, in order ----
	{
		const { page, errors } = await open();
		await clickTitleEnd(page);
		await page.evaluate(() => (window.__posts = 0));
		const keys = [
			...'abc', 'Backspace', 'd', 'Enter', ...'ef', 'ArrowLeft', 'X', 'ArrowLeft', 'ArrowLeft', 'Y', 'End', 'Z',
			...'ghijkxyz', 'ArrowLeft', 'ArrowLeft', 'Delete', 'Home', 'H',
		];
		for (const k of keys) await page.keyboard.press(k);
		// abc, Backspace, d, Enter, ef | Left, X (eX|f) | Left Left, Y (Y|eXf) | End, Z | the letters, Left Left (x|yz),
		// Delete (drops y), Home, H. The second paragraph stays shorter than one line of the title box, so Home goes to
		// the paragraph start; in a wrapped paragraph Home goes to the start of the caret's line, as PowerPoint does.
		const want = ['Nitro XMLabd', 'HYeXfZghijkxz'];
		await waitParas(page, want, 'mixed burst');
		const posts = await page.evaluate(() => window.__posts);
		check(posts < keys.length, `${keys.length} keys made ${posts} engine keys: nothing was folded, the burst proves nothing`);
		check(errors.length === 0, `page errors: ${errors.slice(0, 3).join(' | ')}`);
		await page.close();
	}
	// ---- A typed run is one undo step, however it was folded ----
	{
		const { page } = await open();
		await clickTitleEnd(page);
		await page.keyboard.type('abcdefghijklmnopqrstuvwx', { delay: 0 });
		await waitParas(page, ['Nitro XMLabcdefghijklmnopqrstuvwx'], 'typed run');
		await page.keyboard.press('Control+z');
		await waitParas(page, ['Nitro XML'], 'one undo reverts the whole run');
		await page.close();
	}
	// ---- A command waits for the keys before it: it sees the selection they made ----
	{
		const { page, errors } = await open();
		await clickTitleEnd(page);
		await page.keyboard.press('Control+End');
		await page.evaluate(() => (window.__hold = 400));
		await page.keyboard.press('a');
		await page.keyboard.press('Control+Shift+Home');
		const r = await page.evaluate(() => document.querySelector('nitro-pptx').shellAction('cmd', 'home.format-paste'));
		check(!(r && r.pe && r.pe.code === 'painter_text_range_unsupported'), 'Paste Formatting ran before the Ctrl+Shift+Home before it: the whole-text selection was refused as a part of the text');
		check(errors.length === 0, `page errors: ${errors.slice(0, 3).join(' | ')}`);
		await page.close();
	}
	// ---- Ten fast arrow presses end at exactly +10 nudges; one undo reverts one nudge; no offset is left over ----
	{
		const { page, errors } = await open();
		const pt = await page.evaluate(() => {
			const s = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-pptx-element]')][0].getBoundingClientRect();
			return { x: s.left + 4, y: s.top + s.height / 2 };
		});
		await page.mouse.click(pt.x, pt.y);
		await page.waitForFunction(() => {
			const n = document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel');
			return n && n.dataset.mode === 'select';
		}, null, T);
		const b0 = await page.evaluate(() => window.__box());
		await page.evaluate(() => (window.__posts = 0));
		for (let i = 0; i < 10; i++) await page.keyboard.press('ArrowRight');
		try {
			await page.waitForFunction((l) => {
				const b = window.__box();
				return b.left === l && b.shift === '' && b.selShift === '';
			}, b0.left + 80, T);
		} catch (e) {
			throw new Error(`10 nudges: want left ${b0.left + 80}, have ${JSON.stringify(await page.evaluate(() => window.__box()))}`, { cause: e });
		}
		check((await page.evaluate(() => window.__box())).top === b0.top, 'nudging right moved the shape vertically');
		const off = /<a:off x="(\d+)" y="(\d+)"\/>/.exec(await savedTitle(page));
		check(off && Number(off[1]) % 9525 === 0, `saved x offset ${off && off[1]} is not a whole number of px`);
		await page.keyboard.press('Control+z');
		try {
			await page.waitForFunction((l) => window.__box().left === l && window.__box().shift === '', b0.left + 72, T);
		} catch (e) {
			throw new Error(`one undo after 10 nudges: want left ${b0.left + 72}, have ${JSON.stringify(await page.evaluate(() => window.__box()))}`, { cause: e });
		}
		check(errors.length === 0, `page errors: ${errors.slice(0, 3).join(' | ')}`);
		await page.close();
	}
} catch (e) {
	failures.push(String(e.message || e));
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx key queue:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx key queue: mixed burst exact and folded, typed run is one undo, 10 nudges = +10 steps, one undo = one nudge');
