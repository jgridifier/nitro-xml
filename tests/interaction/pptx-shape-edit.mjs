// SPDX-License-Identifier: MIT
/**
 * PowerPoint shape keyboard editing and Insert on the built pptx-full demo (Chromium), #536 and #602.
 * Run: node tests/interaction/pptx-shape-edit.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Delete/Backspace, Ctrl+X/C/V and Ctrl+D doing nothing (or editing the shape's text) while a
 * shape is selected; multi-selection acting on one shape only; a repeated paste landing on the
 * previous copy; a refused system clipboard failing silently; Insert > Text Box leaving an empty
 * box behind when the user clicks away, or losing typed text; an insert needing more than one undo.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-shape-edit-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
const EMU_PER_TENTH_INCH = 91440;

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
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	// The system clipboard is refused in this run: shape copy must still work and must say so.
	await page.addInitScript(() => {
		Object.defineProperty(navigator, 'clipboard', {
			configurable: true,
			value: { writeText: () => Promise.reject(new DOMException('denied', 'NotAllowedError')), readText: () => Promise.reject(new DOMException('denied', 'NotAllowedError')) },
		});
		window.__nitroErrors = [];
		document.addEventListener('error', (e) => window.__nitroErrors.push((e.detail && e.detail.code) || String(e.detail)), true);
	});
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	await page.waitForTimeout(400);

	const slideRect = () =>
		page.evaluate(() => {
			const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]');
			const r = s.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height, k: r.width / s.offsetWidth };
		});
	const selCount = () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length);
	const slideXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
	};
	/** Shapes of the saved slide: name, text, offset in EMU. */
	const shapes = async () => {
		const xml = await slideXml();
		const ids = [...xml.matchAll(/<p:cNvPr id="(\d+)"/g)].map((m) => m[1]);
		check(new Set(ids).size === ids.length, `saved slide has duplicate shape ids: ${ids}`);
		return xml.split('<p:sp>').slice(1).map((sp) => {
			const off = /<a:off x="(-?\d+)" y="(-?\d+)"/.exec(sp);
			return { text: [...sp.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join(''), x: off ? +off[1] : NaN, y: off ? +off[2] : NaN, txBox: /txBox="1"/.test(sp) };
		});
	};
	const settle = () => page.waitForTimeout(450);
	const press = async (k) => {
		await page.keyboard.press(k);
		await settle();
	};
	const r = await slideRect();
	const title = [r.x + r.w * 0.5, r.y + r.h * 0.41];
	const sub = [r.x + r.w * 0.5, r.y + r.h * 0.59];
	const empty = [r.x + r.w * 0.03, r.y + r.h * 0.9];
	const clickAt = async ([x, y], opts) => {
		if (opts && opts.shift) await page.keyboard.down('Shift');
		await page.mouse.click(x, y);
		if (opts && opts.shift) await page.keyboard.up('Shift');
		// A plain click on text edits it (PowerPoint); Escape leaves the shape selected, which is what these steps mean.
		else await page.keyboard.press('Escape');
		await settle();
	};
	const count = async (text) => (await shapes()).filter((s) => s.text === text).length;
	const total = async () => (await shapes()).length;
	// The first click starts the edit session; let it finish before the timed steps.
	await page.mouse.click(...title);
	await page.waitForTimeout(2000);
	await clickAt(empty);
	const n0 = await total();
	check(n0 === 3, `expected 3 shapes on slide 1, got ${n0}`);

	// ---- Delete / Backspace on a selected shape, one undo step ----
	for (const key of ['Delete', 'Backspace']) {
		await clickAt(title);
		check((await selCount()) === 1, `${key}: clicking the title did not select it`);
		await press(key);
		check((await count('Nitro XML')) === 0 && (await total()) === n0 - 1, `${key} did not delete the selected shape`);
		await press('Control+z');
		check((await count('Nitro XML')) === 1 && (await total()) === n0, `one Ctrl+Z after ${key} did not restore the shape`);
	}

	// ---- Cut, paste back at the same spot, undo ----
	const orig = (await shapes()).find((s) => s.text === 'Nitro XML');
	await clickAt(title);
	await press('Control+x');
	check((await count('Nitro XML')) === 0, 'Ctrl+X did not remove the shape');
	await press('Control+z');
	check((await count('Nitro XML')) === 1, 'one Ctrl+Z after Ctrl+X did not restore the shape');
	await clickAt(title);
	await press('Control+x');
	await press('Control+v');
	let pasted = (await shapes()).filter((s) => s.text === 'Nitro XML');
	check(pasted.length === 1 && pasted[0].x === orig.x && pasted[0].y === orig.y, `Ctrl+X then Ctrl+V did not put the shape back in place: ${JSON.stringify(pasted)}`);

	// ---- Copy and paste twice: each paste steps 0.1in, one undo each; on the system clipboard denial ----
	await clickAt(title);
	await press('Control+c');
	await press('Control+v');
	await press('Control+v');
	pasted = (await shapes()).filter((s) => s.text === 'Nitro XML').sort((a, b) => a.x - b.x);
	check(pasted.length === 3, `Ctrl+C, Ctrl+V, Ctrl+V gave ${pasted.length} copies of the title, expected 3`);
	if (pasted.length === 3) {
		check(pasted[1].x - orig.x === EMU_PER_TENTH_INCH && pasted[1].y - orig.y === EMU_PER_TENTH_INCH, `first paste not 0.1in off the source: ${pasted[1].x - orig.x}`);
		check(pasted[2].x - orig.x === 2 * EMU_PER_TENTH_INCH, `second paste not a further 0.1in: ${pasted[2].x - orig.x}`);
	}
	check((await selCount()) === 1, 'the pasted shape is not the selection');
	await press('Control+z');
	check((await count('Nitro XML')) === 2, 'one Ctrl+Z did not take back exactly one paste');
	const errs = await page.evaluate(() => window.__nitroErrors);
	check(errs.includes('clipboard_denied'), `a refused system clipboard raised no clipboard_denied error: ${errs}`);
	await press('Control+z');
	check((await count('Nitro XML')) === 1 && (await total()) === n0, 'undoing the second paste then the first did not return to the original slide');

	// ---- Ctrl+D ----
	await clickAt(title);
	await press('Control+d');
	check((await count('Nitro XML')) === 2, 'Ctrl+D did not duplicate the shape');
	await press('Control+z');
	check((await count('Nitro XML')) === 1, 'one Ctrl+Z did not take back the duplicate');

	// ---- Multi-selection: Ctrl+D, Ctrl+C/V, Ctrl+X, Delete each act on every selected shape, one undo ----
	await clickAt(title);
	await clickAt(sub, { shift: true });
	check((await selCount()) === 2, 'Shift+click did not make a two-shape selection');
	await press('Control+d');
	check((await total()) === n0 + 2, `Ctrl+D on two shapes gave ${(await total()) - n0} copies`);
	await press('Control+z');
	check((await total()) === n0, 'one Ctrl+Z did not take back both duplicates');
	await clickAt(title);
	await clickAt(sub, { shift: true });
	await press('Control+c');
	await press('Control+v');
	check((await total()) === n0 + 2 && (await selCount()) === 2, `multi paste gave ${(await total()) - n0} new shapes / ${await selCount()} selected, expected 2 / 2`);
	await press('Control+z');
	check((await total()) === n0, 'one Ctrl+Z did not take back the whole multi paste');
	await clickAt(title);
	await clickAt(sub, { shift: true });
	await press('Control+x');
	check((await total()) === n0 - 2, `multi Ctrl+X removed ${n0 - (await total())} shapes, expected 2`);
	await press('Control+v');
	check((await total()) === n0, 'pasting the multi cut did not restore both shapes');
	await press('Control+z');
	await press('Control+z');
	check((await total()) === n0, 'undoing the multi cut and paste did not return to the original');
	await clickAt(title);
	await clickAt(sub, { shift: true });
	await press('Delete');
	check((await total()) === n0 - 2, `multi Delete removed ${n0 - (await total())} shapes, expected 2`);
	await press('Control+z');
	check((await total()) === n0, 'one Ctrl+Z did not restore both deleted shapes');

	// ---- Text editing: the same keys act on the text, Escape returns to the shape ----
	await clickAt(title);
	await page.mouse.dblclick(title[0], title[1]);
	await settle();
	await press('Backspace');
	check((await total()) === n0, 'Backspace while editing text deleted the shape');
	// The click and the double click make a triple click, which selects the whole title: Backspace removes that text (the pasted title is addressed by its painted id).
	check((await count('Nitro XML')) === 0 && (await shapes()).some((s) => s.txBox && s.text === '' && s.y === orig.y), 'Backspace while editing text did not remove the selected title text');
	await press('Escape');
	await press('Delete');
	check((await total()) === n0 - 1, 'Escape then Delete did not delete the shape');
	await press('Control+z');
	check((await total()) === n0, 'one Ctrl+Z did not restore the shape deleted after Escape');
	await press('Control+z');

	// ---- Insert > Text Box: typing at once, kept; an empty box goes when you click away ----
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();
	await page.getByRole('button', { name: 'Text Box', exact: true }).click();
	await page.mouse.click(r.x + 200, r.y + 400);
	await settle();
	await page.keyboard.type('Typed box', { delay: 150 });
	await settle();
	if (process.env.DEBUG_STEPS) console.error('after typing', JSON.stringify(await shapes()), 'selected', await selCount());
	await clickAt(empty);
	let all = await shapes();
	check(all.some((s) => s.txBox && s.text === 'Typed box'), 'text typed right after Insert > Text Box was not kept');
	await page.getByRole('button', { name: 'Text Box', exact: true }).click();
	await page.mouse.click(r.x + 200, r.y + 450);
	await settle();
	await clickAt(empty);
	all = await shapes();
	check(all.length === n0 + 1, `an empty text box stayed after clicking away: ${all.length} shapes, expected ${n0 + 1}`);
	// The discarded box left no history: the first undo takes back the typing, the second the insert.
	await press('Control+z');
	check((await shapes()).every((s) => s.text !== 'Typed box'), 'Ctrl+Z after the discarded empty box did not undo the typing (history left a stray step)');
	await press('Control+z');
	check((await total()) === n0, 'the second Ctrl+Z did not remove the typed text box');

	// ---- Insert > Shape gallery, placement, one undo ----
	await page.getByRole('button', { name: 'Shapes', exact: true }).click();
	await page.getByRole('menuitem', { name: 'Oval', exact: true }).waitFor();
	const items = await page.getByRole('menuitem').evaluateAll((els) => els.map((e) => e.getAttribute('aria-label')));
	for (const want of ['Rectangle', 'Rectangle: Rounded Corners', 'Oval', 'Arrow: Right']) check(items.includes(want), `shape gallery lacks ${want}: ${items}`);
	await page.getByRole('menuitem', { name: 'Oval', exact: true }).click();
	await page.mouse.move(r.x + 120, r.y + 300);
	await page.mouse.down();
	await page.mouse.move(r.x + 320, r.y + 400, { steps: 4 });
	await page.mouse.up();
	await settle();
	check(/prst="ellipse"/.test(await slideXml()), 'Oval was not inserted');
	check((await total()) === n0 + 1, 'Oval insert changed the shape count by more than one');
	await press('Control+z');
	check(!/prst="ellipse"/.test(await slideXml()) && (await total()) === n0, 'one Ctrl+Z did not remove the inserted Oval');

	// ---- Enter splits a paragraph: the save keeps both paragraphs and the run formatting, and reopens the same ----
	// Catches: a multi-paragraph text edit saved into one run (paragraphs and the run's rPr lost, or text duplicated).
	const titleParas = () =>
		page.evaluate(() => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const el = [...sr.querySelectorAll('[data-element-id]')].find((e) => /Nitro|XML/.test(e.textContent));
			return el ? [...el.querySelectorAll('.pptxv-para')].map((p) => p.textContent) : [];
		});
	const titleParaCount = '(() => { const sr = document.querySelector("nitro-pptx").shadowRoot; const el = [...sr.querySelectorAll("[data-element-id]")].find((e) => /Nitro|XML/.test(e.textContent)); return el ? el.querySelectorAll(".pptxv-para").length : 0; })()';
	// Double click the word "Nitro": it becomes the selection, and Right collapses the caret after it.
	const nitroBox = await page.evaluate(() => {
		for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
			if (s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro')) {
				const rng = document.createRange();
				rng.setStart(s.firstChild, 0);
				rng.setEnd(s.firstChild, 3);
				const b = rng.getBoundingClientRect();
				return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
			}
		}
		return null;
	});
	check(nitroBox !== null, 'title span "Nitro" not found');
	await page.mouse.dblclick(nitroBox.x, nitroBox.y);
	// Edit mode: the engine paints the text selection range (`nxph-r`) once the double click starts the text edit.
	await page.waitForFunction(() => { const sr = document.querySelector('nitro-pptx').shadowRoot; return sr.querySelector('.nxph-r') !== null; }, null, { timeout: 20_000 });
	await page.keyboard.press('ArrowRight');
	await page.keyboard.press('Enter');
	await page.waitForFunction(`${titleParaCount} === 2`, null, { timeout: 20_000 });
	const splitXml = await slideXml();
	const splitBody = /<a:p>.*<\/a:p>/s.exec(splitXml.split('<p:sp>').slice(1).find((sp) => /Nitro/.test(sp)) || '');
	const splitParas = splitBody ? splitBody[0].split('</a:p>').filter((p) => p.includes('<a:p>')) : [];
	check(splitParas.length === 2, `Enter in the title saved ${splitParas.length} paragraphs, expected 2: ${splitBody && splitBody[0]}`);
	for (const p of splitParas) {
		const fill = p.indexOf('<a:solidFill>');
		const latin = p.indexOf('<a:latin');
		check(/b="1"/.test(p) && fill >= 0 && latin > fill && /typeface="Calibri"/.test(p), `a split paragraph lost the title's run properties or their schema order: ${p}`);
	}
	check(splitParas.map((p) => [...p.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join('')).join('|') === 'Nitro| XML', `Enter split the title text wrongly: ${splitParas}`);
	const savedBytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	await page.locator('input[type=file]').setInputFiles({ name: 'split.pptx', mimeType: 'application/octet-stream', buffer: savedBytes });
	await page.waitForFunction(`${titleParaCount} === 2`, null, { timeout: 20_000 });
	check((await titleParas()).join('|') === 'Nitro| XML', `the reopened deck shows the title as ${JSON.stringify(await titleParas())}, expected Nitro| XML`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx shape edit:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx shape edit: Delete, Ctrl+X/C/V/D on single and multi selection, paste offset, text vs shape keys, Insert Text Box, shape gallery, Enter split save and reopen, undo');
