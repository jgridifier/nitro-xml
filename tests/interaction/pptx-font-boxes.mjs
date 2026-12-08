// SPDX-License-Identifier: MIT
/**
 * pptx Home > Font: the font name and size boxes are real (#1168). Picking a face and a size from the lists and typing a
 * size write `a:latin typeface` / `a:rPr sz` into the saved slide, the boxes then show the new values, a size the engine
 * refuses raises an error and changes nothing, Escape puts the value back, and the list opens from the keyboard.
 * Real mouse and keyboard against the pptx demo deck (Chromium). Waits on state only.
 * Run: node tests/interaction/pptx-font-boxes.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const SUB = 'TextBox 2';
const FONT = '.ox .rbn [data-testid="ribbon-command-home.font-name"]';
const SIZE = '.ox .rbn [data-testid="ribbon-command-home.font-size"]';

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const slideXml = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
};
const spOf = (xml, name) => xml.split('<p:sp>').find((sp) => sp.includes(`name="${name}"`)) || '';
const waitSaved = async (page, label, pred) => {
	const end = Date.now() + TIMEOUT;
	for (;;) {
		const xml = await slideXml(page);
		if (pred(spOf(xml, SUB))) return xml;
		if (Date.now() > end) throw new Error(`${label}: the saved slide never matched`);
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
	}
};
const shown = (page, sel, want, label) =>
	page.waitForFunction(([s, w]) => document.querySelector(s)?.value === w, [sel, want], { timeout: TIMEOUT, polling: 'raf' }).catch(() => {
		throw new Error(`${label}: the box never showed "${want}"`);
	});
const pickFromList = async (page, box, name) => {
	await page.locator(`${box.replace('"]', '-options"]')}`).click();
	await page.getByRole('menuitem', { name, exact: true }).click();
};

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000, polling: 'raf' });
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__errors.push(e.detail && e.detail.message));
	});

	// The ribbon is one height whatever the selection holds: the slide canvas under it must not move (a taller Home tab
	// refit the slide to a new scale, and a drag then measured against a different geometry).
	const geometry = () => page.evaluate(() => [document.querySelector('.ox .rbn').getBoundingClientRect().height, document.querySelector('.ox .stage').getBoundingClientRect().y]);
	const before = await geometry();
	check(before[0] <= 96, `the Home tab is ${before[0]}px tall; it must stay at one big button plus the group label`);

	// Select the subtitle shape (the first click of a session starts the edit session: click until it shows).
	for (let attempt = 0; attempt < 6; attempt++) {
		const p = await page.evaluate(() => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const r = [...sr.querySelectorAll('[data-pptx-element]')][1].getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
		});
		await page.mouse.click(p.x, p.y);
		const ok = await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === 1, null, { timeout: 2500, polling: 'raf' }).then(() => true, () => false);
		if (ok) break;
	}
	if (await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxEditing())) await page.keyboard.press('Escape');
	await page.waitForFunction((s) => !document.querySelector(s)?.disabled, FONT, { timeout: TIMEOUT, polling: 'raf' });
	check(JSON.stringify(await geometry()) === JSON.stringify(before), 'selecting a shape moved the ribbon or the canvas');
	check((await page.locator(FONT).getAttribute('role')) === 'combobox', 'the font box is not a combobox');

	// Pick a face and a size from the lists.
	await pickFromList(page, FONT, 'Verdana');
	await waitSaved(page, 'face from the list', (sp) => /<a:latin typeface="Verdana"/.test(sp));
	await shown(page, FONT, 'Verdana', 'face from the list');
	await pickFromList(page, SIZE, '10.5');
	await waitSaved(page, 'size from the list', (sp) => /sz="1050"/.test(sp));
	await shown(page, SIZE, '10.5', 'size from the list');

	// Type a size.
	await page.locator(SIZE).click();
	await page.keyboard.type('24');
	await page.keyboard.press('Enter');
	await waitSaved(page, 'typed size', (sp) => /sz="2400"/.test(sp));
	await shown(page, SIZE, '24', 'typed size');

	// A size the engine refuses: an error, nothing changes, the old value is back.
	await page.locator(SIZE).click();
	await page.keyboard.type('0');
	await page.keyboard.press('Enter');
	await page.waitForFunction(() => window.__errors.length > 0, null, { timeout: TIMEOUT, polling: 'raf' }).catch(() => failures.push('a size of 0 raised no error'));
	await shown(page, SIZE, '24', 'refused size');
	check(/sz="2400"/.test(spOf(await slideXml(page), SUB)), 'a refused size changed the slide');

	// Escape puts the value back.
	await page.locator(SIZE).click();
	await page.keyboard.type('99');
	await page.keyboard.press('Escape');
	await shown(page, SIZE, '24', 'Escape');

	// Keyboard: ArrowDown opens the list, arrows move through it, Escape closes it.
	await page.locator(FONT).focus();
	await page.keyboard.press('ArrowDown');
	await page.waitForFunction((s) => document.querySelector(s).getAttribute('aria-expanded') === 'true', FONT, { timeout: TIMEOUT, polling: 'raf' }).catch(() => failures.push('ArrowDown did not open the font list'));
	const first = await page.evaluate(() => document.activeElement && document.activeElement.textContent);
	await page.keyboard.press('ArrowDown');
	const second = await page.evaluate(() => document.activeElement && document.activeElement.textContent);
	check(first && second && first !== second, 'the arrow keys did not move through the font list');
	await page.keyboard.press('Escape');
	await page.waitForFunction((s) => document.querySelector(s).getAttribute('aria-expanded') === 'false', FONT, { timeout: TIMEOUT, polling: 'raf' }).catch(() => failures.push('Escape did not close the font list'));
	await context.close();
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'pptx font boxes: ok');
process.exit(failures.length ? 1 : 0);
