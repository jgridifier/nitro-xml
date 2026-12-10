// SPDX-License-Identifier: MIT
/**
 * Text that overflows its text box is hit where it is painted (#1270), Chromium on the pptx-full demo, real mouse and
 * keyboard. The demo's "Files never leave the device" box has its autofit turned off (the deck is rewritten on the way in),
 * and seven paragraphs typed into it run past the box's bottom edge and the card behind it. In PowerPoint that text is
 * clicked, selected and edited where it is drawn:
 *  - a click on an overflowing line puts the caret in that text box, at that line;
 *  - a triple click on an overflowing paragraph selects its text and Tab indents the paragraph (it does not cycle the shapes);
 *  - a drag from the box's first line down onto an overflowing line selects the text between;
 *  - a click beside the overflowing text (no text there) still hits the card behind it;
 *  - a shape in front of the overflow still wins where it overlaps the text.
 * Waits are on state only (a polled page state), never a fixed delay and never an async predicate in waitForFunction.
 * Run: node tests/interaction/pptx-overflow-hit.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { readFileSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, pollUntil, trackErrors, findDiag, zipEntries } from './lib.mjs';
import { zip } from './pptx-show-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 20_000;
const SLIDE = 'ppt/slides/slide2.xml';
const BOX = `${SLIDE}-shape-4`; // "Files never leave the device"
const CARD = `${SLIDE}-shape-1`; // the rounded card behind it
const COVER = `${SLIDE}-shape-13`; // added below: a rectangle in front of the box's last line
const EXTRA = 7;

/**
 * The demo deck with the box's autofit off (so its text overflows instead of growing the box) and a filled rectangle
 * after it, in front of the box, over the slide area where the last typed line falls.
 */
const deck = () => {
	const z = zipEntries(readFileSync(join(HERE, '../../demo/samples/deck.pptx')));
	const files = {};
	for (const name of Object.keys(z)) files[name] = z[name]();
	const emu = (px) => Math.round(px * 9525);
	const cover =
		`<p:sp><p:nvSpPr><p:cNvPr id="40" name="Cover"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="${emu(100)}" y="${emu(608)}"/>` +
		`<a:ext cx="${emu(300)}" cy="${emu(60)}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="2B579A"/></a:solidFill></p:spPr></p:sp>`;
	files[SLIDE] = Buffer.from(
		files[SLIDE].toString('utf8').replace(/<a:spAutoFit\/>/g, '<a:noAutofit/>').replace('</p:spTree>', `${cover}</p:spTree>`),
	);
	return zip(files);
};

/** One synchronous read of the box, its paragraphs and the selection. */
const readState = () => {
	const el = document.querySelector('nitro-pptx');
	const sr = el.shadowRoot;
	const box = sr.querySelector('[data-element-id="ppt/slides/slide2.xml-shape-4"]');
	if (!box) return null;
	const f = box.getBoundingClientRect();
	const card = sr.querySelector('[data-element-id="ppt/slides/slide2.xml-shape-1"]').getBoundingClientRect();
	return {
		frame: { left: f.left, right: f.right, top: f.top, bottom: f.bottom },
		card: { left: card.left, right: card.right, top: card.top, bottom: card.bottom },
		paras: [...box.querySelectorAll('.pptxv-para')].map((p) => {
			const r = p.getBoundingClientRect();
			return { text: p.textContent, left: r.left, right: r.right, top: r.top, bottom: r.bottom };
		}),
		selected: [...sr.querySelectorAll('.pptx-sel[data-for]')].map((n) => n.dataset.for),
		text: el._nxPptxSel ? el._nxPptxSel.text : null,
	};
};
const state = (page) => page.evaluate(readState);
const readSelected = () => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel[data-for]')].map((n) => n.dataset.for);
/** Wait for exactly shape `id` to be selected; the empty string when it is, else what was selected instead. */
const selectedIs = (page, id, label) =>
	pollUntil(page, readSelected, null, (s) => s.length === 1 && s[0] === id, { timeout: T, label })
		.then(() => '')
		.catch((e) => e.message);
