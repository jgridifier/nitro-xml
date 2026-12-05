// SPDX-License-Identifier: MIT
/**
 * PowerPoint speaker-notes pane (#541) on the built pptx-full demo (Chromium).
 * Run: node tests/interaction/pptx-notes.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: the Notes status-bar toggle missing or not resizing the slide above the pane, a pane that
 * does not follow slide changes, typing that is not saved (a deck with no notes parts gets none),
 * undo splitting a typing burst, or a saved deck that reopens without the typed notes.
 */
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const OUT = join(HERE, 'out/pptx-notes');
const SITE = join(OUT, 'site');
const SHOTS = process.env.PPTX_NOTES_SHOTS || '';

mkdirSync(OUT, { recursive: true });
assemble(SITE);
const server = await startBuilt(SITE);
const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
// NITRO_CHROME: a system Chrome/Chromium when Playwright's own browser is not installed.
const browser = await pw.chromium.launch(process.env.NITRO_CHROME ? { executablePath: process.env.NITRO_CHROME } : {});
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const BOX = '[data-testid=notes-text]';
async function until(page, fn, label) {
	const end = Date.now() + 15_000;
	let last;
	while (Date.now() < end) {
		last = await fn();
		if (last && last.ok) return last;
		await page.waitForTimeout(100);
	}
	throw new Error(`${label}: ${JSON.stringify(last)}`);
}
const open = async (page, file) => {
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	const painted = () =>
		page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]') && document.querySelectorAll('.pl > button').length >= 2;
		}, null, { timeout: 60_000 });
	// The demo opens its sample first; a file chosen while that load runs can lose the race to it.
	await painted();
	if (file) {
		await page.setInputFiles('input[type=file]', file);
		await page.waitForFunction((n) => new RegExp(n).test(document.querySelector('[data-doc]')?.textContent || ''), 'with-notes', { timeout: 60_000 });
		await painted();
	}
	await page.waitForTimeout(500);
};
const slideBox = (page) =>
	page.evaluate(() => {
		const r = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
		return { top: r.top, bottom: r.bottom, w: r.width, h: r.height };
	});
