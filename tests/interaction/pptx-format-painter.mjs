// SPDX-License-Identifier: MIT
/**
 * pptx Format Painter (#589, #1285): Home > Clipboard copies a shape's fill, line and first-run text format and paints it
 * onto the next shape clicked (once on click, until Esc on double-click, any number of targets), Ctrl+Shift+C /
 * Ctrl+Shift+V do the same from the keyboard, a text selection carries the run formatting (highlight and character
 * spacing included) and paints just the word or selection it lands on, and each paint is one undo step. Real mouse and
 * keyboard against the pptx demo deck (Chromium by default). Waits on state only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/pptx-format-painter.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const BUTTON = 'ribbon-command-home.format-painter';

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const open = async (page, base) => {
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(
		() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
		},
		null,
		{ timeout: 60_000, polling: 'raf' },
	);
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
		// Count finished chrome commands, so a test can wait for a keyboard shortcut's command to land.
		window.__done = {};
		const el = document.querySelector('nitro-pptx');
		const act = el.shellAction.bind(el);
		el.shellAction = (op, arg) => {
			const p = act(op, arg);
			if (op === 'cmd') {
				const note = () => { window.__done[arg] = (window.__done[arg] || 0) + 1; };
				p.then(note, note);
			}
			return p;
		};
	});
};

const button = (page) => page.getByTestId(BUTTON).locator('visible=true');

/** Centre of a shape's box on the page, by its position in the deck. */
const shapePoint = (page, index, fx = 0.5, fy = 0.5) =>
	page.evaluate(([i, x, y]) => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const n = sr.querySelector(`[data-element-id$="shape-${i}"]`) || [...sr.querySelectorAll('[data-pptx-element]')][i];
		const r = n.getBoundingClientRect();
		return { x: r.x + r.width * x, y: r.y + r.height * y };
	}, [index, fx, fy]);

/** The centre of a word (its first occurrence) in a shape's drawn text, on the page. */
const wordPoint = (page, index, word) =>
	page.evaluate(([i, w]) => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const n = sr.querySelector(`[data-element-id$="shape-${i}"]`) || [...sr.querySelectorAll('[data-pptx-element]')][i];
		const walk = document.createTreeWalker(n, NodeFilter.SHOW_TEXT);
		for (let t = walk.nextNode(); t; t = walk.nextNode()) {
			const at = t.data.indexOf(w);
			if (at < 0) continue;
			const range = document.createRange();
			range.setStart(t, at);
			range.setEnd(t, at + w.length);
			const r = range.getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
		}
		throw new Error(`no "${w}" in shape ${i}`);
	}, [index, word]);

/** A point on a shape's left border (inside the loader's border band), where an armed brush paints the whole shape. */
const borderPoint = (page, index) =>
	page.evaluate((i) => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const n = sr.querySelector(`[data-element-id$="shape-${i}"]`) || [...sr.querySelectorAll('[data-pptx-element]')][i];
		const r = n.getBoundingClientRect();
		return { x: r.x + 2, y: r.y + r.height / 2 };
	}, index);

const TITLE = 0;
const SUBTITLE = 1;
const RECT = 2;

const selected = (page) => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length);

/** Select a shape. The first click of a session starts the edit session, so click again until the selection shows. */
const select = async (page, index, fx, fy) => {
	for (let attempt = 0; attempt < 6; attempt++) {
		const p = await shapePoint(page, index, fx, fy);
		await page.mouse.click(p.x, p.y);
		const ok = await page
			.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === 1, null, { timeout: 2500, polling: 'raf' })
			.then(() => true, () => false);
		if (ok) {
			// A click on text edits it (PowerPoint); the painter tests start from the shape selected.
			if (await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxEditing())) {
				await page.keyboard.press('Escape');
				await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel[data-mode=select]').length === 1, null, { timeout: 2500, polling: 'raf' });
			}
			return;
		}
	}
	throw new Error(`could not select shape ${index}`);
};

