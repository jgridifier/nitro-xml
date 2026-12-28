// SPDX-License-Identifier: MIT
/**
 * pptx Home > Shapes gallery and Font list (#1214). Shapes opens a grid grouped by PowerPoint's categories, each tile an
 * icon drawn from the preset's own geometry with PowerPoint's name as its tooltip; the arrow keys move over the grid, Enter
 * inserts (one undo step removes it), Escape closes, and what was used leads "Recently Used Shapes". The Font box's list
 * starts with the theme's Headings and Body faces named after the theme, then Recently Used Fonts (hidden while empty), then
 * All Fonts; each entry is drawn in its own face; typing filters and completes; picking writes the face to the saved slide.
 * Real mouse and keyboard against the pptx demo deck (Chromium). Waits on state only.
 * Run: node tests/interaction/pptx-shape-font-gallery.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 20_000;
const SHAPES = '.ox .rbn [data-testid="ribbon-command-shapes"]';
const GALLERY = '.ox [data-testid="shape-gallery"]';
const FONT = '.ox .rbn [data-testid="ribbon-command-home.font-name"]';
const FONT_LIST = '.ox [data-testid="font-list"]';
const SUB = 'TextBox 2';
const CATEGORIES = ['Lines', 'Rectangles', 'Basic Shapes', 'Block Arrows', 'Equation Shapes', 'Flowchart', 'Stars and Banners', 'Callouts', 'Action Buttons'];

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const savedPackage = async (page) => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
const slideXml = async (page) => (await savedPackage(page))['ppt/slides/slide1.xml']().toString('utf8');
const spOf = (xml, name) => xml.split('<p:sp>').find((sp) => sp.includes(`name="${name}"`)) || '';
const waitState = async (page, label, read, pred) => {
	const end = Date.now() + TIMEOUT;
	for (;;) {
		const value = await read();
		if (pred(value)) return value;
		if (Date.now() > end) throw new Error(`${label}: never reached the expected state`);
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
	}
};
const count = (xml, prst) => (xml.match(new RegExp(`prst="${prst}"`, 'g')) || []).length;
const expanded = (page, sel, want, label) =>
	page.waitForFunction(([s, w]) => document.querySelector(s)?.getAttribute('aria-expanded') === w, [sel, String(want)], { timeout: TIMEOUT, polling: 'raf' }).catch(() => {
		throw new Error(`${label}: aria-expanded never became ${want}`);
	});
const active = (page) => page.evaluate(() => document.activeElement && (document.activeElement.getAttribute('aria-label') || document.activeElement.id || document.activeElement.localName));
const activeIs = (page, want, label) =>
	page.waitForFunction((w) => document.activeElement && document.activeElement.getAttribute('aria-label') === w, want, { timeout: TIMEOUT, polling: 'raf' }).catch(async () => {
		throw new Error(`${label}: focus is on ${JSON.stringify(await active(page))}, not ${JSON.stringify(want)}`);
	});
const groups = (page, panel) =>
	page.evaluate((sel) => [...document.querySelector(sel).querySelectorAll(':scope > [role=group]')].map((g) => ({ name: g.getAttribute('aria-label'), items: [...g.querySelectorAll('[role=menuitem]')].map((b) => b.getAttribute('aria-label')) })), panel);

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
	await page.waitForFunction((s) => !document.querySelector(s)?.disabled, SHAPES, { timeout: TIMEOUT, polling: 'raf' });

	// ---- Shapes gallery: PowerPoint's categories, a grid of icon tiles with names ----
	await page.locator(SHAPES).click();
	await expanded(page, SHAPES, true, 'Shapes');
	await page.waitForFunction((s) => document.querySelectorAll(`${s} button[role=menuitem]`).length > 0 && !document.querySelector(s).hidden, GALLERY, { timeout: TIMEOUT, polling: 'raf' });
	check((await page.locator(GALLERY).getAttribute('role')) === 'menu', 'the Shapes gallery is not a menu');
	const cats = await groups(page, GALLERY);
	check(JSON.stringify(cats.map((c) => c.name)) === JSON.stringify(CATEGORIES), `the gallery's categories are ${JSON.stringify(cats.map((c) => c.name))}, not PowerPoint's ${JSON.stringify(CATEGORIES)}`);
	check(cats.every((c) => c.items.length > 0), 'a category is empty');
	const named = (cat) => (cats.find((c) => c.name === cat) || { items: [] }).items;
	check(named('Rectangles').includes('Rectangle: Rounded Corners') && named('Block Arrows').includes('Arrow: Right'), 'the gallery lacks PowerPoint\'s names ("Rectangle: Rounded Corners", "Arrow: Right")');
	const all = cats.flatMap((c) => c.items);
	check(new Set(all).size === all.length, 'a shape is listed twice');
	const tiles = await page.locator(`${GALLERY} button[role=menuitem]`).evaluateAll((els) =>
		els.map((e) => ({ label: e.getAttribute('aria-label'), title: e.title, paths: e.querySelectorAll('svg path').length, box: e.getBoundingClientRect().toJSON(), bad: e.textContent.trim() !== '' })),
	);
	check(tiles.every((t) => t.label && t.title === t.label), 'a tile has no tooltip matching its name');
	// Catches: the ribbon's line-icon rule reaching the gallery: 5 px strokes that turn every shape into a blob.
	const fat = await page.evaluate((sel) => [...document.querySelectorAll(`${sel} .sgi svg path`)].filter((p) => getComputedStyle(p).vectorEffect !== 'none').length, GALLERY);
	check(fat === 0, `${fat} shape icons keep an unscaled stroke`);
	check(tiles.every((t) => t.paths > 0 && !t.bad), 'a tile has no icon drawn from geometry (or carries text)');
	const lines = await page.locator(`${GALLERY} [aria-label="Basic Shapes"] button`).evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().y)));
	const perRow = lines.filter((y) => y === lines[0]).length;
	check(perRow >= 6 && lines.some((y) => y > lines[0]), `Basic Shapes is not a grid: ${perRow} tiles on its first row`);
	check((await page.locator(`${GALLERY} [aria-label="Recently Used Shapes"]`).count()) === 0, 'Recently Used Shapes shows while nothing was used');

	// Keyboard: arrows move over the grid, Enter inserts.
	await activeIs(page, 'Line', 'the gallery opens on its first tile');
	await page.keyboard.press('ArrowRight');
	await activeIs(page, 'Arrow', 'ArrowRight from Line');
	// Down from the second tile of the Lines row lands on the second tile of the next row, and Up comes back.
	await page.keyboard.press('ArrowDown');
	await activeIs(page, 'Rectangle: Rounded Corners', 'ArrowDown from Arrow');
	await page.keyboard.press('ArrowUp');
	await activeIs(page, 'Arrow', 'ArrowUp back to Arrow');
	await page.keyboard.press('ArrowRight');
	await activeIs(page, 'Double Arrow', 'ArrowRight from Arrow');
	await page.keyboard.press('ArrowRight');
	await activeIs(page, 'Rectangle', 'ArrowRight into Rectangles');
	await page.keyboard.press('ArrowRight');
	await activeIs(page, 'Rectangle: Rounded Corners', 'ArrowRight');
	await page.keyboard.press('ArrowDown');
	await activeIs(page, 'Isosceles Triangle', 'ArrowDown into Basic Shapes');
	await page.keyboard.press('ArrowUp');
	await activeIs(page, 'Rectangle: Rounded Corners', 'ArrowUp');
	await page.keyboard.press('Escape');
	await expanded(page, SHAPES, false, 'Escape');
	// Office gives the keyboard back to the slide, not to the ribbon button.
	check(await page.evaluate(() => !!document.activeElement?.closest('nitro-pptx')), 'Escape did not give the keyboard back to the slide');

	const before = await slideXml(page);
	const shapesBefore = (before.match(/<p:sp>/g) || []).length;
	await page.locator(SHAPES).focus();
	await page.keyboard.press('Enter');
	await expanded(page, SHAPES, true, 'reopen');
	await activeIs(page, 'Line', 'reopened on the first tile');
	await page.keyboard.press('ArrowRight');
	await activeIs(page, 'Arrow', 'ArrowRight again to Arrow');
	await page.keyboard.press('ArrowRight');
	await activeIs(page, 'Double Arrow', 'ArrowRight again to Double Arrow');
	await page.keyboard.press('ArrowRight');
	await activeIs(page, 'Rectangle', 'ArrowRight again into Rectangles');
	await page.keyboard.press('ArrowRight');
	await activeIs(page, 'Rectangle: Rounded Corners', 'ArrowRight again');
	await page.keyboard.press('Enter');
	const placed = await waitState(page, 'Enter inserts the shape', () => slideXml(page), (x) => count(x, 'roundRect') === count(before, 'roundRect') + 1);
	check((placed.match(/<p:sp>/g) || []).length === shapesBefore + 1, 'Enter inserted more or fewer than one shape');
	await expanded(page, SHAPES, false, 'after Enter');
	await page.keyboard.press('Control+z');
	await waitState(page, 'one undo removes the shape', () => slideXml(page), (x) => count(x, 'roundRect') === count(before, 'roundRect') && (x.match(/<p:sp>/g) || []).length === shapesBefore);

	// Recently Used Shapes leads the gallery once something was inserted (this session), and is hidden before.
	await page.locator(SHAPES).click();
	await expanded(page, SHAPES, true, 'third open');
	await page.waitForFunction((s) => document.querySelectorAll(`${s} button[role=menuitem]`).length > 0, GALLERY, { timeout: TIMEOUT, polling: 'raf' });
	const again = await groups(page, GALLERY);
	check(again[0] && again[0].name === 'Recently Used Shapes' && JSON.stringify(again[0].items) === JSON.stringify(['Rectangle: Rounded Corners']), `Recently Used Shapes is ${JSON.stringify(again[0])}`);
	check(JSON.stringify(again.slice(1).map((c) => c.name)) === JSON.stringify(CATEGORIES), 'the categories changed after the first use');
	await page.keyboard.press('Escape');
	await expanded(page, SHAPES, false, 'Escape again');

	// ---- Font list: theme faces first, in their own faces ----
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
	const theme = (await savedPackage(page))['ppt/theme/theme1.xml']().toString('utf8');
	const face = (part) => new RegExp(`<a:${part}Font>\\s*<a:latin typeface="([^"]*)"`).exec(theme)?.[1];
	const major = face('major');
	const minor = face('minor');
	check(Boolean(major) && Boolean(minor), `the demo theme names no Headings or Body face (${major} / ${minor})`);

	await page.locator(`${FONT.replace('"]', '-options"]')}`).click();
	await page.waitForFunction((s) => !document.querySelector(s).hidden && document.querySelectorAll(`${s} button[role=menuitem]`).length > 0, FONT_LIST, { timeout: TIMEOUT, polling: 'raf' });
	let fonts = await groups(page, FONT_LIST);
	check(JSON.stringify(fonts.map((g) => g.name)) === JSON.stringify(['Theme Fonts', 'All Fonts']), `the font list's sections are ${JSON.stringify(fonts.map((g) => g.name))}, not Theme Fonts then All Fonts (no recent yet)`);
	check(JSON.stringify(fonts[0].items) === JSON.stringify([`${major} (Headings)`, `${minor} (Body)`]), `the theme entries are ${JSON.stringify(fonts[0].items)}, not "${major} (Headings)" and "${minor} (Body)"`);
	const allFonts = fonts[1].items;
	for (const f of ['Aptos', 'Arial', 'Calibri', 'Georgia', 'Verdana', 'Times New Roman', 'Segoe UI', 'Gill Sans MT']) check(allFonts.includes(f), `All Fonts lacks ${f}`);
	check(new Set(allFonts.map((f) => f.toLowerCase())).size === allFonts.length, 'All Fonts lists a face twice');
	check(JSON.stringify(allFonts) === JSON.stringify([...allFonts].sort((a, b) => a.localeCompare(b, 'en', { sensitivity: 'base' }))), 'All Fonts is not sorted');
	const familyOf = (label) => page.locator(`${FONT_LIST} [aria-label="${label}"]`).evaluate((e) => getComputedStyle(e).fontFamily.split(',')[0].trim().replace(/^["']|["']$/g, ''));
	check((await familyOf('Georgia')) === 'Georgia' && (await familyOf('Verdana')) === 'Verdana', 'a font entry is not drawn in its own face');
	check((await familyOf(`${major} (Headings)`)) === major, 'the Headings entry is not drawn in the theme face');
	await page.keyboard.press('Escape');
	await expanded(page, FONT.replace('"]', '-options"]'), false, 'Escape closes the font list');

	// ---- Typing filters and completes; Enter picks ----
	await page.locator(FONT).click();
	await page.keyboard.press('Control+a');
	await page.keyboard.type('ver');
	await page.waitForFunction(([s, i]) => !document.querySelector(s).hidden && document.querySelector(i).value === 'Verdana', [FONT_LIST, FONT], { timeout: TIMEOUT, polling: 'raf' }).catch(async () => {
		throw new Error(`typing "ver" left the box at ${JSON.stringify(await page.locator(FONT).inputValue())}, not the completed "Verdana"`);
	});
	fonts = await groups(page, FONT_LIST);
	check(fonts.length > 0 && fonts.every((g) => g.items.every((l) => l.toLowerCase().includes('ver'))), `the list was not filtered by "ver": ${JSON.stringify(fonts)}`);
	check(await page.evaluate((i) => document.activeElement === document.querySelector(i), FONT), 'typing moved focus out of the box');
	await page.keyboard.press('Enter');
	const verdana = await waitState(page, 'typed pick', () => slideXml(page), (x) => /<a:latin typeface="Verdana"/.test(spOf(x, SUB)));
	check(Boolean(verdana), 'Verdana was not saved');
	await page.waitForFunction(([s, w]) => document.querySelector(s)?.value === w, [FONT, 'Verdana'], { timeout: TIMEOUT, polling: 'raf' }).catch(() => failures.push('the box did not show Verdana after the pick'));

	// ---- A pick from the list: Recently Used Fonts now leads All Fonts; the selected text is drawn in the face ----
	await page.locator(`${FONT.replace('"]', '-options"]')}`).click();
	await page.waitForFunction((s) => !document.querySelector(s).hidden && document.querySelectorAll(`${s} button[role=menuitem]`).length > 0, FONT_LIST, { timeout: TIMEOUT, polling: 'raf' });
	fonts = await groups(page, FONT_LIST);
	check(JSON.stringify(fonts.map((g) => g.name)) === JSON.stringify(['Theme Fonts', 'Recently Used Fonts', 'All Fonts']), `the sections are ${JSON.stringify(fonts.map((g) => g.name))} after one pick`);
	check(JSON.stringify(fonts[1].items) === JSON.stringify(['Verdana']), `Recently Used Fonts is ${JSON.stringify(fonts[1].items)}`);
	await page.locator(`${FONT_LIST} [aria-label="Georgia"]`).click();
	await waitState(page, 'list pick', () => slideXml(page), (x) => /<a:latin typeface="Georgia"/.test(spOf(x, SUB)));
	await page.waitForFunction(([s, w]) => document.querySelector(s)?.value === w, [FONT, 'Georgia'], { timeout: TIMEOUT, polling: 'raf' }).catch(() => failures.push('the box did not show Georgia after the pick'));
	await page.waitForFunction(() => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const el = [...sr.querySelectorAll('[data-pptx-element]')][1];
		return [...el.querySelectorAll('*')].some((n) => n.textContent && getComputedStyle(n).fontFamily.includes('Georgia'));
	}, null, { timeout: TIMEOUT, polling: 'raf' }).catch(() => failures.push('the selected text is not drawn in Georgia after the pick'));

	// A theme entry stores the theme reference, as PowerPoint does (#1245): the text follows a later theme change. The box
	// shows the theme's face, the text is drawn in it, and the Headings entry is the current one when the list reopens.
	await page.locator(`${FONT.replace('"]', '-options"]')}`).click();
	await page.waitForFunction((s) => !document.querySelector(s).hidden && document.querySelectorAll(`${s} button[role=menuitem]`).length > 0, FONT_LIST, { timeout: TIMEOUT, polling: 'raf' });
	await page.locator(`${FONT_LIST} [aria-label="${major} (Headings)"]`).click();
	await waitState(page, 'theme pick', () => slideXml(page), (x) => /<a:latin typeface="\+mj-lt"/.test(spOf(x, SUB)));
	await page.waitForFunction(([i, m]) => document.querySelector(i).value === m, [FONT, major], { timeout: TIMEOUT, polling: 'raf' }).catch(async () => {
		failures.push(`the Font box shows "${await page.locator(FONT).inputValue()}" after the Headings pick, not "${major}"`);
	});
	await page.waitForFunction((m) => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const el = [...sr.querySelectorAll('[data-pptx-element]')][1];
		return [...el.querySelectorAll('*')].some((n) => n.textContent && getComputedStyle(n).fontFamily.includes(m));
	}, major, { timeout: TIMEOUT, polling: 'raf' }).catch(() => failures.push(`the selected text is not drawn in ${major} after the Headings pick`));
	await page.locator(`${FONT.replace('"]', '-options"]')}`).click();
	await page.waitForFunction((s) => !document.querySelector(s).hidden && document.querySelectorAll(`${s} button[role=menuitem]`).length > 0, FONT_LIST, { timeout: TIMEOUT, polling: 'raf' });
	const currentEntries = await page.locator(`${FONT_LIST} button[data-current]`).evaluateAll((bs) => bs.map((b) => b.getAttribute('aria-label')));
	check(JSON.stringify(currentEntries) === JSON.stringify([`${major} (Headings)`]), `the current entries after the Headings pick are ${JSON.stringify(currentEntries)}, not only "${major} (Headings)"`);
	await page.keyboard.press('Escape');

	check((await page.evaluate(() => window.__errors)).length === 0, `errors were raised: ${await page.evaluate(() => window.__errors.join('; '))}`);
	await context.close();
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'pptx shape and font gallery: ok');
process.exit(failures.length ? 1 : 0);