const paneBox = (page) => page.evaluate(() => { const p = document.querySelector('[data-testid=notes-pane]'); if (!p || p.hidden) return null; const r = p.getBoundingClientRect(); return { top: r.top, h: r.height }; });
const value = (page) => page.inputValue(BOX);
const goTo = async (page, i) => {
	await page.locator('.pl > button').nth(i).click();
	await until(page, async () => ({ ok: await page.evaluate((n) => /^Slide (\d+)/.exec(document.querySelector('[data-pos]').textContent)?.[1] === String(n), i + 1) }), `slide ${i + 1} not current`);
};
const saved = async (page) => {
	const r = await Promise.race([
		page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())),
		new Promise((res) => setTimeout(() => res(null), 20_000)),
	]);
	if (!r) throw new Error('save() did not resolve: ' + JSON.stringify(await page.evaluate(() => { const d = document.querySelector('nitro-pptx').document; return { pending: [...d._pending.values()].map((p) => p.expect), eq: (d._eq || []).length, ef: d._ef, eR: d._eR }; })));
	return Buffer.from(r);
};
const shot = async (page, name) => SHOTS && (mkdirSync(SHOTS, { recursive: true }), page.screenshot({ path: join(SHOTS, name) }));

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	const errors = [];
	page.on('pageerror', (e) => errors.push(String(e)));
	await open(page);
	const closed = await slideBox(page);
	const toggle = page.getByTestId('status-notes');
	check((await toggle.getAttribute('aria-pressed')) === 'false', 'Notes toggle starts pressed');
	check((await paneBox(page)) === null, 'notes pane visible before the toggle is used');

	// Toggle on: pane under the slide, slide re-fits above it.
	await toggle.click();
	await until(page, async () => ({ ok: !!(await paneBox(page)) }), 'pane did not open');
	check((await toggle.getAttribute('aria-pressed')) === 'true', 'Notes toggle not pressed while open');
	await page.waitForTimeout(500);
	let pane = await paneBox(page);
	let slide = await slideBox(page);
	check(slide.bottom <= pane.top + 1, `slide overlaps the notes pane (${slide.bottom} > ${pane.top})`);
	check(slide.h < closed.h - 20, `slide did not re-fit above the pane (${closed.h} -> ${slide.h})`);
	check(pane.h >= 100 && pane.h <= 160, `pane is not about 130px tall: ${pane.h}`);
	check((await value(page)) === '', 'deck without notes shows non-empty notes');
	await shot(page, 'notes-open.png');

	// Resize by dragging the separator up.
	const grip = await page.locator('.nts .ntr').boundingBox();
	await page.mouse.move(grip.x + grip.width / 2, grip.y + 2);
	await page.mouse.down();
	await page.mouse.move(grip.x + grip.width / 2, grip.y - 58, { steps: 6 });
	await page.mouse.up();
	const taller = await paneBox(page);
	check(taller.h > pane.h + 40, `drag did not grow the pane (${pane.h} -> ${taller.h})`);
	await page.waitForTimeout(500);
	slide = await slideBox(page);
	check(slide.bottom <= taller.top + 1, 'slide not re-fitted after resizing the pane');

	// Type on slide 1; the engine receives it (deck had no notes parts at all).
	await page.click(BOX);
	await page.keyboard.type('Opening remarks', { delay: 20 });
	await goTo(page, 1);
	await until(page, async () => ({ ok: (await value(page)) === '', v: await value(page) }), 'pane did not clear for slide 2');
	await page.click(BOX);
	await page.keyboard.type('Second slide', { delay: 20 });
	await goTo(page, 0);
	await until(page, async () => ({ ok: (await value(page)) === 'Opening remarks', v: await value(page) }), 'pane did not follow back to slide 1');
	await goTo(page, 1);
	await until(page, async () => ({ ok: (await value(page)) === 'Second slide', v: await value(page) }), 'slide 2 notes lost on revisit');

	// One typing burst is one undo step; redo restores it.
	await page.click(BOX);
	await page.keyboard.press('Control+z');
	await until(page, async () => ({ ok: (await value(page)) === '', v: await value(page) }), 'undo did not clear the typing burst');
	await page.keyboard.press('Control+y');
	await until(page, async () => ({ ok: (await value(page)) === 'Second slide', v: await value(page) }), 'redo did not restore the burst');
	await page.keyboard.type('!', { delay: 20 });
	await page.keyboard.press('Control+z');
	await until(page, async () => ({ ok: (await value(page)) === 'Second slide', v: await value(page) }), 'undo after redo lost the earlier text');
	check(!/^\s*$/.test(await page.evaluate(() => document.querySelector('[data-pos]').textContent)), 'status position vanished');
	await until(page, async () => ({ ok: /Unsaved changes/.test(await page.evaluate(() => document.body.innerText)) }), 'typing notes did not mark the deck unsaved');

	// Save: a notes master, two notes slides and their relationships land in the package.
	const bytes = await saved(page);
	const z = zipEntries(bytes);
	const names = Object.keys(z);
	const notes = names.filter((n) => /^ppt\/notesSlides\/notesSlide\d+\.xml$/.test(n));
	check(notes.length === 2, `expected 2 notes slides, got ${notes}`);
	check(names.includes('ppt/notesMasters/notesMaster1.xml'), 'no notes master created');
	const ct = z['[Content_Types].xml']().toString('utf8');
	check(/notesMaster\+xml/.test(ct) && /notesSlide\+xml/.test(ct), 'content types lack notes overrides');
	check(/<p:notesMasterIdLst>/.test(z['ppt/presentation.xml']().toString('utf8')), 'presentation.xml has no notesMasterIdLst');
	const texts = notes.map((n) => z[n]().toString('utf8'));
	check(texts.some((t) => t.includes('Opening remarks')) && texts.some((t) => t.includes('Second slide')), 'saved notes text missing');
	const file = join(OUT, 'with-notes.pptx');
	writeFileSync(file, bytes);

	// Close: layout returns to what it was.
	await toggle.click();
	await page.waitForTimeout(600);
	check((await paneBox(page)) === null, 'pane still visible after closing');
	const back = await slideBox(page);
	check(Math.abs(back.h - closed.h) < 2 && Math.abs(back.w - closed.w) < 2, `layout changed after closing the pane (${closed.w}x${closed.h} -> ${back.w}x${back.h})`);
	check(errors.length === 0, `page errors: ${errors}`);

	// Reopen the saved file in a fresh page: the notes are there.
	const again = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	await open(again, file);
	await again.getByTestId('status-notes').click();
	await until(again, async () => ({ ok: (await value(again)) === 'Opening remarks', v: await value(again) }), 'reopened deck lost slide 1 notes');
	await goTo(again, 1);
	await until(again, async () => ({ ok: (await value(again)) === 'Second slide', v: await value(again) }), 'reopened deck lost slide 2 notes');
	await shot(again, 'notes-reopened.png');
} finally {
	await browser.close();
	server.close();
	rmSync(join(OUT, 'with-notes.pptx'), { force: true });
}
if (failures.length) {
	console.error('FAIL pptx notes:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx notes: toggle, resize, follow slides, typing, grouped undo, save and reopen');
