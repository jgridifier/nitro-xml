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
const second = (z) => {
	const sp = z['ppt/slides/slide1.xml']().toString('utf8').split('<p:sp>').find((s) => s.includes('Content Placeholder')) ?? '';
	const p = [...sp.matchAll(/<a:p>(.*?)<\/a:p>/gs)][1]?.[1] ?? '';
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
/** Bullets on, then a caret in the second paragraph. */
async function bulleted(page) {
	await lineLocator(page).click();
	await page.locator('.ox .rbn [data-testid="ribbon-command-home.bullets"]').click();
	await page.waitForFunction(() => {
		const p = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para')].find((q) => q.textContent.includes('To provide'));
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
