// SPDX-License-Identifier: MIT
/**
 * pptx Text Highlight Color, Character Spacing, Change Case and Clear All Formatting (#1285), and the table Insert > Table
 * selection (#1287), on slide 2 of the demo deck (three card text boxes side by side; the first reads "Files never leave the
 * device"). Real mouse and keyboard in the built pptx-full demo (Chromium). Waits on state only: nothing here sleeps for a
 * fixed time.
 * Run: node tests/interaction/pptx-text-formats.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a highlight that is saved but not painted behind the run (or painted for the wrong run); Loose spacing that is
 * saved but does not widen the painted run; Change Case that drops a run's format, shifts text across runs or adds the caps
 * attribute instead of rewriting characters; Clear All Formatting that leaves a direct format or drops `lang`; a command on
 * several selected shapes that reaches one of them or takes more than one undo step; a save and reopen that loses either
 * format; and a table that is inserted but not selected, with no Table Layout tab until the file is saved and reopened.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const SLIDE = 'ppt/slides/slide2.xml';
const BODIES = ['TextBox 5', 'TextBox 9', 'TextBox 13'];
const BODY_INDEX = [4, 8, 12];
const TEXT = 'Files never leave the device';
const BTN = (cmd) => `.ox .rbn [data-testid="ribbon-command-${cmd}"]`;
const ARROW = (cmd) => BTN(`${cmd}-options`);

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const saveBytes = async (page) => Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
const slideXml = async (page) => zipEntries(await saveBytes(page))[SLIDE]().toString('utf8');
const spOf = (xml, name) => {
	const sp = xml.split('<p:sp>').find((s) => s.includes(`name="${name}"`)) || '';
	return sp.slice(0, sp.indexOf('</p:sp>'));
};
const textOf = (sp) => [...sp.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join('');
const frame = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

/** Poll the saved file until `pred(xml)` holds; each try waits two frames, not a fixed time. */
const waitSaved = async (page, label, pred) => {
	const end = Date.now() + TIMEOUT;
	for (;;) {
		const xml = await slideXml(page);
		if (pred(xml)) return xml;
		if (Date.now() > end) throw new Error(`${label}: the saved slide never matched; first box ${spOf(xml, BODIES[0]).slice(-700)}`);
		await frame(page);
	}
};
/** Poll `read()` (run in the page) until `want` accepts it. */
const waitRead = async (page, label, read, arg, want) => {
	const end = Date.now() + TIMEOUT;
	for (;;) {
		const value = await page.evaluate(read, arg);
		if (want(value)) return value;
		if (Date.now() > end) throw new Error(`${label}: never held; last ${JSON.stringify(value)}`);
		await frame(page);
	}
};
const waitUi = (page, label, fn, arg) =>
	page.waitForFunction(fn, arg, { timeout: TIMEOUT, polling: 'raf' }).catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

async function open(page) {
	await page.addInitScript(() => {
		window.__errors = [];
	});
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await waitUi(page, 'viewer ready', () => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	});
	await page.evaluate(() => document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__errors.push(e.detail && e.detail.message)));
	await goSlide2(page);
	await waitUi(page, 'ribbon built', (s) => !!document.querySelector(s), BTN('home.bold'));
}
async function goSlide2(page) {
	await page.locator('.ox .pl > button').nth(1).click();
	await waitUi(page, 'slide 2 painted', () => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-element-id$="slide2.xml-shape-12"]'));
}

/** The centre of `word` in the first card's painted text. */
const wordPoint = (page, word) =>
	page.evaluate((w) => {
		const root = document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-text')[2];
		const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
		for (let n = walker.nextNode(); n; n = walker.nextNode()) {
			const i = n.data.indexOf(w);
			if (i < 0) continue;
			const r = document.createRange();
			r.setStart(n, i);
			r.setEnd(n, i + w.length);
			const b = r.getBoundingClientRect();
			return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
		}
		return null;
	}, word);
