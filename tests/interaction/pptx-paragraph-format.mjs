// SPDX-License-Identifier: MIT
/**
 * PowerPoint text formatting that acts where the user expects (#1241, part of #1093) on the built pptx-full demo
 * (Chromium): Bullets, Numbering and Line Spacing act on the paragraphs the caret or selection touches (every paragraph
 * when the shape itself is selected), and a character format with only a caret formats the word under it or the next
 * typed text. Real keyboard, mouse and ribbon clicks. State waits only: polls on the page or the saved package, never a
 * fixed sleep, and every waitForFunction predicate is synchronous.
 * Run: node tests/interaction/pptx-paragraph-format.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Bullets / Numbering / Line Spacing changing every paragraph of the shape (or only the caret's one) when a
 * selection spans three; the toggle not turning off when every touched paragraph has it; numbers left stale after a
 * paragraph left the list; the Line Spacing check mark showing the whole shape's value, or a value for mixed paragraphs;
 * Ctrl+B with a caret inside a word formatting the whole shape; Ctrl+B at a word edge doing nothing for the typed text,
 * or typed text in a second undo step, or the pending format surviving a caret move; the selection lost after a
 * format.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const WAIT = { timeout: 20_000, polling: 'raf' };
// Slide 1: a title, and a body of twelve paragraphs: 0 "Purpose: ", 1 "To provide ...", 2 empty, 3 "Outcomes:", 4 "A shared
// understanding of:", 5 to 7 at list level 1 ("What we do ...", "Each stage ...", "How the outcomes ..."), 8 empty,
// 9 "Structure:", 10 "One hour ...", 11 empty.
const DECK = join(ROOT, 'fixtures/real/pptx/poi-60810.pptx');
const PARAS = 12;
const LINE = 'To provide an overview of the Talent Review process for HRBPs';
const LINE_END = 'Purpose: '.length + 1 + LINE.length;
const BTN = (cmd) => `.ox .rbn [data-testid="ribbon-command-${cmd}"]`;
const SPACING = (v) => `.dm:not([hidden]) [data-testid="ribbon-command-home.line-spacing=${v}"]`;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const site = join(HERE, 'out/pptx-paragraph-format-site');
assemble(site);
const server = await startBuilt(site);
const browser = await pw.chromium.launch();
const failures = [];
const check = (id, ok, msg) => ok || failures.push(`${id}: ${msg}`);

const savedZip = async (page) => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
const part = (z, name) => z[name]().toString('utf8');
const nextFrame = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
/** Poll `read()` (any async node-side read) until `ok(value)`; on timeout the failure is recorded and the last value returned. */
async function until(page, read, ok, label) {
	const end = Date.now() + 10_000;
	let last;
	for (;;) {
		last = await read();
		if (ok(last)) return last;
		if (Date.now() > end) return (failures.push(`${label}: timed out, last ${JSON.stringify(last)}`), last);
		await nextFrame(page);
	}
}
/** Poll the saved package until `pick(zip)` is accepted by `ok`. */
const saved = (page, pick, ok, label) => until(page, async () => pick(await savedZip(page)), ok, label);

