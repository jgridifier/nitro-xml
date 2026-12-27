// SPDX-License-Identifier: MIT
/**
 * pptx Home colour pickers (#1172): Font Color, Shape Fill and Shape Outline are split buttons. The menu offers the deck's
 * theme grid, Standard Colors, No Fill / No Outline, More Colors, and for the outline Weight and Dashes. Each choice is
 * checked in the saved slide XML: a theme tint saves as `a:schemeClr` with lumMod/lumOff, a standard colour as `a:srgbClr`,
 * No Outline as `a:ln/a:noFill`, a weight as `a:ln/@w` in EMU, a dash as `a:prstDash`. The face button applies the
 * last-used colour, a bad hex in More Colors is refused with the slide unchanged, and the grid works from the keyboard.
 * Real mouse and keyboard against the pptx demo deck (Chromium). Waits on state only.
 * Run: node tests/interaction/pptx-color-pickers.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const SUB = 'TextBox 2';
const BTN = (cmd) => `.ox .rbn [data-testid="ribbon-command-${cmd}"]`;
const ARROW = (cmd) => BTN(`${cmd}-options`);
const TINT = '<a:schemeClr val="accent1"><a:lumMod val="60000"/><a:lumOff val="40000"/></a:schemeClr>';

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
const expanded = (page, sel, want, label) =>
	page.waitForFunction(([s, w]) => document.querySelector(s)?.getAttribute('aria-expanded') === w, [sel, String(want)], { timeout: TIMEOUT, polling: 'raf' }).catch(() => {
		throw new Error(`${label}: aria-expanded never became ${want}`);
	});
const openMenu = async (page, cmd) => {
	await page.locator(ARROW(cmd)).click();
	await expanded(page, ARROW(cmd), true, cmd);
};
const pickSwatch = async (page, cmd, name) => {
	await openMenu(page, cmd);
	await page.getByRole('menuitem', { name, exact: typeof name === 'string' }).click();
	await expanded(page, ARROW(cmd), false, `${cmd} after ${name}`);
};

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 });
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
	const railLive = () => document.querySelectorAll('.ox .pl > button').length > 0 && document.querySelectorAll('.ox .pl [data-live]').length === document.querySelectorAll('.ox .pl > button').length;
	await page.waitForFunction(railLive, null, { timeout: TIMEOUT, polling: 'raf' });
	const geometry = () => page.evaluate(() => [document.querySelector('.ox .rbn').getBoundingClientRect().height, document.querySelector('.ox .stage').getBoundingClientRect().y]);
	const before = await geometry();
	check(before[0] <= 96, `the Home tab is ${before[0]}px tall; it must stay at one big button plus the group label`);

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
	await page.waitForFunction((s) => !document.querySelector(s)?.disabled, BTN('home.shape-fill'), { timeout: TIMEOUT, polling: 'raf' });
	check(JSON.stringify(await geometry()) === JSON.stringify(before), 'selecting a shape moved the ribbon or the canvas');
	for (const cmd of ['home.font-color', 'home.shape-fill', 'home.shape-outline']) {
		check((await page.locator(ARROW(cmd)).getAttribute('aria-haspopup')) === 'menu', `${cmd} has no menu arrow`);
	}

	// The face applies the default before anything was picked: the theme's Accent 1 for a shape's outline.
	await page.locator(BTN('home.shape-outline')).click();
	await waitSaved(page, 'default outline', (sp) => /<a:ln[^>]*><a:solidFill><a:schemeClr val="accent1"\/><\/a:solidFill>/.test(sp));

	// Font Color: a theme tint is saved as a scheme colour with its luminance steps, not flattened to RGB.
	await pickSwatch(page, 'home.font-color', /, Accent 1, Lighter 40%$/);
	await waitSaved(page, 'font tint', (sp) => sp.includes(`<a:solidFill>${TINT}</a:solidFill>`));
	check(!/<a:rPr[^>]*><a:solidFill><a:srgbClr/.test(spOf(await slideXml(page), SUB)), 'the theme tint was flattened to srgbClr');
	// The rail thumbnails stay rendered (never a placeholder) once the colour edit settles, and nothing was reported.
	await page.waitForFunction(railLive, null, { timeout: TIMEOUT, polling: 'raf' }).catch(() => failures.push('a colour edit left a rail thumbnail as a placeholder'));
	check((await page.evaluate(() => window.__errors.length)) === 0, 'a colour edit raised an error');

	// Shape Fill: a standard colour is saved as sRGB.
	await pickSwatch(page, 'home.shape-fill', 'Light Green');
	await waitSaved(page, 'standard fill', (sp) => sp.includes('<a:solidFill><a:srgbClr val="92D050"/></a:solidFill>'));

	// No Fill, then the face puts the last-used colour back.
	await openMenu(page, 'home.shape-fill');
	await page.getByRole('menuitem', { name: 'No Fill', exact: true }).click();
	await waitSaved(page, 'no fill', (sp) => /<p:spPr>(?:(?!<\/p:spPr>).)*<a:noFill\/>/s.test(sp) && !sp.includes('92D050'));
	await page.locator(BTN('home.shape-fill')).click();
	await waitSaved(page, 'last-used fill', (sp) => sp.includes('<a:solidFill><a:srgbClr val="92D050"/></a:solidFill>'));

	// The face of Font Color applies the last-used colour too: pick red from the standard row, change the colour, press the face.
	await pickSwatch(page, 'home.font-color', 'Dark Red');
	await waitSaved(page, 'dark red font', (sp) => /<a:rPr[^>]*><a:solidFill><a:srgbClr val="C00000"\/>/.test(sp));
	await pickSwatch(page, 'home.font-color', /, Accent 1, Lighter 40%$/);
	await waitSaved(page, 'font tint again', (sp) => sp.includes(`<a:solidFill>${TINT}</a:solidFill>`));
	await page.locator(BTN('home.font-color')).click();
	await waitSaved(page, 'last-used font colour', (sp) => /<a:rPr[^>]*><a:solidFill><a:schemeClr val="accent1"><a:lumMod val="60000"\/>/.test(sp));

	// Shape Outline: Weight and Dashes submenus, then No Outline.
	await openMenu(page, 'home.shape-outline');
	await page.getByRole('menuitem', { name: 'Weight', exact: true }).click();
	await page.getByRole('menuitem', { name: '3 pt', exact: true }).click();
	await waitSaved(page, 'weight', (sp) => /<a:ln w="38100">/.test(sp));
	await openMenu(page, 'home.shape-outline');
	await page.getByRole('menuitem', { name: 'Dashes', exact: true }).click();
	check((await page.locator('.ox .dm [data-testid="ribbon-command-home.shape-dash"]').count()) === 1, 'the Dash item lost its test id');
	await page.getByRole('menuitem', { name: 'Long Dash', exact: true }).click();
	await waitSaved(page, 'dash', (sp) => /<a:ln w="38100">.*<a:prstDash val="lgDash"\/>/s.test(sp));
	await pickSwatch(page, 'home.shape-outline', 'No Outline');
	await waitSaved(page, 'no outline', (sp) => /<a:ln[^>]*><a:noFill\/>/.test(sp));

	// More Colors: a valid hex saves; a bad one is refused, the dialog says why, and the slide does not change.
	await openMenu(page, 'home.shape-fill');
	await page.getByRole('menuitem', { name: 'More Colors…', exact: true }).click();
	await page.locator('[data-testid="color-more-hex"]').fill('#1a2b3c');
	await page.locator('[data-testid="color-more-ok"]').click();
	await waitSaved(page, 'hex fill', (sp) => sp.includes('<a:srgbClr val="1A2B3C"/>'));
	const kept = await slideXml(page);
	const errorsBefore = await page.evaluate(() => window.__errors.length);
	await openMenu(page, 'home.shape-fill');
	await page.getByRole('menuitem', { name: 'More Colors…', exact: true }).click();
	await page.locator('[data-testid="color-more-hex"]').fill('12345G');
	await page.locator('[data-testid="color-more-ok"]').click();
	await page.waitForFunction((n) => window.__errors.length > n, errorsBefore, { timeout: TIMEOUT, polling: 'raf' }).catch(() => failures.push('a bad hex raised no error'));
	await page.waitForFunction(() => document.querySelector('[data-testid="color-more-error"]')?.textContent.length > 0, null, { timeout: TIMEOUT, polling: 'raf' }).catch(() => failures.push('the dialog did not say why a bad hex was refused'));
	check((await page.locator('[data-testid="color-more-dialog"]').count()) === 1, 'a refused hex closed the dialog');
	check((await slideXml(page)) === kept, 'a refused hex changed the slide');
	await page.locator('[data-testid="color-more-cancel"]').click();
	await page.waitForFunction(() => !document.querySelector('[data-testid="color-more-dialog"]'), null, { timeout: TIMEOUT, polling: 'raf' });

	// Keyboard: ArrowDown on the arrow opens the grid, the arrows move across and down it, Escape closes it and returns to the slide.
	await page.locator(ARROW('home.shape-fill')).focus();
	await page.keyboard.press('ArrowDown');
	await expanded(page, ARROW('home.shape-fill'), true, 'keyboard open');
	const at = () => page.evaluate(() => document.activeElement && document.activeElement.getAttribute('aria-label'));
	const first = await at();
	await page.keyboard.press('ArrowRight');
	const right = await at();
	await page.keyboard.press('ArrowDown');
	const down = await at();
	check(first && right && down && first !== right && right !== down, `the arrow keys did not move through the grid (${first} / ${right} / ${down})`);
	check(/Background 1$/.test(first || '') && /Text 1$/.test(right || '') && /Text 1, Darker|Text 1, Lighter/.test(down || ''), `the grid is not theme columns by tint rows (${first} / ${right} / ${down})`);
	await page.keyboard.press('Escape');
	await expanded(page, ARROW('home.shape-fill'), false, 'Escape');
	// Office gives the keyboard back to the slide, not to the ribbon button.
	check(await page.evaluate(() => !!document.activeElement?.closest('nitro-pptx')), 'Escape did not give the keyboard back to the slide');
	check(JSON.stringify(await geometry()) === JSON.stringify(before), 'a colour menu moved the ribbon or the canvas');
	await context.close();
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'pptx color pickers: ok');
process.exit(failures.length ? 1 : 0);
