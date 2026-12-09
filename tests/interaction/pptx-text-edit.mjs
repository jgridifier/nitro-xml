// SPDX-License-Identifier: MIT
/**
 * PowerPoint text editing on the built pptx-full demo (Chromium), #1210, #1223, #1213 item 3: a format keeps the text
 * selected and acts on it only, Increase Font Size steps the selected runs, paragraph commands act on the caret's
 * paragraph, Enter keeps the list level, and keys with nothing selected change nothing. Real keyboard and mouse. State
 * waits only: polls on the page or the saved package, never a fixed sleep, and every waitForFunction predicate is
 * synchronous.
 * Run: node tests/interaction/pptx-text-edit.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const WAIT = { timeout: 20_000, polling: 'raf' };
// Slide 1: a title, and a body of nine paragraphs (three of them at list level 1) in Arial 16 / 14 pt.
const DECK = join(ROOT, 'fixtures/real/pptx/poi-60810.pptx');

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const site = join(HERE, 'out/pptx-text-edit-site');
assemble(site);
const server = await startBuilt(site);
const browser = await pw.chromium.launch();
const failures = [];
const check = (id, ok, msg) => ok || failures.push(`${id}: ${msg}`);

const savedZip = async (page) => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
const part = (z, name) => z[name]().toString('utf8');
const settle = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
/** Poll the saved package until `pick(zip)` is accepted by `ok`; on timeout the last value is returned (and the check on it fails). */
async function saved(page, pick, ok, label) {
	const end = Date.now() + 8_000;
	let last;
	for (;;) {
		last = pick(await savedZip(page));
		if (ok(last)) return last;
		if (Date.now() > end) return (failures.push(`${label}: timed out, last ${JSON.stringify(last)}`), last);
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
	}
}

/** The body placeholder's paragraphs on slide 1: `a:pPr` attributes and the runs with their formatting. */
const body = (z) => {
	const sp = part(z, 'ppt/slides/slide1.xml').split('<p:sp>').find((s) => s.includes('Content Placeholder')) ?? '';
	return [...sp.matchAll(/<a:p>(.*?)<\/a:p>/gs)].map((m) => ({
		pPr: /<a:pPr\b[^>]*\/>|<a:pPr\b.*?<\/a:pPr>/s.exec(m[1])?.[0] ?? '',
		lvl: Number(/<a:pPr\b[^>]*\blvl="(\d)"/.exec(m[1])?.[1] ?? 0),
		algn: /<a:pPr\b[^>]*\balgn="(\w+)"/.exec(m[1])?.[1] ?? '',
		text: [...m[1].matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((t) => t[1]).join(''),
		runs: [...m[1].matchAll(/<a:r>(.*?)<\/a:r>/gs)].map((r) => ({
			text: /<a:t>([^<]*)<\/a:t>/.exec(r[1])?.[1] ?? '',
			b: /<a:rPr\b[^>]*\bb="1"/.test(r[1]),
			i: /<a:rPr\b[^>]*\bi="1"/.test(r[1]),
			sz: Number(/<a:rPr\b[^>]*\bsz="(\d+)"/.exec(r[1])?.[1] ?? 0),
		})),
	}));
};
const run = (r) => `${r.text}|${r.b ? 'b' : ''}${r.i ? 'i' : ''}|${r.sz}`;

async function open() {
	const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 })).newPage();
	page.errors = [];
	page.on('pageerror', (e) => page.errors.push(String(e)));
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => !!document.querySelector('nitro-pptx')?.shadowRoot?.querySelector('.pptxv-para span'), null, WAIT);
	await page.setInputFiles('input[type=file]', DECK);
	await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.textContent.includes('Purpose'), null, WAIT);
	// The editor unlocks just after the first paint: the ribbon's formatting buttons exist once it has.
	await page.getByRole('button', { name: 'Center', exact: true }).waitFor({ timeout: 20_000 });
	return page;
}
const selected = (page) => page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxSel?.text ?? '');
const text = (page, t) => page.locator('nitro-pptx').getByText(t, { exact: false }).first();