/** The XML with each tag's attributes in sorted order: the writer re-serialises an edited slide that way, so an untouched paragraph compares equal across a save. */
const sortedAttributes = (xml) => xml.replace(/<([\w:]+)((?:\s+[\w:]+="[^"]*")+)(\/?)>/g, (_, tag, attrs, close) => `<${tag} ${attrs.trim().split(/\s+(?=[\w:]+=")/).sort().join(' ')}${close}>`);
/** The body placeholder's paragraphs on slide 1, as saved: raw XML, `a:pPr`, runs with their formatting. */
const body = (z) => {
	const sp = part(z, 'ppt/slides/slide1.xml').split('<p:sp>').find((s) => s.includes('Content Placeholder')) ?? '';
	return [...sp.matchAll(/<a:p>(.*?)<\/a:p>/gs)].map((m) => ({
		raw: sortedAttributes(m[1]),
		pPr: /<a:pPr\b[^>]*\/>|<a:pPr\b.*?<\/a:pPr>/s.exec(m[1])?.[0] ?? '',
		lnSpc: Number(/<a:lnSpc><a:spcPct val="(\d+)"\/>/.exec(m[1])?.[1] ?? 0),
		list: /<a:buAutoNum\b/.test(m[1]) ? 'num' : /<a:buChar\b/.test(m[1]) ? 'bullet' : /<a:buNone\b/.test(m[1]) ? 'none' : '',
		text: [...m[1].matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((t) => t[1]).join(''),
		runs: [...m[1].matchAll(/<a:r>(.*?)<\/a:r>/gs)].map((r) => ({
			text: /<a:t>([^<]*)<\/a:t>/.exec(r[1])?.[1] ?? '',
			b: /<a:rPr\b[^>]*\bb="1"/.test(r[1]),
			i: /<a:rPr\b[^>]*\bi="1"/.test(r[1]),
		})),
	}));
};
const run = (r) => `${r.text}|${r.b ? 'b' : ''}${r.i ? 'i' : ''}`;
const runsOf = (z, p) => body(z)[p].runs.map(run).join(',');
const spacings = (z) => body(z).map((p) => p.lnSpc || '-').join(' ');
/** The paragraph indexes whose saved XML differs from `base` (the same package before the edit). */
const changed = (z, base) => body(z).flatMap((p, i) => (p.raw === base[i]?.raw ? [] : [i])).join(',');

async function open() {
	const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 })).newPage();
	page.errors = [];
	page.on('pageerror', (e) => page.errors.push(String(e)));
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => !!document.querySelector('nitro-pptx')?.shadowRoot?.querySelector('.pptxv-para span'), null, WAIT);
	await page.setInputFiles('input[type=file]', DECK);
	await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.textContent.includes('Purpose'), null, WAIT);
	await page.getByRole('button', { name: 'Center', exact: true }).waitFor({ timeout: 20_000 });
	return page;
}
const text = (page, t) => page.locator('nitro-pptx').getByText(t, { exact: false }).first();
const selected = (page) => page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxSel?.text ?? '');
/** The engine's caret offset in the shape's flat text, or -1. */
const caret = (page) => page.evaluate(async () => {
	const r = await document.querySelector('nitro-pptx').shellAction('pptx-caret', '');
	return r && r.k ? r.k[1] : -1;
});
const pressed = (page, cmd) => page.evaluate((sel) => document.querySelector(sel)?.getAttribute('aria-pressed') ?? null, BTN(cmd));
/** The numbers the body paints in front of its numbered paragraphs, in order. */
const numbers = (page) => page.evaluate(() => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para [data-pptx-bullet-marker]')].map((m) => m.textContent.trim()).filter((t) => /^\d+\.$/.test(t)));
/** Click into a paragraph by its text, then select from its start down `n` more paragraphs and to the end of the last. */
async function selectParagraphs(page, firstText, lastNeedle, n) {
	await text(page, firstText).click();
	await page.keyboard.press('Home');
	for (let k = 0; k < n; k++) await page.keyboard.press('Shift+ArrowDown');
	await page.keyboard.press('Shift+End');
	await until(page, () => selected(page), (t) => t.includes(lastNeedle), `selection reaches "${lastNeedle}"`);
}
/** Open the Line Spacing menu and read it: the rows' labels that carry the check. */
async function spacingChecks(page) {
	if ((await page.locator('.dm:not([hidden])').count()) === 0) await page.locator(BTN('spacing')).click();
	await page.waitForSelector('.dm:not([hidden]) [data-testid^="ribbon-command-home.line-spacing="]', WAIT);
	const rows = () => page.evaluate(() => [...document.querySelectorAll('.dm:not([hidden]) [role^=menuitem]')].map((b) => ({ label: b.textContent, checked: b.getAttribute('aria-checked') })));
	return rows;
}
const checked = (rows) => rows.filter((r) => r.checked === 'true').map((r) => r.label).join();
const closeMenu = async (page) => {
	await page.keyboard.press('Escape');
	await until(page, () => page.locator('.dm:not([hidden])').count(), (n) => n === 0, 'the Line Spacing menu closes');
};

try {
	// ---- Numbering and Bullets: caret paragraph, a three-paragraph selection, toggle off, renumbering, one undo step ----
	{
		const page = await open();
		const base = body(await savedZip(page));
		check('base', base.length === PARAS, `the body has ${base.length} paragraphs, want ${PARAS}`);

		// Catches: Numbering with only a caret numbering every paragraph of the shape.
		await text(page, 'Each stage of the process').click();
		await page.locator(BTN('home.numbering')).click();
		await saved(page, (z) => body(z)[6].list, (l) => l === 'num', 'Numbering in paragraph 6');
		let z = await savedZip(page);
		check('numbering-caret-only', changed(z, base) === '6', `Numbering with a caret in paragraph 6 changed paragraphs ${changed(z, base)}`);
		check('numbering-caret-numbers', (await numbers(page)).join() === '1.', `numbers painted: ${await numbers(page)}`);

		// Catches: Bullets on a selection of three paragraphs reaching only the first (or all twelve); a paragraph that was
		// numbered keeping its number when the selection turns Bullets on.
		await selectParagraphs(page, 'A shared understanding', 'Each stage', 2);
		await page.locator(BTN('home.bullets')).click();
		await saved(page, (zip) => [4, 5, 6].map((p) => body(zip)[p].list).join(), (v) => v === 'bullet,bullet,bullet', 'Bullets over paragraphs 4 to 6');
		z = await savedZip(page);
		check('bullets-selection-only', changed(z, base) === '4,5,6', `Bullets over paragraphs 4 to 6 changed paragraphs ${changed(z, base)}`);
		check('bullets-selection-kept', (await selected(page)).includes('Each stage'), `the selection after Bullets is "${await selected(page)}"`);
		check('bullets-replace-number', (await numbers(page)).length === 0, `numbers still painted after Bullets: ${await numbers(page)}`);

		// Catches: the Bullets toggle turning on again (or off for only some) when every touched paragraph already has bullets.
		await page.locator(BTN('home.bullets')).click();
		await saved(page, (zip) => [4, 5, 6].map((p) => body(zip)[p].list).join(), (v) => v === 'none,none,none', 'Bullets again turns them off');
		check('bullets-toggle-off-only-touched', changed(await savedZip(page), base).split(',').every((p) => ['4', '5', '6'].includes(p)), `the toggle-off changed paragraphs ${changed(await savedZip(page), base)}`);

		// Catches: numbers left stale (2. 3.) after the first paragraph of the run left the list; the toggle off reaching further than the caret's paragraph.
		await selectParagraphs(page, 'What we do and why', 'globally', 2);
		await page.locator(BTN('home.numbering')).click();
		await until(page, () => numbers(page), (n) => n.join() === '1.,2.,3.', 'paragraphs 5 to 7 numbered 1. 2. 3.');
		await text(page, 'What we do and why').click();
		await until(page, () => caret(page), (c) => c > 0, 'the caret is in paragraph 5');
		await page.locator(BTN('home.numbering')).click();
		await until(page, () => numbers(page), (n) => n.join() === '1.,2.', 'the later numbers move up after paragraph 5 leaves the list');
		z = await savedZip(page);
		check('renumber-saved', body(z).map((p) => p.list).join() === 'none,,,none,none,none,num,num,none,none,,', `list kinds saved: ${body(z).map((p) => p.list).join()}`);
		check('renumber-no-typed-numbers', !/<a:t>\d+\./.test(part(z, 'ppt/slides/slide1.xml')), 'a number was saved as text');

		// Catches: the shape selected (not its text) acting on one paragraph; Bullets and its undo taking more than one step.
		await page.keyboard.press('Escape');
		await until(page, () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel')?.dataset.mode ?? ''), (m) => m === 'select', 'the shape is selected');
		const before = (await savedZip(page));
		await page.locator(BTN('home.bullets')).click();
		await saved(page, (zip) => body(zip).every((p) => p.list === 'bullet'), (v) => v, 'Bullets with the shape selected reaches every paragraph');
		await page.locator('.qat [data-testid="ribbon-command-edit.undo"]').click();
		await saved(page, (zip) => body(zip).map((p) => p.list).join(), (v) => v === body(before).map((p) => p.list).join(), 'one undo takes the shape-wide Bullets back');
		check('bullets-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Line Spacing: a selection, the check mark, mixed paragraphs, the whole shape, one undo step ----
	{
		const page = await open();
		const base = body(await savedZip(page));
		// Catches: Line Spacing on a selection reaching only the caret's paragraph (or the whole shape), and the selection being lost by the pick.
		await selectParagraphs(page, 'What we do and why', 'globally', 2);
		let rows = await spacingChecks(page);
		check('spacing-unset-unchecked', checked(await rows()) === '', `a value is checked before any is set: ${checked(await rows())}`);
		await page.locator(SPACING('1.5')).click();
		await saved(page, spacings, (s) => s === '- - - - - 150000 150000 150000 - - - -', 'Line Spacing 1.5 over paragraphs 5 to 7');
		check('spacing-others-untouched', changed(await savedZip(page), base) === '5,6,7', `Line Spacing changed paragraphs ${changed(await savedZip(page), base)}`);
		check('spacing-selection-kept', (await selected(page)).includes('globally'), `the selection after the pick is "${await selected(page)}"`);
		// The same selection takes a second pick without being made again.
		rows = await spacingChecks(page);
		// Catches: the menu checking nothing (or a stale value) when all touched paragraphs share a value.
		await until(page, async () => checked(await rows()), (c) => c === '1.5', 'the menu checks 1.5 for the selection');
		await page.locator(SPACING('2.0')).click();
		await saved(page, spacings, (s) => s === '- - - - - 200000 200000 200000 - - - -', 'a second pick on the kept selection');

		// Catches: the check mark showing a value when the touched paragraphs differ, or a value from the whole shape.
		await selectParagraphs(page, 'A shared understanding', 'What we do', 1);
		rows = await spacingChecks(page);
		await until(page, async () => checked(await rows()), (c) => c === '', 'no check for paragraphs that differ (one has none, one has 2.0)');
		await closeMenu(page);
		await text(page, 'Each stage of the process').click();
		rows = await spacingChecks(page);
		await until(page, async () => checked(await rows()), (c) => c === '2.0', 'the caret paragraph at 2.0 is checked');
		await closeMenu(page);

		// Catches: the shape selected (not its text) setting Line Spacing on one paragraph only.
		await text(page, 'Each stage of the process').click();
		await page.keyboard.press('Escape');
		await until(page, () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel')?.dataset.mode ?? ''), (m) => m === 'select', 'the shape is selected');
		await spacingChecks(page);
		await page.locator(SPACING('1.15')).click();
		await saved(page, spacings, (s) => s === Array(PARAS).fill('115000').join(' '), 'Line Spacing 1.15 on the selected shape reaches every paragraph');
		// One pick is one undo step.
		await page.locator('.qat [data-testid="ribbon-command-edit.undo"]').click();
		await saved(page, spacings, (s) => s === '- - - - - 200000 200000 200000 - - - -', 'one undo takes the shape-wide pick back');
		check('spacing-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Ctrl+B with only a caret: the word under it ----
	{
		const page = await open();
		const base = body(await savedZip(page));
		await text(page, 'Purpose').click();
		await page.keyboard.press('Home');
		for (let k = 0; k < 3; k++) await page.keyboard.press('ArrowRight');
		await until(page, () => caret(page), (c) => c === 3, 'the caret is inside "Purpose"');
		// Catches: Ctrl+B with a caret inside a word bolding the whole shape (the old behaviour) or nothing.
		await page.keyboard.press('Control+b');
		await saved(page, (z) => runsOf(z, 0), (v) => v.startsWith('Purpose|b'), 'Ctrl+B bolds the word under the caret');
		let z = await savedZip(page);
		check('word-only', runsOf(z, 0) === 'Purpose|b,: |' && changed(z, base) === '0', `runs ${runsOf(z, 0)}; changed paragraphs ${changed(z, base)}`);
		check('word-caret-kept', (await caret(page)) === 3 && (await selected(page)) === '', `caret ${await caret(page)}, selection "${await selected(page)}"`);
		// Catches: the second Ctrl+B bolding again instead of toggling the word off.
		await page.keyboard.press('Control+b');
		await saved(page, (zip) => runsOf(zip, 0), (v) => v.startsWith('Purpose|,') || v === 'Purpose|,: |', 'a second Ctrl+B turns the word off');
		check('word-bold-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Ctrl+B at the end of a paragraph, then typing: only the typed text is bold, in one undo step ----
	{
		const page = await open();
		const base = body(await savedZip(page));
		await text(page, 'To provide').click();
		await page.keyboard.press('End');
		await until(page, () => caret(page), (c) => c === LINE_END, 'the caret is at the end of paragraph 1');
		await page.keyboard.press('Control+b');
		// The ribbon reads the pending format; the file is untouched (no edit, no undo step).
		await until(page, () => pressed(page, 'home.bold'), (v) => v === 'true', 'Bold reads as pressed for the pending format');
		check('pending-no-edit', changed(await savedZip(page), base) === '', `Ctrl+B with nothing to format changed paragraphs ${changed(await savedZip(page), base)}`);
		// Catches: the format going to the whole shape, or lost, so the typed text is not bold; or the bold applied to the existing text.
		await page.keyboard.type('XY');
		await saved(page, (z) => runsOf(z, 1), (v) => v.endsWith('Y|b'), 'the typed text is bold');
		let z = await savedZip(page);
		check('typed-bold-only', runsOf(z, 1) === `${LINE}|,X|b,Y|b` && changed(z, base) === '1', `runs ${runsOf(z, 1)}; changed paragraphs ${changed(z, base)}`);
		check('pending-stays-while-typing', (await pressed(page, 'home.bold')) === 'true', `Bold reads ${await pressed(page, 'home.bold')} while the typed text goes on`);
		// Catches: the typing and its format taking two undo steps (one Ctrl+Z leaves the bold text, or the format alone).
		await page.keyboard.press('Control+z');
		await saved(page, (zip) => body(zip)[1].text, (t) => t === LINE, 'one Ctrl+Z takes the typed text and its format away');
		check('typed-one-undo', changed(await savedZip(page), base) === '', `after one undo paragraphs ${changed(await savedZip(page), base)} differ from the start`);
		check('typed-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- The pending format is dropped when the caret moves ----
	{
		const page = await open();
		await text(page, 'To provide').click();
		await page.keyboard.press('End');
		await until(page, () => caret(page), (c) => c === LINE_END, 'the caret is at the end of paragraph 1');
		await page.keyboard.press('Control+b');
		await until(page, () => pressed(page, 'home.bold'), (v) => v === 'true', 'Bold reads as pressed');
		await page.keyboard.press('ArrowLeft');
		await until(page, () => caret(page), (c) => c === LINE_END - 1, 'the caret moved left');
		// Catches: the pending format surviving a caret move (Bold stays pressed and the next typed text is bold).
		await until(page, () => pressed(page, 'home.bold'), (v) => v === 'false', 'Bold is released when the caret moves');
		await page.keyboard.press('ArrowRight');
		await until(page, () => caret(page), (c) => c === LINE_END, 'the caret is back at the end');
		await page.keyboard.type('Z');
		const runs = await saved(page, (z) => runsOf(z, 1), (v) => v.includes('Z'), 'Z is saved');
		check('dropped-not-bold', !runs.includes('|b'), `the text typed after the caret moved is bold: ${runs}`);
		check('dropped-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- An empty paragraph: Ctrl+I, then typing ----
	{
		const page = await open();
		const base = body(await savedZip(page));
		await text(page, 'To provide').click();
		await page.keyboard.press('End');
		await page.keyboard.press('ArrowRight');
		await until(page, () => caret(page), (c) => c === LINE_END + 1, 'the caret is in the empty paragraph 2');
		await page.keyboard.press('Control+i');
		await until(page, () => pressed(page, 'home.italic'), (v) => v === 'true', 'Italic reads as pressed in the empty paragraph');
		await page.keyboard.type('Q');
		// Catches: Ctrl+I in an empty paragraph italicising the whole shape, or the typed text coming out plain.
		await saved(page, (z) => runsOf(z, 2), (v) => v === 'Q|i', 'the text typed in the empty paragraph is italic');
		check('empty-paragraph-only', changed(await savedZip(page), base) === '2', `changed paragraphs ${changed(await savedZip(page), base)}`);
		check('empty-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- The shape selected, not its text: the whole shape ----
	{
		const page = await open();
		await text(page, 'Purpose').click();
		await page.keyboard.press('Escape');
		await until(page, () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel')?.dataset.mode ?? ''), (m) => m === 'select', 'the shape is selected');
		// Catches: Bold on a selected shape reaching only one run (or only the word the caret was last in): PowerPoint
		// formats all the text in the shape, and a second Bold turns it off because every run now has it.
		await page.locator(BTN('home.bold')).click();
		await saved(page, (z) => body(z).flatMap((p) => p.runs).every((r) => r.b), (v) => v, 'Bold on the selected shape bolds every run');
		await page.locator(BTN('home.bold')).click();
		await saved(page, (z) => body(z).flatMap((p) => p.runs).every((r) => !r.b), (v) => v, 'a second Bold turns every run off');
		check('shape-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}
} catch (e) {
	failures.push(`aborted: ${String(e.message || e).split('\n')[0]} at ${String(e.stack || '').split('\n').find((l) => l.includes('pptx-paragraph-format.mjs')) ?? '?'}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx paragraph format:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx paragraph format: Bullets, Numbering and Line Spacing act on the touched paragraphs; a caret formats its word or the next typed text');