/** The engine's text caret `[shape id, offset]` (or null), as a page function for `pollUntil`. */
const readCaret = async () => (await document.querySelector('nitro-pptx').shellAction('pptx-caret', '')).k;
const errors = (page) => page.evaluate(() => window.__nxErrs || []);

/** Serve the rewritten deck to the demo page. */
async function serveDeck(page) {
	await page.route('**/samples/deck.pptx', (route) => route.fulfill({ body: deck(), contentType: 'application/octet-stream' }));
}
/** On the demo's second slide, type seven lines after the box's first paragraph and wait for them to paint. */
async function typeLines(page, count = EXTRA) {
	const thumb = await page.evaluate(() => {
		const b = document.querySelectorAll('.pl > button')[1].getBoundingClientRect();
		return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
	});
	await page.mouse.click(thumb.x, thumb.y);
	await pollUntil(page, () => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-element-id="ppt/slides/slide2.xml-shape-4"]') !== null, null, Boolean, { timeout: T, label: 'slide 2 painted' });
	await page.locator('nitro-pptx').first().getByText('Files never leave').first().click();
	await page.keyboard.press('Control+End');
	for (let i = 1; i <= count; i++) {
		await page.keyboard.press('Enter');
		await page.keyboard.type(`Line ${i}`);
	}
	const s = await pollUntil(page, readState, null, (o) => o && o.paras.length === count + 1 && o.paras[count].text === (count ? `Line ${count}` : 'Files never leave the device'), { timeout: T, label: `${count} lines painted` });
	if (!count) return s;
	// The text runs past the box's bottom edge, the card's bottom edge, and down to the cover.
	const last = s.paras[count];
	if (!(last.top > s.frame.bottom)) throw new Error(`the last line does not overflow the box: ${JSON.stringify({ frame: s.frame, last })}`);
	return s;
}
/** The first paragraph drawn wholly below `y`. */
const firstBelow = (s, y) => s.paras.findIndex((p) => p.top >= y);
/** A point on paragraph `p`, 8 px in from its left and at `at` of its height. */
const on = (p, at = 0.5) => ({ x: p.left + 8, y: p.top + (p.bottom - p.top) * at });
/** Offset in the box's flat text of the start of paragraph `k`. */
const startOf = (s, k) => s.paras.slice(0, k).reduce((n, p) => n + [...p.text].length + 1, 0);