/** A click on a word of the first card puts the caret in it (the text is edited). */
async function caretIn(page, word) {
	const p = await wordPoint(page, word);
	if (!p) throw new Error(`the word "${word}" is not painted`);
	await page.mouse.click(p.x, p.y);
	await waitUi(page, `mode 'edit' after the click in "${word}"`, () => document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel')?.dataset.mode === 'edit');
	await waitUi(page, 'text commands enabled', (s) => !document.querySelector(s).disabled, BTN('home.bold'));
}
/** What the painter drew for the span that holds `word`. */
const PAINTED = (w) => {
	const root = document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-text')[2];
	for (const s of root.querySelectorAll('span')) {
		if (s.children.length === 0 && s.textContent.trim() === w) {
			const cs = getComputedStyle(s);
			return { bg: cs.backgroundColor, letterSpacing: cs.letterSpacing, width: s.getBoundingClientRect().width };
		}
	}
	return null;
};
const paintedWord = (page, word) => page.evaluate(PAINTED, word);
/** Open a ribbon menu and pick an item (a menu of value items, such as Character Spacing, marks them as radio items). */
const pick = async (page, menu, name) => {
	await page.locator(BTN(menu)).click();
	await page.getByRole('menuitem', { name, exact: true }).or(page.getByRole('menuitemradio', { name, exact: true })).click();
};
const chrome = (page, attr) => page.evaluate((a) => document.querySelector('nitro-pptx')._ch?.querySelector(`[${a}]`)?.getAttribute(a), attr);
const undo = (page) => page.keyboard.press('Control+z');

/** Select card bodies by a click on the top edge band, Shift-click for the rest; leave them selected, not edited. */
async function selectBodies(page, which) {
	const edge = (i) =>
		page.evaluate((n) => {
			const r = document.querySelector('nitro-pptx').shadowRoot.querySelector(`[data-element-id$="slide2.xml-shape-${n}"]`).getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y + 3 };
		}, BODY_INDEX[i]);
	const count = (k) => waitUi(page, `${k} selected`, (n) => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === n, k);
	const first = await edge(which[0]);
	await page.mouse.click(first.x, first.y);
	await count(1);
	await page.keyboard.down('Shift');
	for (const i of which.slice(1)) {
		const p = await edge(i);
		await page.mouse.click(p.x, p.y);
	}
	await page.keyboard.up('Shift');
	await count(which.length);
	if (await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxEditing())) {
		await page.keyboard.press('Escape');
		await waitUi(page, 'the shape selected, not edited', () => !document.querySelector('nitro-pptx')._nxPptxEditing());
		await count(which.length);
	}
	await waitUi(page, 'shape commands enabled', (s) => !document.querySelector(s).disabled, BTN('home.bold'));
}

