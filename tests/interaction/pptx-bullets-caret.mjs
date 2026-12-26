// SPDX-License-Identifier: MIT
/**
 * PowerPoint caret navigation in a body the Bullets button just bulleted (#1235, part of #1093), on the built pptx-full
 * demo (Chromium). Real keyboard and mouse. State waits only: polls on the page or the saved package, never a fixed
 * sleep, and every waitForFunction predicate is synchronous.
 * Run: node tests/interaction/pptx-bullets-caret.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: the flat text the caret navigates (and Find searches) still spelling out the drawn list marker, so after
 * Bullets Home / End / Ctrl+Arrow land one or two characters off and a typed character goes inside the marker, not at
 * the start or end of the paragraph's text; Find highlighting a word shifted by the marker.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const WAIT = { timeout: 20_000, polling: 'raf' };
// Slide 1: a title, and a body whose second paragraph is the line below (a 10 code point first paragraph "Purpose: " + "\n").
const DECK = join(ROOT, 'fixtures/real/pptx/poi-60810.pptx');
const LINE = 'To provide an overview of the Talent Review process for HRBPs';
const START = 'Purpose: '.length + 1;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const site = join(HERE, 'out/pptx-bullets-caret-site');
assemble(site);
const server = await startBuilt(site);
const browser = await pw.chromium.launch();
const failures = [];
const check = (id, ok, msg) => ok || failures.push(`${id}: ${msg}`);

const savedZip = async (page) => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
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
/** The second paragraph of the body placeholder on slide 1, as saved: its text and its `a:pPr`. */
const second = (z, at = 1) => {
	const sp = z['ppt/slides/slide1.xml']().toString('utf8').split('<p:sp>').find((s) => s.includes('Content Placeholder')) ?? '';
	const p = [...sp.matchAll(/<a:p>(.*?)<\/a:p>/gs)][at]?.[1] ?? '';
	return { text: [...p.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((t) => t[1]).join(''), pPr: /<a:pPr\b.*?(<\/a:pPr>|\/>)/s.exec(p)?.[0] ?? '' };
};
const savedLine = async (page, ok, label) => until(page, async () => second(await savedZip(page)).text, ok, label);
/** The engine's caret offset in the shape's flat text, or -1. */
const caret = (page) => page.evaluate(async () => {
	const r = await document.querySelector('nitro-pptx').shellAction('pptx-caret', '');
	return r && r.k ? r.k[1] : -1;
});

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
const lineLocator = (page) => page.locator('nitro-pptx').getByText('To provide', { exact: false }).first();
/** Bullets on for the whole body (they act on the paragraphs the selection touches, #1241), then a caret in the second paragraph. */
async function bulleted(page, kind = 'bullets') {
	await lineLocator(page).click();
	await page.keyboard.press('Control+a');
	await page.locator(`.ox .rbn [data-testid="ribbon-command-home.${kind}"]`).click();
	// "Purpose: " has no bullet of its own: its marker appears once every paragraph has the list.
	await page.waitForFunction(() => {
		const p = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para')].find((q) => q.textContent.includes('Purpose'));
		return !!p?.querySelector('[data-pptx-bullet-marker]');
	}, null, WAIT);
	await lineLocator(page).click();
}

try {
	// ---- Home and End, then typing: the characters land at the paragraph's text edges, not inside the marker ----
	{
		const page = await open();
		await bulleted(page);
		await page.keyboard.press('Home');
		const home = await until(page, () => caret(page), (c) => c === START, 'Home reaches the paragraph start');
		// Catches: Home stopping at START + 2 (after the drawn "• "), so the next character is typed inside the paragraph's first word.
		check('home-offset', home === START, `Home in the bulleted paragraph put the caret at ${home}, want ${START}`);
		await page.keyboard.type('X');
		await savedLine(page, (t) => t.includes('XTo'), 'X is saved');
		await page.keyboard.press('End');
		await page.keyboard.type('Y');
		const line = await savedLine(page, (t) => t.endsWith('Y'), 'Y is saved');
		check('typed-at-edges', line === `X${LINE}Y`, `saved paragraph "${line}", want "X${LINE}Y"`);
		const pPr = second(await savedZip(page)).pPr;
		check('bullet-kept', /<a:bu(Char|AutoNum)\b/.test(pPr), `pPr after typing: ${pPr}`);
		check('home-end-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Ctrl+Left / Ctrl+Right stop at the same words as without the marker ----
	{
		const page = await open();
		await bulleted(page);
		await page.keyboard.press('Home');
		await until(page, () => caret(page), (c) => c === START, 'Home before word navigation');
		const stops = [];
		for (const key of ['Control+ArrowRight', 'Control+ArrowRight', 'Control+ArrowLeft']) {
			await page.keyboard.press(key);
			const want = { 0: START + 'To '.length, 1: START + 'To provide '.length, 2: START + 'To '.length }[stops.length];
			stops.push(await until(page, () => caret(page), (c) => c === want, `${key} stop ${stops.length}`));
		}
		// Catches: word stops counted in text that includes the marker, so each stop sits two characters to the right of its word.
		check('word-nav', stops.join() === [START + 3, START + 11, START + 3].join(), `word stops after Home, Ctrl+Right, Ctrl+Right, Ctrl+Left: ${stops}`);
		await page.keyboard.press('End');
		const end = await until(page, () => caret(page), (c) => c === START + LINE.length, 'End reaches the paragraph end');
		check('end-offset', end === START + LINE.length, `End put the caret at ${end}, want ${START + LINE.length}`);
		check('word-nav-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Enter mid-line: the new paragraph keeps the bullet and level, the caret lands after its marker, typing goes in it ----
	{
		const page = await open();
		await bulleted(page);
		await page.keyboard.press('Home');
		await until(page, () => caret(page), (c) => c === START, 'Home before Enter');
		await page.keyboard.press('Control+ArrowRight');
		await until(page, () => caret(page), (c) => c === START + 3, 'Ctrl+Right before Enter');
		await page.keyboard.press('Enter');
		// Catches: the new paragraph losing its bullet or level, or the caret landing before / inside the marker so the typed text goes elsewhere.
		const after = await until(page, () => caret(page), (c) => c === START + 4, 'caret after Enter');
		await page.keyboard.type('Z');
		const tail = await until(page, async () => second(await savedZip(page), 2).text, (t) => t.startsWith('Z'), 'Z is saved in the new paragraph');
		const z = await savedZip(page);
		check('enter-split', second(z).text === 'To ' && tail === `Zprovide${LINE.slice('To provide'.length)}`, `paragraphs after Enter and Z: "${second(z).text}" / "${tail}"`);
		check('enter-caret', after === START + 4, `caret after Enter ${after}, want ${START + 4}`);
		const [p1, p2] = [second(z, 1).pPr, second(z, 2).pPr];
		const lvl = (p) => /\blvl="(\d)"/.exec(p)?.[1] ?? '0';
		check('enter-bullet', /<a:bu(Char|AutoNum)\b/.test(p1) && /<a:bu(Char|AutoNum)\b/.test(p2), `pPr of the two halves: ${p1} / ${p2}`);
		check('enter-level', lvl(p1) === lvl(p2), `levels ${p1} / ${p2}`);
		check('enter-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Enter at the end of a bulleted line: the new empty paragraph shows its marker while it is edited ----
	{
		const page = await open();
		await bulleted(page);
		await page.keyboard.press('End');
		await until(page, () => caret(page), (c) => c === START + LINE.length, 'End before the Enter at the line end');
		await page.keyboard.press('Enter');
		// Catches: an empty bulleted paragraph painting no marker while it is edited, so after Enter the new bullet is invisible.
		const empties = () => page.evaluate(() => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para')]
			.filter((p) => p.querySelector('[data-pptx-bullet-marker]') && p.textContent.replace(p.querySelector('[data-pptx-bullet-marker]').textContent, '').trim() === '').length);
		const shown = await until(page, empties, (n) => n >= 1, 'the empty bulleted paragraph paints its marker');
		check('empty-marker-shown', shown >= 1, `no painted marker on the empty paragraph after Enter at the line end (${shown})`);
		check('empty-marker-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Tab / Shift+Tab in the empty bullet Enter just made, in a list and in a numbered one ----
	for (const kind of ['bullets', 'numbering']) {
		const page = await open();
		await bulleted(page, kind);
		// The last paragraph with text: the new one is the end of the body, which the slide does not paint at rest.
		await page.keyboard.press('Control+End');
		await page.keyboard.press('Enter');
		await page.keyboard.press('Tab');
		await page.keyboard.type('Sub');
		const last = async () => {
			const sp = (await savedZip(page))['ppt/slides/slide1.xml']().toString('utf8').split('<p:sp>').find((s) => s.includes('Content Placeholder')) ?? '';
			const p = [...sp.matchAll(/<a:p>(.*?)<\/a:p>/gs)].map((m) => m[1]).find((x) => /<a:t>\t?Sub/.test(x)) ?? '';
			return { text: /<a:t>([^<]*)/.exec(p)?.[1], lvl: Number(/<a:pPr\b[^>]*\blvl="(\d)"/.exec(p)?.[1] ?? 0) };
		};
		// Catches: Tab right after Enter typing a tab character into the new empty bullet instead of indenting it.
		const got = await until(page, last, (v) => v.text !== undefined, `${kind}: Tab in the new bullet`);
		check(`${kind}-tab-empty`, got.text === 'Sub' && got.lvl === 1, `${kind}: Tab in a new empty bullet gave ${JSON.stringify(got)}`);
		await page.keyboard.press('Shift+Tab');
		const back = await until(page, last, (v) => v.lvl === 0, `${kind}: Shift+Tab`);
		check(`${kind}-shift-tab`, back.text === 'Sub' && back.lvl === 0, `${kind}: Shift+Tab gave ${JSON.stringify(back)}`);
		check(`${kind}-tab-errors`, page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Enter mid-line in a numbered paragraph: the new paragraph is numbered by its place, nothing is saved as text ----
	{
		const page = await open();
		await bulleted(page, 'numbering');
		const numbers = () => page.evaluate(() => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para')].filter((p) => p.querySelector('[data-pptx-bullet-marker]')).map((p) => `${p.querySelector('[data-pptx-bullet-marker]').textContent.trim()}|${p.textContent.replace(p.querySelector('[data-pptx-bullet-marker]').textContent, '')}`));
		const before = await until(page, numbers, (n) => n.some((x) => x.includes('To provide')), 'numbered paragraphs are painted');
		await page.keyboard.press('Home');
		await until(page, () => caret(page), (c) => c === START, 'Home before the numbered Enter');
		await page.keyboard.press('Control+ArrowRight');
		await until(page, () => caret(page), (c) => c === START + 3, 'Ctrl+Right before the numbered Enter');
		await page.keyboard.press('Enter');
		const after = await until(page, numbers, (n) => n.length === before.length + 1, 'the new numbered paragraph is painted');
		// Catches: the copied marker painting or saving the old number ("2." twice), or later items keeping their old numbers.
		const at = after.findIndex((x) => x.includes('To '));
		const num = (x) => Number(/^(\d+)\./.exec(x)?.[1]);
		check('numbered-split', after[at].endsWith('|To ') && after[at + 1].includes('provide an overview') && num(after[at + 1]) === num(after[at]) + 1, `painted numbers after the split: ${JSON.stringify(after)}`);
		const outcomes = after.find((x) => x.includes('Outcomes:'));
		check('numbered-later-items', num(outcomes) === num(after[at + 1]) + 1, `the item after the split is "${outcomes}", want number ${num(after[at + 1]) + 1}: ${JSON.stringify(after)}`);
		const xml = (await savedZip(page))['ppt/slides/slide1.xml']().toString('utf8');
		check('numbered-saved', !/<a:t>\d+\.\s*<\/a:t>/.test(xml) && (xml.match(/<a:buAutoNum\b/g) ?? []).length >= 2, `saved numbering: ${(xml.match(/<a:t>\d+\.[^<]*<\/a:t>/g) ?? []).join(',')} autonum ${(xml.match(/<a:buAutoNum\b/g) ?? []).length}`);
		check('numbered-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Ctrl+M with the caret in text, then typing at once: the text is the new slide's title ----
	{
		const page = await open();
		await lineLocator(page).click();
		await page.keyboard.press('Control+m');
		await page.keyboard.type('Fresh title');
		const slides = async () => {
			const z = await savedZip(page);
			return Object.keys(z).filter((n) => /^ppt\/slides\/slide\d+\.xml$/.test(n)).map((n) => z[n]().toString('utf8'));
		};
		// Catches: the characters typed right after Ctrl+M dropped (nothing is selected on the new slide), or typed into the old slide.
		const got = await until(page, async () => (await slides()).filter((x) => x.includes('<a:t>Fresh title</a:t>')), (v) => v.length === 1, 'text typed after Ctrl+M');
		check('new-slide-typing', got.length === 1 && /<p:ph type="title"/.test(got[0].slice(0, got[0].indexOf('Fresh title')).split('<p:sp>').pop()), 'the text typed after Ctrl+M is not in the new slide\'s title');
		check('new-slide-old-text', second(await savedZip(page)).text === LINE, `the old slide's line became "${second(await savedZip(page)).text}"`);
		// Catches: Ctrl+Enter doing nothing instead of going on to the slide's next placeholder.
		await page.keyboard.press('Control+Enter');
		await page.keyboard.type('Fresh body');
		const body = await until(page, async () => (await slides()).filter((x) => x.includes('<a:t>Fresh body</a:t>')), (v) => v.length === 1, 'text typed after Ctrl+Enter');
		check('next-placeholder', body.length === 1 && body[0].includes('Fresh title') && !/type="title"/.test(body[0].slice(0, body[0].indexOf('Fresh body')).split('<p:sp>').pop()), 'the text typed after Ctrl+Enter is not in the next placeholder');
		check('new-slide-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Find highlights exactly the word it found ----
	{
		const page = await open();
		await bulleted(page);
		await page.keyboard.press('Control+f');
		await page.locator('[data-testid=find-replace-dialog]').waitFor({ state: 'visible', timeout: 15_000 });
		await page.keyboard.type('overview');
		await page.keyboard.press('Enter');
		// Catches: Find selecting the match shifted by the marker ("verview" plus a space, or "overvie").
		await page.waitForFunction(() => document.querySelector('nitro-pptx')._nxPptxSel?.text === 'overview', null, WAIT);
		const sel = await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxSel?.text ?? '');
		check('find-word', sel === 'overview', `Find highlighted "${sel}", want "overview"`);
		check('find-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}
} catch (e) {
	failures.push(`aborted: ${String(e.message || e).split('\n')[0]} at ${String(e.stack || '').split('\n').find((l) => l.includes('pptx-bullets-caret.mjs')) ?? '?'}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx bullets caret:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx bullets caret: Home / End / Ctrl+Arrow / typing / Find ignore the drawn list marker');