const slideXml = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
};
/** The saved `<p:sp>` of a shape by its name. */
const spOf = (xml, name) => xml.split('<p:sp>').find((sp) => sp.includes(`name="${name}"`)) || '';
const SUB = 'TextBox 2';
const TTL = 'TextBox 1';
const RCT = 'Rectangle 3';
/** Poll the saved file until `pred(xml)` holds; each try waits a frame, not a fixed time. */
const waitSaved = async (page, label, pred) => {
	const end = Date.now() + TIMEOUT;
	let xml = '';
	for (;;) {
		xml = await slideXml(page);
		if (pred(xml)) return xml;
		if (Date.now() > end) throw new Error(`${label}: the saved slide never matched ${JSON.stringify(await page.evaluate(() => ({ errs: window.__errors, done: window.__done, sel: document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length })))}`);
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
	}
};
const runs = (sp) => [...sp.matchAll(/<a:rPr\b[^>]*>(?:[\s\S]*?<\/a:rPr>)?/g)].map((m) => m[0]);
const texts = (sp) => [...sp.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join('');
const isTitleStyle = (sp) => runs(sp).length > 0 && runs(sp).every((r) => /sz="6600"/.test(r) && /b="1"/.test(r) && /srgbClr val="FFFFFF"/.test(r));
const isSubtitleStyle = (sp) => runs(sp).length > 0 && runs(sp).every((r) => /sz="2800"/.test(r) && !/b="1"/.test(r) && /srgbClr val="FFE3D9"/.test(r));
/** The `<a:r>` runs of a shape, whole (properties and text). */
const runsOf = (sp) => [...sp.matchAll(/<a:r>[\s\S]*?<\/a:r>/g)].map((m) => m[0]);
const runText = (r) => (r.match(/<a:t>([^<]*)<\/a:t>/) || [])[1] || '';
const isTitleRun = (r) => /sz="6600"/.test(r) && /b="1"/.test(r) && /srgbClr val="FFFFFF"/.test(r);
const ribbonButton = (page, id) => page.locator(`.ox .rbn [data-testid="ribbon-command-${id}"]`);

const brushOn = (page, on) =>
	step(`brush ${on ? 'armed' : 'off'}`, page.waitForFunction(
		(want) => document.querySelector('[data-testid="ribbon-command-home.format-painter"]')?.getAttribute('aria-pressed') === want,
		String(on),
		{ timeout: TIMEOUT, polling: 'raf' },
	));
const brushMode = (page) =>
	page.evaluate(() => {
		const el = document.querySelector('nitro-pptx');
		const cell = el.shadowRoot.querySelector('[data-pptx-element]');
		return { mode: el.getAttribute('data-painter'), cursor: cell ? getComputedStyle(cell).cursor : '' };
	});
const waitMessage = (page, source) =>
	step(`message ${source}`, page.waitForFunction(
		(s) => {
			const m = document.querySelector('[data-testid="painter-message"]');
			return !!m && !m.hidden && new RegExp(s, 'i').test(m.textContent);
		},
		source,
		{ timeout: TIMEOUT, polling: 'raf' },
	).catch(async (e) => {
		throw new Error(e.message.split('\n')[0] + ' ' + JSON.stringify(await page.evaluate(() => ({ errs: window.__errors, done: window.__done, m: document.querySelector('[data-testid="painter-message"]')?.outerHTML }))));
	}));
const waitCommand = (page, id, n = 1) =>
	step(`${id} finished`, page.waitForFunction(([c, k]) => (window.__done[c] || 0) >= k, [id, n], { timeout: TIMEOUT, polling: 'raf' }));
const waitFocus = (page) =>
	step('focus in the document', page.waitForFunction(() => {
		const el = document.querySelector('nitro-pptx');
		const a = document.activeElement;
		return !!a && (a === el || el.contains(a) || (el._v && el._v.contains(a)));
	}, null, { timeout: TIMEOUT, polling: 'raf' }));

const CHECKS = [
	{
		id: 'pptx.paint-once-copies-text-format-and-is-one-undo-step',
		// Catches: the first run's font, size, weight and colour not reaching every run of the target, the target's own
		// text changing, the brush staying armed after one paint (or no brush cursor / aria-pressed), and a paint that
		// needs more than one Undo.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await button(page).click();
			await brushOn(page, true);
			const armed = await brushMode(page);
			if (armed.mode !== 'once') return `armed mode is ${armed.mode}, want once`;
			if (!armed.cursor.includes('url(')) return `armed cursor is ${armed.cursor}, want the brush image`;
			const p = await borderPoint(page, SUBTITLE);
			await page.mouse.click(p.x, p.y);
			await brushOn(page, false);
			const xml = await waitSaved(page, 'subtitle takes the title text format', (x) => isTitleStyle(spOf(x, SUB)));
			if (texts(spOf(xml, SUB)) !== 'Open Office files in the browser') return `the subtitle text changed: ${texts(spOf(xml, SUB))}`;
			if (!isTitleStyle(spOf(xml, TTL))) return 'the source title changed';
			// The brush is spent: another click paints nothing more.
			if ((await brushMode(page)).mode !== null) return 'the brush mode attribute stayed after one paint';
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'one Undo restores the subtitle', (x) => isSubtitleStyle(spOf(x, SUB)));
			if (!isTitleStyle(spOf(await slideXml(page), TTL))) return 'Undo changed the title too';
			return null;
		},
	},
	{
		id: 'pptx.shape-fill-and-line-paint-onto-another-shape',
		// Catches: a shape's fill (or "no line") not carried to the target, the target's text format changing when the
		// source has no text, and the paint not being one undo step.
		fn: async (page) => {
			await select(page, RECT, 0.5, 0.5);
			await button(page).click();
			await brushOn(page, true);
			const p = await borderPoint(page, SUBTITLE);
			await page.mouse.click(p.x, p.y);
			await brushOn(page, false);
			const xml = await waitSaved(page, 'subtitle gets the rectangle fill', (x) => /<a:solidFill><a:srgbClr val="FFFFFF"\/><\/a:solidFill>/.test(spOf(x, SUB).split('<p:txBody>')[0]));
			if (!isSubtitleStyle(spOf(xml, SUB))) return 'a text-less source changed the target text format';
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'one Undo takes the fill back', (x) => /<a:noFill\/>/.test(spOf(x, SUB).split('<p:txBody>')[0]));
			return null;
		},
	},
	{
		id: 'pptx.double-click-is-sticky-until-escape',
		// Catches: a double-click that paints once and stops, Esc leaving the brush armed or the focus on the ribbon, and
		// a click painting after Esc.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await button(page).dblclick();
			await step('sticky', page.waitForFunction(() => document.querySelector('nitro-pptx').getAttribute('data-painter') === 'sticky', null, { timeout: TIMEOUT, polling: 'raf' }));
			let p = await borderPoint(page, SUBTITLE);
			await page.mouse.click(p.x, p.y);
			await waitSaved(page, 'first sticky paint', (x) => isTitleStyle(spOf(x, SUB)));
			// The second paint of the sticky brush: back to the rectangle's neighbour is not needed, repaint the subtitle
			// after it was restyled by hand.
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'undo of the first sticky paint', (x) => isSubtitleStyle(spOf(x, SUB)));
			if ((await brushMode(page)).mode !== 'sticky') return 'the sticky brush turned off after Undo';
			p = await borderPoint(page, SUBTITLE);
			await page.mouse.click(p.x, p.y);
			await waitSaved(page, 'second sticky paint', (x) => isTitleStyle(spOf(x, SUB)));
			if ((await brushMode(page)).mode !== 'sticky') return 'the sticky brush turned off after two paints';
			await page.keyboard.press('Escape');
			await brushOn(page, false);
			await waitFocus(page);
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'undo of the second paint', (x) => isSubtitleStyle(spOf(x, SUB)));
			p = await shapePoint(page, SUBTITLE, 0.5, 0.5);
			await page.mouse.click(p.x, p.y);
			await step('selection after Esc', page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === 1, null, { timeout: TIMEOUT, polling: 'raf' }));
			if (!isSubtitleStyle(spOf(await slideXml(page), SUB))) return 'a click painted after Esc';
			return null;
		},
	},
	{
		id: 'pptx.ctrl-shift-c-v-and-a-refusal-with-nothing-copied',
		// Catches: Ctrl+Shift+C / Ctrl+Shift+V not wired (or arming the brush), a paste with nothing copied failing
		// silently (no message, no coded error event) or taking the viewer down, and the paste going to the wrong shape.
		fn: async (page) => {
			await select(page, SUBTITLE, 0.5, 0.5);
			await page.keyboard.press('Control+Shift+V');
			await waitCommand(page, 'home.format-paste');
			await waitMessage(page, 'copy formatting first');
			if (!(await page.evaluate(() => window.__errors)).some((e) => e.code === 'painter_nothing_copied')) return 'no painter_nothing_copied error event';
			await select(page, TITLE, 0.5, 0.5);
			await page.keyboard.press('Control+Shift+C');
			await waitCommand(page, 'home.format-copy');
			if ((await brushMode(page)).mode !== null) return 'Ctrl+Shift+C armed the brush';
			await select(page, SUBTITLE, 0.5, 0.5);
			await page.keyboard.press('Control+Shift+V');
			await waitSaved(page, 'Ctrl+Shift+V paints the selected shape', (x) => isTitleStyle(spOf(x, SUB)));
			if (!isTitleStyle(spOf(await slideXml(page), TTL))) return 'the source changed';
			return null;
		},
	},
	{
		id: 'pptx.text-selection-carries-run-formatting-only',
		// Catches: a text selection painting the shape's fill and line too, the run format not reaching the target text,
		// and the brush needing the shape selected instead of the caret in its text.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			let p = await shapePoint(page, TITLE, 0.1, 0.5);
			await page.mouse.dblclick(p.x, p.y);
			await step('text caret in the title', page.waitForFunction(() => !!document.querySelector('nitro-pptx')._nxPptxEditing && document.querySelector('nitro-pptx')._nxPptxEditing(), null, { timeout: TIMEOUT, polling: 'raf' }));
			await button(page).click();
			await brushOn(page, true);
			p = await borderPoint(page, SUBTITLE);
			await page.mouse.click(p.x, p.y);
			await brushOn(page, false);
			const xml = await waitSaved(page, 'subtitle takes the title run format', (x) => isTitleStyle(spOf(x, SUB)));
			if (!/<a:noFill\/>/.test(spOf(xml, SUB).split('<p:txBody>')[0])) return 'a text selection changed the target fill';
			return null;
		},
	},
	{
		id: 'pptx.painting-a-word-paints-only-that-word-and-a-select-all-paints-the-text',
		// Catches: a word or partial selection restyling the whole target text (or being refused as it was before #1285),
		// the painted word taking another run's format, the language tag of the word being lost, and a select-all
		// target no longer being painted.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await page.keyboard.press('Control+Shift+C');
			await waitCommand(page, 'home.format-copy');
			const p = await shapePoint(page, SUBTITLE, 0.1, 0.5);
			await page.mouse.dblclick(p.x, p.y);
			await step('text caret in the subtitle', page.waitForFunction(() => !!document.querySelector('nitro-pptx')._nxPptxEditing && document.querySelector('nitro-pptx')._nxPptxEditing(), null, { timeout: TIMEOUT, polling: 'raf' }));
			await page.keyboard.press('Control+Shift+V');
			await waitCommand(page, 'home.format-paste');
			const xml = await waitSaved(page, 'the word is painted', (x) => runsOf(spOf(x, SUB)).some((r) => isTitleRun(r) && runText(r) !== texts(spOf(x, SUB))));
			const sp = spOf(xml, SUB);
			if (texts(sp) !== 'Open Office files in the browser') return `painting a word changed the text: ${texts(sp)}`;
			const painted = runsOf(sp).filter(isTitleRun);
			if (painted.length !== 1) return `${painted.length} runs took the format, want the one word`;
			if (runsOf(sp).filter((r) => !isTitleRun(r)).some((r) => !/sz="2800"/.test(r))) return 'a run outside the word changed';
			if ((await page.evaluate(() => window.__errors)).length) return 'painting a word raised an error';
			// The whole text selected: painted.
			await page.keyboard.press('Home');
			await page.keyboard.press('Shift+End');
			await page.keyboard.press('Control+Shift+V');
			await waitSaved(page, 'a whole-text selection is painted', (x) => isTitleStyle(spOf(x, SUB)));
			return null;
		},
	},
	{
		id: 'pptx.brush-click-on-a-word-paints-that-word-only-and-undoes-in-one-step',
		// Catches: an armed brush click inside text painting the whole shape (the pre-#1285 routing) instead of the word
		// under the pointer, the word's neighbours or the target's shape properties changing, the brush staying armed
		// after a single paint, and the paint needing more than one Undo.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await button(page).click();
			await brushOn(page, true);
			const before = spOf(await slideXml(page), SUB).split('<p:txBody>')[0];
			const p = await wordPoint(page, SUBTITLE, 'Office');
			await page.mouse.click(p.x, p.y);
			await brushOn(page, false);
			const xml = await waitSaved(page, 'the clicked word is painted', (x) => runsOf(spOf(x, SUB)).some((r) => isTitleRun(r) && runText(r) !== texts(spOf(x, SUB))));
			const sp = spOf(xml, SUB);
			if (texts(sp) !== 'Open Office files in the browser') return `the paint changed the text: ${texts(sp)}`;
			const painted = runsOf(sp).filter(isTitleRun);
			if (painted.length !== 1 || runText(painted[0]).trim() !== 'Office') return `${painted.length} runs took the format, want the one word (${painted.map(runText).join('|')})`;
			if (runsOf(sp).filter((r) => !isTitleRun(r)).some((r) => !/sz="2800"/.test(r))) return 'a run outside the word changed';
			if (sp.split('<p:txBody>')[0] !== before) return 'a word paint changed the shape properties';
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'one Undo takes the word back', (x) => isSubtitleStyle(spOf(x, SUB)));
			return null;
		},
	},
	{
		id: 'pptx.brush-drag-over-part-of-a-paragraph-paints-exactly-the-dragged-text',
		// Catches: a drag with the armed brush painting the whole shape or only the word where it ended, painting
		// characters outside the dragged range, and the text changing.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await button(page).click();
			await brushOn(page, true);
			const a = await wordPoint(page, SUBTITLE, 'Open');
			const b = await wordPoint(page, SUBTITLE, 'files');
			await page.mouse.move(a.x, a.y);
			await page.mouse.down();
			await page.mouse.move((a.x + b.x) / 2, b.y, { steps: 4 });
			await page.mouse.move(b.x, b.y, { steps: 4 });
			await page.mouse.up();
			await brushOn(page, false);
			const xml = await waitSaved(page, 'the dragged text is painted', (x) => runsOf(spOf(x, SUB)).some(isTitleRun));
			const sp = spOf(xml, SUB);
			if (texts(sp) !== 'Open Office files in the browser') return `the paint changed the text: ${texts(sp)}`;
			const painted = runsOf(sp).filter(isTitleRun).map(runText).join('');
			const full = texts(sp);
			if (!painted || painted.length >= full.length) return `painted "${painted}" of "${full}", want part of it`;
			if (!/\s/.test(painted.trim())) return `painted "${painted}": a drag across several words paints only one`;
			if (runsOf(sp).filter((r) => !isTitleRun(r)).some((r) => !/sz="2800"/.test(r))) return 'a run outside the dragged range changed';
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'one Undo takes the range back', (x) => isSubtitleStyle(spOf(x, SUB)));
			return null;
		},
	},
	{
		id: 'pptx.locked-brush-paints-a-word-then-another-word-until-escape',
		// Catches: the locked brush stopping after a word paint (it ends only on Esc), a second word paint going to the
		// first word, and Esc leaving the brush armed.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await button(page).dblclick();
			await step('sticky', page.waitForFunction(() => document.querySelector('nitro-pptx').getAttribute('data-painter') === 'sticky', null, { timeout: TIMEOUT, polling: 'raf' }));
			let p = await wordPoint(page, SUBTITLE, 'Open');
			await page.mouse.click(p.x, p.y);
			await waitSaved(page, 'the first word is painted', (x) => runsOf(spOf(x, SUB)).filter(isTitleRun).length === 1);
			await waitCommand(page, 'home.format-paste', 1);
			p = await wordPoint(page, SUBTITLE, 'files');
			await page.mouse.click(p.x, p.y);
			const xml = await waitSaved(page, 'the second word is painted', (x) => runsOf(spOf(x, SUB)).filter(isTitleRun).length === 2);
			if (!runsOf(spOf(xml, SUB)).some((r) => isTitleRun(r) && runText(r) === 'files')) return 'the second paint did not reach the clicked word';
			if (texts(spOf(xml, SUB)) !== 'Open Office files in the browser') return 'the paints changed the text';
			if ((await brushMode(page)).mode !== 'sticky') return 'the locked brush turned off after two word paints';
			await page.keyboard.press('Escape');
			await brushOn(page, false);
			return null;
		},
	},
	{
		id: 'pptx.highlight-and-spacing-copy-onto-a-word-in-the-saved-file-and-undo',
		// Catches: the source word's Text Highlight Color or Character Spacing (#1294) not reaching the painted word (the
		// documented gap), reaching its neighbours, the source losing them, Ctrl+Shift+C reading another run, and the
		// paint needing more than one Undo.
		fn: async (page) => {
			let p = await shapePoint(page, TITLE, 0.1, 0.5);
			await page.mouse.dblclick(p.x, p.y);
			await step('text selected in the title', page.waitForFunction(() => !!document.querySelector('nitro-pptx')._nxPptxEditing && document.querySelector('nitro-pptx')._nxPptxEditing(), null, { timeout: TIMEOUT, polling: 'raf' }));
			await ribbonButton(page, 'home.highlight').click();
			await ribbonButton(page, 'char-spacing').click();
			await page.getByRole('menuitem', { name: 'Loose', exact: true }).or(page.getByRole('menuitemradio', { name: 'Loose', exact: true })).click();
			const loose = (r) => /<a:highlight><a:srgbClr val="FFFF00"\/><\/a:highlight>/.test(r) && /\bspc="300"/.test(r);
			await waitSaved(page, 'the title word is highlighted and loose', (x) => runsOf(spOf(x, TTL)).some(loose));
			await page.keyboard.press('Control+Shift+C');
			await waitCommand(page, 'home.format-copy');
			await page.keyboard.press('Escape');
			await step('the title selected, not edited', page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel[data-mode=select]').length === 1, null, { timeout: TIMEOUT, polling: 'raf' }));
			p = await shapePoint(page, SUBTITLE, 0.1, 0.5);
			await page.mouse.dblclick(p.x, p.y);
			await step('text selected in the subtitle', page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel[data-mode=edit]').length === 1, null, { timeout: TIMEOUT, polling: 'raf' }));
			await page.keyboard.press('Control+Shift+V');
			await waitCommand(page, 'home.format-paste');
			const xml = await waitSaved(page, 'the subtitle word takes highlight and spacing', (x) => runsOf(spOf(x, SUB)).some(loose));
			const sp = spOf(xml, SUB);
			if (texts(sp) !== 'Open Office files in the browser') return `painting a word changed the text: ${texts(sp)}`;
			if (runsOf(sp).filter(loose).length !== 1) return 'highlight and spacing reached more than the one word';
			if (runsOf(sp).filter((r) => !loose(r)).some((r) => /<a:highlight|\bspc=/.test(r))) return 'a neighbour of the word took only half of the format';
			if (!runsOf(spOf(xml, TTL)).some(loose)) return 'the source word lost its highlight or spacing';
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'one Undo takes the subtitle word back', (x) => !/<a:highlight/.test(spOf(x, SUB)) && !/\bspc=/.test(spOf(x, SUB)));
			if (!runsOf(spOf(await slideXml(page), TTL)).some(loose)) return 'Undo changed the title too';
			return null;
		},
	},
	{
		id: 'pptx.double-click-lock-paints-two-targets-until-escape-one-undo-each',
		// Catches: the locked brush stopping after the first target (or after a second target of another kind), the second
		// target taking the first one's text format instead of the source's fill, Esc leaving it armed, and either paint
		// needing more than one Undo.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await button(page).dblclick();
			await step('sticky', page.waitForFunction(() => document.querySelector('nitro-pptx').getAttribute('data-painter') === 'sticky', null, { timeout: TIMEOUT, polling: 'raf' }));
			let p = await borderPoint(page, SUBTITLE);
			await page.mouse.click(p.x, p.y);
			await waitSaved(page, 'first target painted', (x) => isTitleStyle(spOf(x, SUB)));
			p = await shapePoint(page, RECT, 0.5, 0.5);
			await page.mouse.click(p.x, p.y);
			await waitSaved(page, 'second target painted', (x) => /<a:noFill\/>/.test(spOf(x, RCT).split('<p:txBody>')[0]));
			if ((await brushMode(page)).mode !== 'sticky') return 'the locked brush turned off after two targets';
			await page.keyboard.press('Escape');
			await brushOn(page, false);
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'one Undo takes the rectangle back', (x) => /<a:solidFill><a:srgbClr val="FFFFFF"\/><\/a:solidFill>/.test(spOf(x, RCT).split('<p:txBody>')[0]));
			if (!isTitleStyle(spOf(await slideXml(page), SUB))) return 'the first Undo also took the subtitle back';
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'the second Undo takes the subtitle back', (x) => isSubtitleStyle(spOf(x, SUB)));
			return null;
		},
	},
	{
		id: 'pptx.two-quick-paints-are-not-a-double-click',
		// Catches: a second paint click within the double-click interval being read as a word select, which paints a
		// partial text selection, is refused and turns the sticky brush off.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await button(page).dblclick();
			await step('sticky', page.waitForFunction(() => document.querySelector('nitro-pptx').getAttribute('data-painter') === 'sticky', null, { timeout: TIMEOUT, polling: 'raf' }));
			const p = await borderPoint(page, SUBTITLE);
			await page.mouse.click(p.x, p.y);
			await page.mouse.click(p.x, p.y);
			await waitSaved(page, 'the subtitle takes the title text format', (x) => isTitleStyle(spOf(x, SUB)));
			if ((await brushMode(page)).mode !== 'sticky') return 'the sticky brush turned off after two quick paints';
			if ((await page.evaluate(() => window.__errors)).length) return 'two quick paints raised an error';
			return null;
		},
	},
];

export async function runPptxFormatPainterChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
					const page = await context.newPage();
					let msg;
					try {
						await open(page, server.url);
						msg = await c.fn(page, server);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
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
	const summary = `pptx format painter: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPptxFormatPainterChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
