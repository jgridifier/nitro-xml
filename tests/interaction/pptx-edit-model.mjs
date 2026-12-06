// SPDX-License-Identifier: MIT
/**
 * PowerPoint selection and text-edit state model on the built pptx-full demo (Chromium), lane 2 of #557.
 * Run: node tests/interaction/pptx-edit-model.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a click into text showing no caret until a key is typed; arrows nudging the shape while the caret is in
 * its text (or moving the caret of a merely selected shape); the outline not telling edit (dashed) from select
 * (solid); Esc not stepping edit -> select -> none; a border click placing a caret; a Shift+click multi-select
 * keeping a caret and showing handles on only one shape; Insert > Text Box leaving an older text selection that
 * swallows the first typed letter in another shape; Ctrl+Z doing nothing while focus is on the slide rail, or the rail rebuild after a reorder dropping that focus.
 * Waits are on state, never on a fixed delay.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const site = join(HERE, 'out/pptx-edit-model-site');
assemble(site);
const server = await startBuilt(site);
const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
const T = { timeout: 30_000, polling: 'raf' };

/** `fn(el, sr, arg)` in the page against the viewer element. */
const q = (page, fn, arg) =>
	page.evaluate(([src, a]) => {
		const el = document.querySelector('nitro-pptx');
		return new Function('el', 'sr', 'a', `return (${src})(el, sr, a)`)(el, el.shadowRoot, a);
	}, [fn.toString(), arg]);
/** Page-side snapshot of the selection chrome: outlines (mode, style, box, handles) and the caret. */
const SNAP = () => {
	const el = document.querySelector('nitro-pptx');
	const sr = el.shadowRoot;
	const sel = [...sr.querySelectorAll('.pptx-sel')].map((n) => {
		const r = n.getBoundingClientRect();
		return { mode: n.dataset.mode, style: getComputedStyle(n).borderTopStyle, x: r.x, y: r.y, handles: n.querySelectorAll('.pptx-handle').length };
	});
	const c = sr.querySelector('.nxpc');
	return { sel, caret: getComputedStyle(c).display !== 'none' ? c.getBoundingClientRect().x : null, text: el._nxPptxSel ? el._nxPptxSel.text : null };
};
const snap = (page) => page.evaluate(SNAP);
/** Wait until `pred(snapshot, arg)` (a sync, self-contained function) holds; on timeout report the last snapshot. */
const waitState = async (page, pred, arg, what) => {
	try {
		await page.waitForFunction(([snapSrc, predSrc, a]) => new Function('s', 'a', `return (${predSrc})((${snapSrc})(), a)`)(null, a), [SNAP.toString(), pred.toString(), arg], T);
	} catch (e) {
		throw new Error(`${what}: not reached; last state ${JSON.stringify(await snap(page))}`, { cause: e });
	}
};
const pollNode = async (fn, match, label, ms = 30_000) => {
	const end = Date.now() + ms;
	for (;;) {
		const v = await fn();
		if (match(v)) return v;
		if (Date.now() > end) throw new Error(`${label}: not reached`);
		await new Promise((r) => setTimeout(r, 50));
	}
};