const cases = [
	{
		id: 'highlight-a-word-paints-behind-it-and-no-highlight-removes-it',
		fn: async (page) => {
			await caretIn(page, 'never');
			await page.locator(BTN('home.highlight')).click();
			const xml = await waitSaved(page, 'highlight saved', (x) => /<a:highlight><a:srgbClr val="FFFF00"\/><\/a:highlight>/.test(spOf(x, BODIES[0])));
			const sp = spOf(xml, BODIES[0]);
			check(textOf(sp) === TEXT, `highlighting changed the text: ${textOf(sp)}`);
			check((sp.match(/<a:highlight>/g) || []).length === 1, 'the highlight reached more than the one word');
			// Catches: a highlight saved but never painted, or painted over the whole line.
			const word = await waitRead(page, 'the word painted on yellow', PAINTED, 'never', (v) => v && v.bg === 'rgb(255, 255, 0)');
			check(word.bg === 'rgb(255, 255, 0)', `the word is painted ${word.bg}`);
			const other = await paintedWord(page, 'Files');
			check(!other || other.bg === 'rgba(0, 0, 0, 0)', `the neighbour word is painted ${other && other.bg}`);
			await page.locator(ARROW('home.highlight')).click();
			await page.getByRole('menuitem', { name: 'No Highlight', exact: true }).click();
			await waitSaved(page, 'No Highlight', (x) => !/<a:highlight/.test(spOf(x, BODIES[0])));
			await waitRead(page, 'the background gone', PAINTED, 'never', (v) => v && v.bg === 'rgba(0, 0, 0, 0)');
			await undo(page);
			await waitSaved(page, 'one undo of No Highlight', (x) => /<a:highlight>/.test(spOf(x, BODIES[0])));
			check((await page.evaluate(() => window.__errors.length)) === 0, 'a command raised an error');
		},
	},
	{
		id: 'loose-spacing-widens-the-painted-run-and-is-one-undo-step',
		fn: async (page) => {
			await caretIn(page, 'never');
			const before = await paintedWord(page, 'never');
			await pick(page, 'char-spacing', 'Loose');
			await waitSaved(page, 'spc saved', (x) => /<a:rPr[^>]*\bspc="300"/.test(spOf(x, BODIES[0])));
			// Catches: `spc` written but not honoured by the painter.
			const after = await waitRead(page, 'the run widened', PAINTED, 'never', (v) => v && v.width > before.width + 2);
			check(after.width > before.width, `the run is ${after.width}px, was ${before.width}px`);
			check(await waitRead(page, 'the ribbon shows Loose', (a) => document.querySelector('nitro-pptx')._ch?.querySelector(`[${a}]`)?.getAttribute(a), 'data-pcharspacing', (v) => v === '3').then(() => true, () => false), `the ribbon shows spacing ${await chrome(page, 'data-pcharspacing')} at the caret`);
			await pick(page, 'char-spacing', 'Very Tight');
			await waitSaved(page, 'Very Tight', (x) => /<a:rPr[^>]*\bspc="-300"/.test(spOf(x, BODIES[0])));
			await undo(page);
			await waitSaved(page, 'one undo of Very Tight', (x) => /<a:rPr[^>]*\bspc="300"/.test(spOf(x, BODIES[0])));
			// More Spacing...: a dialog with a value in points.
			await page.locator(BTN('char-spacing')).click();
			await page.getByRole('menuitem', { name: 'More Spacing…', exact: true }).click();
			await page.locator('[data-testid="spacing-value"]').fill('1.5');
			await page.locator('[data-testid="spacing-ok"]').click();
			await waitSaved(page, 'More Spacing 1.5 pt', (x) => /<a:rPr[^>]*\bspc="150"/.test(spOf(x, BODIES[0])));
			check((await page.evaluate(() => window.__errors.length)) === 0, 'a command raised an error');
		},
	},
	{
		id: 'change-case-rewrites-characters-keeps-runs-and-formats',
		fn: async (page) => {
			// Bold the word "never" so the line is three runs, then take every mode over the whole text.
			await caretIn(page, 'never');
			await page.keyboard.press('Control+b');
			await waitSaved(page, 'bold on one word', (x) => /<a:rPr[^>]*\bb="1"[^>]*>/.test(spOf(x, BODIES[0])));
			const runs = (x) => (spOf(x, BODIES[0]).match(/<a:r>/g) || []).length;
			const runCount = runs(await slideXml(page));
			await page.keyboard.press('Control+a');
			const modes = [
				['UPPERCASE', 'FILES NEVER LEAVE THE DEVICE'],
				['lowercase', 'files never leave the device'],
				['Sentence case.', 'Files never leave the device'],
				['Capitalize Each Word', 'Files Never Leave The Device'],
				['tOGGLE cASE', 'fILES nEVER lEAVE tHE dEVICE'],
			];
			for (const [name, want] of modes) {
				await pick(page, 'change-case', name);
				const xml = await waitSaved(page, `${name}`, (x) => textOf(spOf(x, BODIES[0])) === want);
				const sp = spOf(xml, BODIES[0]);
				// Catches: a run's format lost or the runs merged by the rewrite, or the caps attribute used instead.
				check(runs(xml) === runCount, `${name}: ${runs(xml)} runs, was ${runCount}`);
				check(/<a:rPr[^>]*\bb="1"/.test(sp), `${name}: the bold run lost its bold`);
				check(!/\bcap=/.test(sp), `${name}: the caps attribute was written instead of the characters`);
			}
			check((await page.evaluate(() => window.__errors.length)) === 0, 'a command raised an error');
		},
	},
	{
		id: 'clear-all-formatting-keeps-lang-and-drops-the-direct-formats',
		fn: async (page) => {
			const original = spOf(await slideXml(page), BODIES[0]);
			const hadLang = /<a:rPr[^>]*\blang="/.test(original);
			await caretIn(page, 'never');
			await page.keyboard.press('Control+b');
			await page.locator(BTN('home.highlight')).click();
			await pick(page, 'char-spacing', 'Loose');
			await waitSaved(page, 'three formats on the word', (x) => {
				const sp = spOf(x, BODIES[0]);
				return /\bb="1"/.test(sp) && /<a:highlight>/.test(sp) && /\bspc="300"/.test(sp);
			});
			await page.locator(BTN('home.clear-format')).click();
			const xml = await waitSaved(page, 'Clear All Formatting', (x) => {
				const sp = spOf(x, BODIES[0]);
				return !/\bb="1"/.test(sp) && !/<a:highlight/.test(sp) && !/\bspc=/.test(sp);
			});
			const sp = spOf(xml, BODIES[0]);
			// Catches: Clear All Formatting dropping the language tag with the formats.
			check(!hadLang || /<a:rPr[^>]*\blang="/.test(sp), 'Clear All Formatting dropped lang');
			check(textOf(sp) === TEXT, `Clear All Formatting changed the text: ${textOf(sp)}`);
			await undo(page);
			await waitSaved(page, 'one undo of Clear All Formatting', (x) => {
				const s = spOf(x, BODIES[0]);
				return /\bb="1"/.test(s) && /<a:highlight>/.test(s) && /\bspc="300"/.test(s);
			});
		},
	},
	{
		id: 'shapes-selected-take-the-format-on-all-text-in-one-undo-step',
		fn: async (page) => {
			const before = await slideXml(page);
			await selectBodies(page, [0, 1, 2]);
			const all = (xml, pred) => BODIES.every((n) => pred(spOf(xml, n)));
			await page.locator(BTN('home.highlight')).click();
			await waitSaved(page, 'highlight on all three', (x) => all(x, (sp) => /<a:highlight>/.test(sp)));
			await pick(page, 'change-case', 'UPPERCASE');
			await waitSaved(page, 'UPPERCASE on all three', (x) => all(x, (sp) => textOf(sp) === textOf(sp).toUpperCase() && /[A-Z]/.test(textOf(sp))));
			await undo(page);
			// Catches: one undo step per shape, or a shape the command skipped.
			await waitSaved(page, 'one undo of UPPERCASE', (x) => all(x, (sp) => textOf(sp) !== textOf(sp).toUpperCase()) && all(x, (sp) => /<a:highlight>/.test(sp)));
			await undo(page);
			await waitSaved(page, 'one undo of the highlight', (x) => all(x, (sp) => !/<a:highlight/.test(sp)));
			const now = await slideXml(page);
			check(BODIES.every((n) => textOf(spOf(now, n)) === textOf(spOf(before, n))), 'the undo steps did not restore the text of all three shapes');
			check((await page.evaluate(() => window.__errors.length)) === 0, 'a command raised an error');
		},
	},
	{
		id: 'highlight-and-spacing-survive-save-and-reopen',
		fn: async (page) => {
			await caretIn(page, 'never');
			await page.locator(BTN('home.highlight')).click();
			await pick(page, 'char-spacing', 'Loose');
			await waitSaved(page, 'both saved', (x) => /<a:highlight>/.test(spOf(x, BODIES[0])) && /\bspc="300"/.test(spOf(x, BODIES[0])));
			const bytes = await saveBytes(page);
			await page.evaluate(async (b64) => {
				const bin = atob(b64);
				const u8 = new Uint8Array(bin.length);
				for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
				await document.querySelector('nitro-pptx').loadBuffer(u8.buffer, 'reopened.pptx');
			}, bytes.toString('base64'));
			await goSlide2(page);
			const word = await waitRead(page, 'the reopened word painted', PAINTED, 'never', (v) => v && v.bg === 'rgb(255, 255, 0)');
			const plain = await paintedWord(page, 'Files');
			check(word.letterSpacing !== plain.letterSpacing, `the reopened word kept no spacing (${word.letterSpacing} as for the rest)`);
			const sp = spOf(await slideXml(page), BODIES[0]);
			check(/\bspc="300"/.test(sp) && /<a:highlight>/.test(sp), 'the reopened file lost a format');
		},
	},
	{
		id: 'insert-table-selects-it-and-opens-table-layout-at-once',
		fn: async (page) => {
			const tabs = () => page.evaluate(() => [...document.querySelectorAll('.ox [role=tab][data-t]')].map((t) => t.dataset.t));
			// Negative control: no table is selected, so no Table Layout tab.
			check(!(await tabs()).includes('Table Layout'), 'a Table Layout tab is there before any table exists');
			await page.getByRole('tab', { name: 'Insert', exact: true }).click();
			await page.getByRole('button', { name: 'Insert a table' }).click();
			await page.locator('[data-testid="table-picker-cell-3x3"]').click();
			// Catches: a table that is inserted but not selected (its session id differs from the painted one), so the
			// contextual tab only came after a save and reopen.
			await waitRead(page, 'the Table Layout tab', () => [...document.querySelectorAll('.ox [role=tab][data-t]')].map((t) => t.dataset.t), null, (t) => t.includes('Table Layout'));
			await page.getByRole('tab', { name: 'Table Layout', exact: true }).click();
			await waitUi(page, 'the layout buttons enabled', (s) => !!document.querySelector(s) && !document.querySelector(s).disabled, BTN('tablelayout.row-below'));
			// Back to the empty slide: the tab goes again.
			const slide = await page.evaluate(() => {
				const r = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
				return { x: r.x + r.width - 8, y: r.y + r.height - 8 };
			});
			await page.mouse.click(slide.x, slide.y);
			await waitRead(page, 'the Table Layout tab gone', () => [...document.querySelectorAll('.ox [role=tab][data-t]')].map((t) => t.dataset.t), null, (t) => !t.includes('Table Layout'));
		},
	},
];

try {
	for (const c of cases.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
		const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
		const page = await context.newPage();
		const errors = [];
		page.on('pageerror', (e) => errors.push(String(e)));
		const mark = failures.length;
		try {
			await open(page);
			await c.fn(page);
			if (errors.length) failures.push(`${c.id}: page errors: ${errors.join(' | ').slice(0, 200)}`);
		} catch (e) {
			failures.push(`${c.id}: ${String(e.message || e).split('\n')[0]}`);
		}
		for (let i = mark; i < failures.length; i++) if (!failures[i].startsWith(c.id)) failures[i] = `${c.id}: ${failures[i]}`;
		await context.close();
	}
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'pptx text formats: ok');
process.exit(failures.length ? 1 : 0);