const CHECKS = [
	{
		id: 'pptx.overflow-hit.click-on-overflowing-line-places-the-caret',
		// Catches: a click on text drawn below its box's bottom edge landing on the shape behind (the card) instead of in the
		// text box, so the caret never goes to the line that was clicked.
		async fn(page) {
			const s = await typeLines(page);
			const k = firstBelow(s, s.frame.bottom);
			const near = firstBelow(s, s.card.bottom); // wholly below the card as well: only the slide is behind it
			if (k < 0 || near < 0) return `no overflowing line: ${JSON.stringify(s.paras)}`;
			for (const j of [k, near]) {
				// Click away first, so the press is a first click on the line, not a move within an open edit.
				await page.mouse.click(s.frame.left + 100, s.card.top - 20); // bare slide between the title and the card
				await pollUntil(page, readState, null, (o) => o.selected.length === 0, { timeout: T, label: 'selection cleared' });
				const p = on(s.paras[j]);
				await page.mouse.click(p.x, p.y);
				const k = await pollUntil(page, readCaret, null, (c) => c && c[0] === BOX, { timeout: T, label: `caret in the box after clicking line ${j}` }).catch((e) => ({ err: e.message }));
				if (k.err) return k.err;
				const start = startOf(s, j);
				if (k[1] < start || k[1] > start + [...s.paras[j].text].length) return `line ${j} clicked, the caret is at ${k[1]}, want ${start}..${start + [...s.paras[j].text].length}`;
				const bad = await selectedIs(page, BOX, `the text box selected after clicking line ${j}`);
				if (bad) return bad;
			}
			return '';
		},
	},
	{
		id: 'pptx.overflow-hit.triple-click-overflowing-paragraph-then-tab-indents-it',
		// Catches: a triple click on an overflowing paragraph selecting nothing in the text box (it landed on the card), so
		// Tab cycled the shapes instead of indenting the paragraph.
		async fn(page) {
			const s = await typeLines(page);
			const k = firstBelow(s, s.frame.bottom);
			const p = on(s.paras[k]);
			await page.mouse.click(p.x, p.y, { clickCount: 3 });
			const sel = await pollUntil(page, readState, null, (o) => !!o.text && o.text.includes(s.paras[k].text), { timeout: T, label: `the text of line ${k} selected` }).catch((e) => ({ err: e.message }));
			if (sel.err) return sel.err;
			if (sel.selected.length !== 1 || sel.selected[0] !== BOX) return `selection after the triple click: ${JSON.stringify(sel.selected)}`;
			await page.keyboard.press('Tab');
			// Tab reaches the model on the next frame: poll saved copies until a paragraph carries a level.
			const levelsOf = (bytes) => {
				const xml = zipEntries(Buffer.from(bytes))[SLIDE]().toString('utf8');
				const paras = xml.split('<p:sp>').find((sp) => sp.includes('Line 1</a:t>')).split('</a:p>').slice(0, -1);
				return paras.map((q) => (/<a:pPr[^>]*\slvl="(\d)"/.exec(q) || [])[1] || '0');
			};
			const saved = await pollUntil(page, async () => Array.from(await document.querySelector('nitro-pptx').save()), null, (a) => levelsOf(a)[k] === '1', { timeout: T, label: `line ${k} indented in the saved slide` }).catch((e) => ({ err: e.message.split('; last observed')[0] }));
			if (saved.err) return `${saved.err} (Tab did not indent the selected paragraph)`;
			const after = await state(page);
			if (after.selected.length !== 1 || after.selected[0] !== BOX) return `after Tab the selection is ${JSON.stringify(after.selected)}, want the text box (Tab cycled the shapes)`;
			return '';
		},
	},
	{
		id: 'pptx.overflow-hit.drag-from-the-first-line-onto-an-overflowing-line-selects-between',
		// Catches: a drag in an edited text box that stops following the pointer once it is below the box's bottom edge, so
		// the selection ends at the last line inside the frame.
		async fn(page) {
			const s = await typeLines(page);
			const k = firstBelow(s, s.frame.bottom);
			const from = on(s.paras[0]);
			const to = on(s.paras[k], 0.8);
			// The box is being edited (the lines were typed into it): press on its first line and drag down.
			await page.mouse.move(from.x, from.y);
			await page.mouse.down();
			// The press must be taken as a text press before the pointer moves: the caret leaves the end of the text for line 1.
			const first = [...s.paras[0].text].length;
			const placed = await pollUntil(page, readCaret, null, (c) => c && c[0] === BOX && c[1] <= first, { timeout: T, label: 'the press on the first line placing the caret there' }).catch((e) => ({ err: e.message }));
			if (placed.err) return placed.err;
			await page.mouse.move((from.x + to.x) / 2, (from.y + to.y) / 2, { steps: 4 });
			await page.mouse.move(to.x, to.y, { steps: 4 });
			await page.mouse.up();
			const o = await pollUntil(page, readState, null, (x) => x.text && x.text.includes(`Line ${k - 1}`), { timeout: T, label: `the selection reaching line ${k}` }).catch((e) => ({ err: e.message }));
			if (o.err) return o.err;
			if (Math.abs(o.frame.top - s.frame.top) > 1) return `the drag moved the box from ${s.frame.top} to ${o.frame.top}`;
			return '';
		},
	},
	{
		id: 'pptx.overflow-hit.press-in-a-wrapped-paragraph-beyond-a-line-end-selects-text-not-moves-the-box',
		// Catches: a press inside an edited paragraph's box but on no glyph (after a wrapped line's last word, between its lines)
		// being taken as a press on the shape, so dragging from there moved the text box instead of selecting text.
		async fn(page) {
			await typeLines(page, 0); // only the box's own line: the wrapped paragraph then clears the cover below it
			await page.keyboard.press('Control+End');
			await page.keyboard.press('Enter');
			await page.keyboard.type('Go extraordinarily to a tremendously wide interesting word '.repeat(2));
			const wrapped = await pollUntil(
				page,
				() => {
					const sr = document.querySelector('nitro-pptx').shadowRoot;
					const box = sr.querySelector('[data-element-id="ppt/slides/slide2.xml-shape-4"]');
					const ps = [...box.querySelectorAll('.pptxv-para')];
					const p = ps[ps.length - 1];
					const rg = document.createRange();
					rg.selectNodeContents(p);
					const lines = [];
					for (const r of rg.getClientRects()) {
						if (!r.width) continue;
						const same = lines.find((l) => Math.abs(l.top - r.top) < 3);
						if (same) {
							same.left = Math.min(same.left, r.left);
							same.right = Math.max(same.right, r.right);
						} else lines.push({ left: r.left, right: r.right, top: r.top, bottom: r.bottom });
					}
					const pr = p.getBoundingClientRect();
					const f = box.getBoundingClientRect();
					return { count: ps.length, lines, para: { left: pr.left, right: pr.right }, frameTop: f.top, text: p.textContent };
				},
				null,
				(o) => o.count === 2 && o.lines.length >= 3 && o.text.length >= 116,
				{ timeout: T, label: 'the typed paragraph wrapped onto lines' },
			).catch((e) => ({ err: e.message }));
			if (wrapped.err) return wrapped.err;
			// A wrapped line (not the last) that ends well short of the paragraph's edge, because the next word is too long to fit on
			// it: the words differ so much in length that one does in any font.
			const l0 = wrapped.lines.slice(0, -1).find((l) => wrapped.para.right - l.right >= 30);
			if (!l0) return `no wrapped line ends 30 px or more short of the paragraph's edge ${wrapped.para.right}: ${JSON.stringify(wrapped.lines)}`;
			const last = wrapped.lines[wrapped.lines.length - 1];
			// After the first line's last word, inside the paragraph's box: no glyph is there.
			const from = { x: l0.right + 12, y: (l0.top + l0.bottom) / 2 };
			const onSpan = await page.evaluate(([x, y]) => document.querySelector('nitro-pptx').shadowRoot.elementsFromPoint(x, y).some((e) => e.localName === 'span' && e.textContent), [from.x, from.y]);
			if (onSpan) return `the press point ${JSON.stringify(from)} is on a glyph span, not beyond the line end`;
			const to = { x: last.left + 30, y: (last.top + last.bottom) / 2 };
			await page.mouse.move(from.x, from.y);
			await page.mouse.down();
			const first = [...wrapped.text].length;
			const total = 28 + 1 + first; // the typed paragraph is the last: the caret leaves the end of the whole text
			const placed = await pollUntil(page, readCaret, null, (c) => c && c[0] === BOX && c[1] < total, { timeout: T, label: 'the press beyond the line end placing the caret in the text' }).catch((e) => ({ err: e.message }));
			if (placed.err) return placed.err;
			await page.mouse.move((from.x + to.x) / 2, (from.y + to.y) / 2, { steps: 4 });
			await page.mouse.move(to.x, to.y, { steps: 4 });
			await page.mouse.up();
			const o = await pollUntil(page, readState, null, (x) => !!x.text && x.text.length > 3, { timeout: T, label: 'text selected by the drag' }).catch((e) => ({ err: e.message }));
			if (o.err) return o.err;
			if (Math.abs(o.frame.top - wrapped.frameTop) > 1) return `the drag moved the box from ${wrapped.frameTop} to ${o.frame.top}`;
			return '';
		},
	},
	{
		id: 'pptx.overflow-hit.empty-press-then-drag-still-moves-the-box',
		// Catches: a box entered by a press on an empty part of it (no glyph) counting as text being edited, so the next press
		// inside its paragraph box and drag selected text where it must move the shape.
		async fn(page) {
			const TITLE = 'ppt/slides/slide1.xml-shape-0';
			const rect = () => page.evaluate((id) => { const b = document.querySelector('nitro-pptx').shadowRoot.querySelector(`[data-element-id="${id}"]`).getBoundingClientRect(); return { x: b.x, y: b.y, w: b.width, h: b.height }; }, TITLE);
			const r0 = await rect();
			const y = r0.y + r0.h / 2;
			await page.mouse.click(r0.x + r0.w - 14, y); // right of the title's text: selects the box (and edits it)
			const bad = await selectedIs(page, TITLE, 'the title selected by a press on an empty part of it');
			if (bad) return bad;
			// A second press 26 px away (so not a double click), still on no glyph and inside the paragraph box, then a drag.
			await page.mouse.move(r0.x + r0.w - 40, y);
			await page.mouse.down();
			for (let i = 1; i <= 6; i++) await page.mouse.move(r0.x + r0.w - 40 + i * 10, y + i * 6);
			await page.mouse.up();
			const moved = await pollUntil(page, (id) => document.querySelector('nitro-pptx').shadowRoot.querySelector(`[data-element-id="${id}"]`).getBoundingClientRect().x, TITLE, (x) => x > r0.x + 40, { timeout: T, label: 'the title moved by the drag' }).catch((e) => ({ err: e.message }));
			if (moved.err) return moved.err;
			return '';
		},
	},
	{
		id: 'pptx.overflow-hit.beside-the-overflowing-text-still-hits-the-shape-behind',
		// Catches: the hit area growing to the whole strip below the box (or to the box's full width and height), so a click
		// where no text is drawn is taken by the text box instead of the card behind it.
		async fn(page) {
			const s = await typeLines(page);
			const k = firstBelow(s, s.frame.bottom);
			if (!(s.paras[k].top + 8 < s.card.bottom)) return `the first overflowing line starts at ${s.paras[k].top}, not over the card (bottom ${s.card.bottom})`;
			const y = s.paras[k].top + 8; // on the line, still over the card
			await page.mouse.click((s.paras[k].right + s.card.right) / 2, y); // inside the card, right of the painted text
			return selectedIs(page, CARD, 'the card selected by a click beside the overflowing text');
		},
	},
	{
		id: 'pptx.overflow-hit.a-shape-in-front-of-the-overflow-wins',
		// Catches: the text box's overflow being hit through a shape drawn in front of it (z-order ignored), so clicking the
		// rectangle covering the last line put the caret in the text box instead of selecting the rectangle.
		async fn(page) {
			const s = await typeLines(page);
			const last = s.paras[EXTRA];
			const p = on(last, 0.7);
			await page.mouse.click(p.x, p.y);
			const bad = await selectedIs(page, COVER, 'the cover selected by a click on the line it covers');
			if (bad) return bad;
			// The shape is selected, not edited: the blinking caret of the text box behind it is gone.
			return pollUntil(page, () => { const b = document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxpc'); return !b || getComputedStyle(b).display === 'none'; }, null, Boolean, { timeout: T, label: 'the text caret hidden' })
				.then(() => '')
				.catch((e) => `the text caret is still shown after clicking the cover: ${e.message}`);
		},
	},
];

export async function runPptxOverflowHitChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const only = process.env.PPTXOH_ONLY || '';
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((x) => x.id.includes(only))) {
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
					const page = await context.newPage();
					let msg;
					try {
						await trackErrors(page);
						await serveDeck(page);
						await openDemo(page, server.url, 'pptx');
						msg = await c.fn(page, server);
						const errs = await errors(page);
						if (!msg && errs.length) msg = `errors: ${errs.join('; ')}`;
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
					if (msg) msg += ` | diag ${await findDiag(page, 'pptx')}`;
					rows.push({ case: `${c.id}@${name}`, ok: !msg, detail: msg || '' });
					await context.close();
				}
			} finally {
				await browser.close();
			}
		}
	} finally {
		server.close();
	}
	const bad = rows.filter((r) => !r.ok);
	const summary = `pptx overflow hit: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPptxOverflowHitChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