async function open() {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	const errors = [];
	page.on('pageerror', (e) => errors.push(String(e)));
	page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && !e.document._eR && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span') && document.querySelectorAll('.pl > button').length >= 2;
	}, null, T);
	return { page, errors };
}
const slideXml = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
};
const shapes = (xml) => xml.split('<p:sp>').slice(1);
const textOf = (sp) => [...sp.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join('');

try {
	// ---- Click a glyph: edit; Esc: select; Esc: none; a border click: select ----
	{
		const { page, errors } = await open();
		const pts = await q(page, (el, sr) => {
			const span = [...sr.querySelectorAll('.pptxv-para span')].find((s) => s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro'));
			const shape = span.closest('[data-pptx-element]');
			const rng = document.createRange();
			rng.setStart(span.firstChild, 0);
			rng.setEnd(span.firstChild, 3);
			const b = rng.getBoundingClientRect();
			const s = shape.getBoundingClientRect();
			return { glyph: { x: b.left + b.width / 2, y: b.top + b.height / 2 } };
		});
		await page.mouse.click(pts.glyph.x, pts.glyph.y);
		await waitState(page, (s) => s.sel.length === 1 && s.sel[0].mode === 'edit' && s.caret !== null, null, 'click on a glyph: caret and data-mode=edit');
		const edit = await snap(page);
		check(edit.sel[0].style === 'dashed', `edit outline is ${edit.sel[0].style}, expected dashed`);
		await page.keyboard.press('ArrowRight');
		await waitState(page, (s, x) => s.caret !== null && s.caret > x, edit.caret, 'ArrowRight moves the caret right');
		const moved = await snap(page);
		check(moved.sel[0].x === edit.sel[0].x && moved.sel[0].y === edit.sel[0].y, `ArrowRight in edit moved the shape (${edit.sel[0].x},${edit.sel[0].y}) -> (${moved.sel[0].x},${moved.sel[0].y})`);

		await page.keyboard.press('Escape');
		await waitState(page, (s) => s.sel.length === 1 && s.sel[0].mode === 'select' && s.caret === null, null, 'Esc from edit: no caret, data-mode=select');
		const sel = await snap(page);
		check(sel.sel[0].style === 'solid', `select outline is ${sel.sel[0].style}, expected solid`);
		await page.keyboard.press('ArrowRight');
		await waitState(page, (s, x) => s.sel.length === 1 && s.sel[0].x > x, sel.sel[0].x, 'ArrowRight nudges the selected shape');

		await page.keyboard.press('Escape');
		await waitState(page, (s) => s.sel.length === 0 && s.caret === null, null, 'second Esc: nothing selected');

		// The nudge moved the shape: aim at where its left edge is now.
		const border = await q(page, (el, sr) => {
			const s = sr.querySelector('[data-pptx-element]').getBoundingClientRect();
			return { x: s.left + 4, y: s.top + s.height / 2 };
		});
		await page.mouse.click(border.x, border.y);
		await waitState(page, (s) => s.sel.length === 1 && s.sel[0].mode === 'select' && s.caret === null, null, 'a border click selects (solid), no caret');
		check(errors.length === 0, `page errors: ${JSON.stringify(errors)}`);
		await page.close();
	}

	// ---- Multi-select: no caret, handles on each shape ----
	{
		const { page, errors } = await open();
		const pts = await q(page, (el, sr) =>
			[...sr.querySelectorAll('[data-pptx-element]')].slice(0, 2).map((n) => {
				const r = n.getBoundingClientRect();
				return { x: r.left + 2, y: r.top + r.height / 2 };
			}),
		);
		check(pts.length === 2, 'the demo slide has fewer than two shapes');
		await page.mouse.click(pts[0].x, pts[0].y);
		await waitState(page, (s) => s.sel.length === 1 && s.sel[0].mode === 'select', null, 'first shape selected');
		await page.keyboard.down('Shift');
		await page.mouse.click(pts[1].x, pts[1].y);
		await page.keyboard.up('Shift');
		await waitState(page, (s) => s.sel.length === 2, null, 'Shift+click selects a second shape');
		const m = await snap(page);
		check(m.caret === null, 'multi-select shows a caret');
		check(m.sel.every((o) => o.handles === 9), `multi-select handles per shape: ${m.sel.map((o) => o.handles)}`);
		check(errors.length === 0, `page errors: ${JSON.stringify(errors)}`);
		await page.close();
	}

	// ---- Insert > Text Box after a Find match: "New" goes only to the new box ----
	{
		const { page, errors } = await open();
		const before = shapes(await slideXml(page)).map(textOf);
		await page.locator('nitro-pptx').first().click({ position: { x: 700, y: 400 } });
		await page.keyboard.press('Control+f');
		await page.locator('[data-testid=find-replace-dialog]').waitFor({ state: 'visible', timeout: 30_000 });
		await page.keyboard.type('office');
		await page.keyboard.press('Enter');
		await waitState(page, (s) => s.text === 'Office', null, 'Find selects the match');
		await page.keyboard.press('Escape');
		await page.locator('[data-testid=find-replace-dialog]').waitFor({ state: 'hidden', timeout: 30_000 });
		const r = await q(page, (el, sr) => {
			const s = sr.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
			return { x: s.x, y: s.y };
		});
		await page.getByRole('tab', { name: 'Insert', exact: true }).click();
		await page.getByRole('button', { name: 'Text Box', exact: true }).click();
		await page.mouse.move(r.x + 300, r.y + 120);
		await page.mouse.down();
		await page.mouse.move(r.x + 560, r.y + 190, { steps: 4 });
		await page.mouse.up();
		await page.waitForFunction(() => document.querySelector('nitro-pptx')._nxFreshBox === true, null, T);
		await page.keyboard.type('New', { delay: 30 });
		const after = shapes(await pollNode(() => slideXml(page), (x) => x.includes('>New<'), 'the typed text reaches the saved slide'));
		const withNew = after.filter((sp) => textOf(sp).includes('New'));
		check(withNew.length === 1 && /txBox="1"/.test(withNew[0]) && textOf(withNew[0]) === 'New', `"New" is in ${withNew.length} shapes: ${withNew.map(textOf)}`);
		const others = after.filter((sp) => sp !== withNew[0]).map(textOf);
		check(JSON.stringify(others) === JSON.stringify(before), `other shapes changed: ${JSON.stringify(before)} -> ${JSON.stringify(others)}`);
		check(errors.length === 0, `page errors: ${JSON.stringify(errors)}`);
		await page.close();
	}

	// ---- Ctrl+Z with focus on the slide rail undoes a thumbnail reorder ----
	{
		const { page, errors } = await open();
		// The rail's aria-labels are "Slide N" by position, so the order is read from the deck's slide contents.
		const order = () => page.evaluate(async () => (await document.querySelector('nitro-pptx').getContent()).slides.map((sl) => sl.shapes.map((x) => x.text).join('/')).join('|'));
		const orig = await order();
		// The reorder rebuilds the rail after the deck changes; count rebuilds so the test waits for that one.
		await page.evaluate(() => {
			window.__rebuilds = 0;
			new MutationObserver(() => window.__rebuilds++).observe(document.querySelector('.pl'), { childList: true });
		});
		await page.locator('.pl > button').first().focus();
		await page.keyboard.press('Alt+ArrowDown');
		await pollNode(order, (o) => o !== orig, 'the reorder moved the slide');
		await page.waitForFunction(() => window.__rebuilds > 0, null, T);
		// No re-focus here: the rebuilt rail must keep focus itself, or Ctrl+Z goes to the page body.
		const inRail = await page.evaluate(() => !!document.activeElement.closest('.pl'));
		check(inRail, 'focus left the slide rail when the reorder rebuilt it');
		await page.keyboard.press('Control+z');
		await pollNode(order, (o) => o === orig, 'Ctrl+Z restores the original order');
		check(errors.length === 0, `page errors: ${JSON.stringify(errors)}`);
		await page.close();
	}
} catch (e) {
	failures.push(String((e && e.message) || e));
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx edit model:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx edit model: click edits (dashed, caret), Esc steps edit -> select -> none, border selects, multi-select has no caret, Insert Text Box types only into the new box, Ctrl+Z works from the rail');