try {
	// ---- #1210: a format keeps the selection and acts on it ----
	{
		const page = await open();
		await text(page, 'Purpose').dblclick();
		await page.waitForFunction(() => document.querySelector('nitro-pptx')._nxPptxSel?.text === 'Purpose', null, WAIT);

		// Catches: Ctrl+B formatting the word and then collapsing the selection to a caret, so a second shortcut found nothing selected.
		await page.keyboard.press('Control+b');
		await saved(page, (z) => body(z)[0].runs.map(run).join(','), (v) => v.startsWith('Purpose|b|'), 'Ctrl+B bolds the word');
		await page.keyboard.press('Control+i');
		const two = await saved(page, (z) => body(z)[0].runs.map(run).join(','), (v) => v.startsWith('Purpose|bi|'), 'Ctrl+I italicises the same word');
		check('bold-italic-word-only', two === 'Purpose|bi|1600,: ||1600', `runs of the first paragraph: ${two}`);
		check('selection-kept', (await selected(page)) === 'Purpose', `the selection after Ctrl+B and Ctrl+I is "${await selected(page)}"`);

		// Catches: Increase Font Size with a word selected resizing the whole box (the shape-level step), not the word.
		const before = body(await savedZip(page)).map((p) => p.runs.map((r) => r.sz).join('/'));
		await page.keyboard.press('Control+]');
		const grown = await saved(page, (z) => body(z)[0].runs.map(run).join(','), (v) => v.startsWith('Purpose|bi|1800'), 'Ctrl+] grows the word');
		const after = body(await savedZip(page)).map((p) => p.runs.map((r) => r.sz).join('/'));
		check('grow-word-only', grown === 'Purpose|bi|1800,: ||1600' && after.slice(1).join() === before.slice(1).join(), `after Ctrl+]: ${grown}; other paragraphs ${after.slice(1)} (were ${before.slice(1)})`);
		await page.getByRole('button', { name: 'Decrease Font Size', exact: true }).click();
		const shrunk = await saved(page, (z) => body(z)[0].runs.map(run).join(','), (v) => v.startsWith('Purpose|bi|1600'), 'ribbon Decrease Font Size shrinks the word');
		check('shrink-word-only', shrunk === 'Purpose|bi|1600,: ||1600', `after the ribbon shrink: ${shrunk}`);
		check('selection-kept-after-size', (await selected(page)) === 'Purpose', `the selection after the size steps is "${await selected(page)}"`);

		// Catches: Center on a word of paragraph 1 changing nothing (or paragraph 1 when the caret is elsewhere), and the ribbon losing the selection.
		await page.getByRole('button', { name: 'Center', exact: true }).click();
		await saved(page, (z) => body(z)[0].algn, (v) => v === 'ctr', 'ribbon Center centres the paragraph');
		check('center-first-only', body(await savedZip(page)).slice(1).every((p) => !p.algn), 'Center changed a paragraph the selection did not touch');
		check('selection-kept-after-center', (await selected(page)) === 'Purpose', `the selection after Center is "${await selected(page)}"`);
		await page.getByRole('button', { name: 'Bold', exact: true }).click();
		await saved(page, (z) => body(z)[0].runs.map(run).join(','), (v) => v.startsWith('Purpose|i|'), 'ribbon Bold toggles the word off again');
		check('1210-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- #1210: Center and Increase List Level hit the paragraph the caret is in, and a selection's paragraphs ----
	{
		const page = await open();
		await text(page, 'Each stage of the process').click();
		const base = body(await savedZip(page));
		await page.getByRole('button', { name: 'Center', exact: true }).click();
		await saved(page, (z) => body(z).map((p) => p.algn).join(), (v) => v.includes('ctr'), 'Center in paragraph 7');
		const algn = body(await savedZip(page)).map((p) => p.algn);
		// Catches: Center always aligning the first paragraph of the box, whichever paragraph holds the caret.
		check('center-caret-paragraph', algn[6] === 'ctr' && algn.filter(Boolean).length === 1, `alignments after Center in paragraph 7: ${JSON.stringify(algn)}`);
		await page.getByRole('button', { name: 'Increase List Level', exact: true }).click();
		await saved(page, (z) => body(z)[6].lvl, (v) => v === 2, 'Increase List Level in paragraph 7');
		check('level-caret-paragraph', body(await savedZip(page)).map((p) => p.lvl).join('') === base.map((p, i) => (i === 6 ? 2 : p.lvl)).join(''), `levels ${body(await savedZip(page)).map((p) => p.lvl).join('')}`);
		// Catches: a paragraph command on a selection spanning paragraphs reaching only the first of them.
		await page.keyboard.press('Home');
		await page.keyboard.press('Shift+ArrowDown');
		await page.keyboard.press('Shift+ArrowDown');
		await page.waitForFunction(() => (document.querySelector('nitro-pptx')._nxPptxSel?.text ?? '').includes('\n'), null, WAIT);
		await page.getByRole('button', { name: 'Align right', exact: true }).click();
		const right = await saved(page, (z) => body(z).filter((p) => p.algn === 'r').length, (n) => n === 3, 'Align Right over three paragraphs');
		check('align-selection-paragraphs', right === 3, `${right} paragraphs aligned right`);
		check('1210c-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- #1223: Enter keeps the level, Tab then Enter then typing gives a second indented line ----
	{
		const page = await open();
		await text(page, 'A shared understanding of').click();
		await page.keyboard.press('Home');
		// Catches: Tab not demoting at the start of a paragraph (the precondition of the next steps).
		await page.keyboard.press('Tab');
		await saved(page, (z) => body(z)[4].lvl, (v) => v === 1, 'Tab demotes the paragraph');
		await page.keyboard.press('End');
		await page.keyboard.press('Enter');
		await page.keyboard.type('Second line');
		const paras = await saved(page, (z) => body(z), (b) => b.some((p) => p.text === 'Second line'), 'the typed line is saved');
		const at = paras.findIndex((p) => p.text === 'Second line');
		// Catches: Enter in an indented line starting the new paragraph at level 0 with no pPr (so no level-1 bullet), or moving later pPrs.
		check('enter-keeps-level', at === 5 && paras[at].lvl === 1 && paras[at].pPr === paras[at - 1].pPr, `new paragraph ${JSON.stringify(paras[at])} after ${JSON.stringify(paras[at - 1])}`);
		check('enter-later-paragraphs', paras.map((p) => p.lvl).join('') === '0000111110000', `levels after Enter: ${paras.map((p) => p.lvl).join('')}`);
		check('1223-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- #1213 item 3: keys with nothing selected change nothing ----
	{
		const page = await open();
		const before = await savedZip(page);
		// A click on the empty part of the slide selects nothing.
		const box = await page.evaluate(() => {
			const r = document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom [aria-roledescription=slide]').getBoundingClientRect();
			return { x: r.right - 12, y: r.bottom - 12 };
		});
		await page.mouse.click(box.x, box.y);
		await page.waitForFunction(() => !document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel'), null, WAIT);
		await page.keyboard.press('End');
		await page.keyboard.press('Enter');
		await page.keyboard.type('Stray');
		await page.keyboard.press('Backspace');
		// The save is queued behind the keys, so by the time it answers they have been dealt with.
		const after = await savedZip(page);
		// Catches: the engine picking the slide's first shape (the title) for keys that have no shape, and adding a paragraph to it.
		check('nothing-selected-slide', part(after, 'ppt/slides/slide1.xml') === part(before, 'ppt/slides/slide1.xml'), 'keys with nothing selected changed slide 1');
		check('nothing-selected-no-edit-mode', !(await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxEditing())), 'keys with nothing selected started a text edit');
		check('nothing-selected-dom', !(await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.textContent.includes('Stray'))), 'the stray text was painted');
		check('1213-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Ctrl+B on one word of a paragraph the Bullets button just bulleted ----
	{
		const page = await open();
		await text(page, 'Purpose').click();
		await page.locator('.ox .rbn [data-testid="ribbon-command-home.bullets"]').click();
		const drawn = () => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para')].find((p) => p.textContent.includes('Purpose'))?.querySelectorAll('[data-pptx-bullet-marker]').length ?? 0;
		const markers = () => page.evaluate(drawn);
		await page.waitForFunction(() => {
			const p = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para')].find((q) => q.textContent.includes('Purpose'));
			return !!p?.querySelector('[data-pptx-bullet-marker]');
		}, null, WAIT);
		await text(page, 'Purpose').dblclick();
		await page.waitForFunction(() => document.querySelector('nitro-pptx')._nxPptxSel?.text === 'Purpose', null, WAIT);
		// Catches: a partial-run format in a paragraph with a list marker failing the save ("runs were written for N text segments"), or losing the bullet.
		await page.keyboard.press('Control+b');
		const runs = await saved(page, (z) => body(z)[0].runs.map(run).join(','), (v) => v.startsWith('Purpose|b|'), 'Ctrl+B bolds the word in a bulleted paragraph');
		check('bullet-bold-word-only', runs === 'Purpose|b|1600,: ||1600', `runs of the bulleted paragraph: ${runs}`);
		check('bullet-kept-in-file', /<a:bu(Char|AutoNum)\b/.test(body(await savedZip(page))[0].pPr), `pPr after Ctrl+B: ${body(await savedZip(page))[0].pPr}`);
		check('bullet-still-drawn', (await markers()) === 1, `${await markers()} bullet markers drawn after Ctrl+B`);
		check('bullet-bold-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}
} catch (e) {
	failures.push(`aborted: ${String(e.message || e).split('\n')[0]} at ${String(e.stack || '').split('\n').find((l) => l.includes('pptx-text-edit.mjs')) ?? '?'}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx text edit:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx text edit: format keeps the selection and acts on it, size steps the selected runs, paragraph commands hit their paragraphs, Enter keeps the level, keys with nothing selected do nothing');
