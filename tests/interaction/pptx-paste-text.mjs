// SPDX-License-Identifier: MIT
/**
 * PowerPoint: plain text pasted from outside the deck with the slide focused (no text caret) makes a text box.
 * Run: node tests/interaction/pptx-paste-text.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: external text pasted onto a slide selection typing into nothing (or into the selected shape)
 * instead of creating a selected text box; the box taking more than one Ctrl+Z; blank text creating a
 * box; saved slides repeating a p:cNvPr id after a paste and a duplicate.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-paste-text-site');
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

try {
	const context = await browser.newContext({ permissions: ['clipboard-read', 'clipboard-write'], viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e.readonly === false && e.document && typeof e.getContent === 'function';
	}, null, { timeout: 60_000 });

	const T = { timeout: 30_000 };
	// One in-page poll loop per wait: read the state, test the predicate, yield one animation frame.
	const waitState = (read, src) =>
		page.evaluate(
			async ([read, src, ms]) => {
				const el = document.querySelector('nitro-pptx');
				// eslint-disable-next-line no-new-func
				const pred = new Function('s', `return (${src});`);
				const t0 = performance.now();
				for (;;) {
					const s = read === 'content' ? await el.getContent() : await el.getSelection();
					if (pred(s)) return;
					if (performance.now() - t0 > ms) throw new Error(`timed out waiting for ${read}: ${src}`);
					await new Promise((r) => requestAnimationFrame(r));
				}
			},
			[read, src, T.timeout],
		);
	const slideXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
	};
	const cnvIds = (xml) => [...xml.matchAll(/<p:cNvPr id="(\d+)"/g)].map((m) => m[1]);
	const shapeCount = () => page.evaluate(async () => (await document.querySelector('nitro-pptx').getContent()).slides[0].shapes.length);
	const errors = [];
	await page.exposeFunction('__nxErr', (c) => errors.push(c));
	await page.evaluate(() => document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__nxErr(e.detail && e.detail.code)));

	const r = await page.evaluate(() => {
		const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
		return { x: s.x, y: s.y, w: s.width, h: s.height };
	});
	// Empty background: a slide with no shape selected and no text caret.
	await page.mouse.click(r.x + r.w * 0.03, r.y + r.h * 0.9);
	await waitState('selection', '!s.shapeId && !s.textRange');
	const before = await shapeCount();

	// Blank text does nothing.
	await page.evaluate(() => navigator.clipboard.writeText('  \n '));
	await page.keyboard.press('Control+v');
	await page.evaluate(() => document.querySelector('nitro-pptx').getContent());
	check((await shapeCount()) === before, 'whitespace-only paste created a shape');

	// External multi-line text: one new selected text box, centred on the slide.
	await page.evaluate(() => navigator.clipboard.writeText('Pasted line one\nPasted line two'));
	await page.keyboard.press('Control+v');
	await waitState('content', `s.slides[0].shapes.length === ${before + 1} && s.slides[0].shapes.some((sh) => (sh.text || '').includes('Pasted line two'))`);
	const box = await page.evaluate(async () => {
		const el = document.querySelector('nitro-pptx');
		const sh = (await el.getContent()).slides[0].shapes.find((x) => (x.text || '').includes('Pasted line one'));
		return { id: sh.id, text: sh.text };
	});
	check(/Pasted line one\s*\n?\s*Pasted line two/.test(box.text), `text box text was ${JSON.stringify(box.text)}`);
	// The new box is the selection: the API names it, and the outline is painted around it, centred.
	await waitState('selection', `s.shapeId === ${JSON.stringify(box.id)}`);
	const sel = await page.evaluate(() => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const stage = sr.querySelector('[aria-roledescription=slide]');
		const boxes = [...sr.querySelectorAll('.pptx-sel')].map((n) => n.getBoundingClientRect());
		const s = stage.getBoundingClientRect();
		return { n: boxes.length, dx: boxes[0] && boxes[0].x + boxes[0].width / 2 - (s.x + s.width / 2), dy: boxes[0] && boxes[0].y + boxes[0].height / 2 - (s.y + s.height / 2) };
	});
	check(sel.n === 1, `expected one selected shape, found ${sel.n}`);
	check(Math.abs(sel.dx) < 4 && Math.abs(sel.dy) < 4, `pasted box is not centred: off by ${sel.dx},${sel.dy}`);
	const xml = await slideXml();
	check((xml.match(/<a:p>/g) || []).length >= 2 && xml.includes('Pasted line one') && xml.includes('Pasted line two'), 'saved slide lacks the two pasted paragraphs');
	check(xml.includes('txBox="1"'), 'the pasted box is not a text box');
	const ids = cnvIds(xml);
	check(new Set(ids).size === ids.length, `saved cNvPr ids repeat: ${ids}`);

	// Duplicate the new box too, then the ids must still be unique.
	await page.keyboard.press('Control+d');
	await waitState('content', `s.slides[0].shapes.length === ${before + 2}`);
	await waitState('selection', `!!s.shapeId && s.shapeId !== ${JSON.stringify(box.id)}`);
	const ids2 = cnvIds(await slideXml());
	check(new Set(ids2).size === ids2.length, `saved cNvPr ids repeat after Ctrl+D: ${ids2}`);
	await page.keyboard.press('Control+z');
	await waitState('content', `s.slides[0].shapes.length === ${before + 1}`);

	// One Ctrl+Z removes the whole paste.
	await page.keyboard.press('Control+z');
	await waitState('content', `s.slides[0].shapes.length === ${before}`);
	check(!(await slideXml()).includes('Pasted line one'), 'Ctrl+Z left the pasted text box in the package');
	check(errors.length === 0, `unexpected error events: ${errors}`);

	// ---- Ribbon / context-menu Paste reads the system clipboard; a refused read must not be swallowed ----
	const denied = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page2 = await denied.newPage();
	await page2.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page2.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.readonly === false && e.document && typeof e.getContent === 'function' && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, T);
	await page2.evaluate(() => {
		window.__codes = [];
		document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__codes.push(e.detail && e.detail.code + ':' + e.detail.message));
	});
	const codes2 = () => page2.evaluate(() => window.__codes.slice());
	const count2 = () => page2.evaluate(async () => (await document.querySelector('nitro-pptx').getContent()).slides[0].shapes.length);
	const waitCount2 = (n) =>
		page2.evaluate(
			async ([n, ms]) => {
				const el = document.querySelector('nitro-pptx');
				const t0 = performance.now();
				while ((await el.getContent()).slides[0].shapes.length !== n) {
					if (performance.now() - t0 > ms) throw new Error(`timed out waiting for ${n} shapes`);
					await new Promise((r) => requestAnimationFrame(r));
				}
			},
			[n, T.timeout],
		);
	const rect2 = await page2.evaluate(() => {
		const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
		return { x: s.x, y: s.y, w: s.width, h: s.height };
	});
	const empty = { x: rect2.x + rect2.w * 0.03, y: rect2.y + rect2.h * 0.9 };
	const menuPaste = async () => {
		await page2.mouse.click(empty.x, empty.y, { button: 'right' });
		await page2.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.nx-cx') || !!document.querySelector('.ox .nx-cx'), null, T);
		await page2.evaluate(() => {
			const m = document.querySelector('nitro-pptx').shadowRoot.querySelector('.nx-cx') || document.querySelector('.ox .nx-cx');
			[...m.querySelectorAll('[role=menuitem]')].find((x) => x.textContent === 'Paste').click();
		});
	};
	const n2 = await count2();
	const xmlBefore = (await page2.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))).length;
	await menuPaste();
	await page2.waitForFunction(() => window.__codes.some((c) => c.startsWith('clipboard_denied:') && c.includes('refused the paste')), null, T).catch(() => {});
	check((await codes2()).some((c) => c.startsWith('clipboard_denied:') && c.includes('refused the paste')), `refused clipboard read with no in-deck copy did not report clipboard_denied: ${await codes2()}`);
	check((await count2()) === n2, 'refused ribbon paste changed the slide');
	const xmlAfter = (await page2.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))).length;
	check(xmlAfter === xmlBefore, 'refused ribbon paste changed the package');

	// An in-deck shape copy still pastes when the clipboard read is refused.
	// A click on the title edits its text; Escape leaves the shape selected (no text caret), so Ctrl+C copies the shape.
	await page2.mouse.click(rect2.x + rect2.w * 0.5, rect2.y + rect2.h * 0.41);
	await page2.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel[data-mode=edit]'), null, T);
	await page2.keyboard.press('Escape');
	await page2.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel[data-mode=select]'), null, T);
	await page2.evaluate(() => {
		window.__copied = false;
		document.querySelector('nitro-pptx').addEventListener('nitro-copy', () => (window.__copied = true), { once: true });
	});
	await page2.keyboard.press('Control+c');
	// The engine finished the copy once the viewer announces the copied text.
	await page2.waitForFunction(() => window.__copied, null, T);
	await page2.evaluate(() => (window.__codes.length = 0));
	// The ribbon button and the menu item both run shellAction('cmd', 'home.paste').
	await page2.mouse.click(empty.x, empty.y);
	await page2.evaluate(() => document.querySelector('nitro-pptx').shellAction('cmd', 'home.paste'));
	await waitCount2(n2 + 1);
	// (A refused system-clipboard *write* from the copy may be reported late; only a refused paste read counts.)
	check(!(await codes2()).some((c) => c.startsWith('clipboard_denied:') && c.includes('refused the paste')), 'ribbon paste of an in-deck copy reported clipboard_denied');
	await denied.close();
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx paste text:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx paste text: external text makes one selected text box (selection API included), undo removes it, saved ids unique, ribbon paste denial reported');
