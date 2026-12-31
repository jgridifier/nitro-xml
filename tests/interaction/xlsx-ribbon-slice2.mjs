// SPDX-License-Identifier: MIT
/**
 * xlsx Home ribbon, slice 2 (#1189): the Font and Font Size boxes, the split Paste button and the Fill menu, with a real
 * mouse and keyboard against the xlsx demo (Chromium). Every change is checked in the saved file, and each is one undo step.
 * Run: node tests/interaction/xlsx-ribbon-slice2.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: the Font boxes not following the selection, a picked or typed face or size not saved (or the theme-font link
 * keeping the old face), a size of 0, 410 or "abc" applied instead of refused (with a message and the box put back),
 * Paste's arrow offering a mode the editor cannot do or Values pasting formulas, Transpose pasting formulas, the face not
 * pasting, and Fill Down / Right / Up / Left not copying the right end, taking more than one undo step, or a Fill with
 * nothing to copy passing without a message.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const BTN = (cmd) => `.ox .rbn [data-testid="ribbon-command-${cmd}"]`;
const FONT = BTN('home.font-name');
const SIZE = BTN('home.font-size');

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const saved = async (page) => zipEntries(Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save()))));
const part = (z, name) => z[name]().toString('utf8');
/** The font record a cell points at in the saved file. */
const fontOf = async (page, ref) => {
	const z = await saved(page);
	const styles = part(z, 'xl/styles.xml');
	const s = new RegExp(`<c r="${ref}"(?: [^>]*?)? s="(\\d+)"`).exec(part(z, 'xl/worksheets/sheet1.xml'));
	if (!s) return null;
	const fonts = /<fonts [^>]*>([\s\S]*?)<\/fonts>/.exec(styles)[1].match(/<font>[\s\S]*?<\/font>|<font\/>/g);
	const xfs = /<cellXfs count="\d+">([\s\S]*?)<\/cellXfs>/.exec(styles)[1].match(/<xf [^>]*?(?:\/>|>[\s\S]*?<\/xf>)/g);
	return fonts[Number(/fontId="(\d+)"/.exec(xfs[Number(s[1])])[1])];
};
/** What the saved sheet holds in a cell: `null` when it has none, else its inner XML (`<f>` and `<v>`). */
const cellXml = async (page, ref) => {
	const sheet = part(await saved(page), 'xl/worksheets/sheet1.xml');
	const m = new RegExp(`<c r="${ref}"[^>]*?(?:/>|>([\\s\\S]*?)</c>)`).exec(sheet);
	return m ? m[1] ?? '' : null;
};
const waitSaved = (page, label, read, want) =>
	step(label, (async () => {
		const end = Date.now() + TIMEOUT;
		for (;;) {
			const v = await read();
			if (want(v)) return v;
			if (Date.now() > end) throw new Error(`the saved file never matched; last ${JSON.stringify(v)}`);
			await page.evaluate(() => new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res))));
		}
	})());
const waitFont = (page, ref, label, want) => waitSaved(page, label, () => fontOf(page, ref), (f) => !!f && want(f));
const waitCell = (page, ref, label, want) => waitSaved(page, label, () => cellXml(page, ref), want);
/** A cell that holds a value and no formula. */
const valueOf = (xml) => (xml && !/<f[ >]/.test(xml) ? (/<v>([^<]*)<\/v>/.exec(xml) || [])[1] ?? null : null);

const visible = (page, sel) => page.locator(sel).locator('visible=true').first();
const expanded = (page, sel, want, label) =>
	step(label, pollUntil(page, (s) => document.querySelector(s)?.getAttribute('aria-expanded'), sel, (v) => v === String(want), { timeout: TIMEOUT, label: `${label}: aria-expanded` }));
/** Select a cell or range. Rows past the sample's data are blank cells the grid scrolls to: the Name Box goes there. */
const selectCell = async (page, ref, to) => {
	const want = to ? `${ref}:${to}` : ref;
	if (Number(ref.slice(1)) > 45 || ref === 'A1') {
		await page.locator('.xfb-name').click();
		await page.keyboard.press('Control+a');
		await page.keyboard.type(want);
		await page.keyboard.press('Enter');
	} else {
		await page.getByTestId(`cell-${ref}`).click();
		if (to) await page.getByTestId(`cell-${to}`).click({ modifiers: ['Shift'] });
	}
	await step(`selection ${want}`, pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (s) => s === want, { timeout: TIMEOUT, label: `selection ${want}` }));
};
const put = (page, ref, text) =>
	inEl(page, 'xlsx', async (el, sr, a) => {
		const col = a.ref.charCodeAt(0) - 65;
		await el.document.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 0, row: Number(a.ref.slice(1)) - 1, col, text: a.text }));
	}, { ref, text });
/** What the arrow of Home > Paste lists, in Excel's order. */
const PASTES = ['Paste', 'Formulas', 'Formulas & Number Formatting', 'No Borders', 'Keep Source Column Widths', 'Transpose', 'Values', 'Values & Number Formatting', 'Values & Source Formatting', 'Formatting', 'Paste Link', 'Paste Special…'];
const boxValue = (page, sel) => visible(page, sel).inputValue();
const waitBox = (page, sel, want, label) =>
	step(label, pollUntil(page, (s) => [...document.querySelectorAll(s)].find((n) => n.offsetParent)?.value, sel, (v) => v === want, { timeout: TIMEOUT, label }));
const errorCount = (page) => page.evaluate(() => window.__errors.length);
const waitErrors = (page, before, label) => step(label, pollUntil(page, () => window.__errors.length, null, (n) => n > before, { timeout: TIMEOUT, label }));
/** Wait for a `nitro-error` event past `before` whose code is `code` (the host's coded report). */
const waitNitroError = (page, before, code, label) =>
	step(`${label}: nitro-error ${code}`, pollUntil(page, (b) => window.__nitroErrors.slice(b), before, (list) => list.includes(code), { timeout: TIMEOUT, label: `${label} nitro-error` }));
/** No refusal message box is open (checked after the error has been reported, when a box would already be up). */
const noRefusalBox = async (page, label) =>
	check(await page.evaluate(() => !document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="home-refusal"]')), `${label} opened a message box`);
/** The refusal box: wait for its text, return it, press OK and wait for it to go. */
const dismissRefusal = async (page, label) => {
	const text = await step(`${label}: a message box`, pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="home-refusal-message"]')?.textContent ?? '', null, (t) => t.length > 0, { timeout: TIMEOUT, label: `${label} message` }));
	await page.getByTestId('home-refusal-ok').click();
	await step(`${label}: the box closes`, pollUntil(page, () => !document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="home-refusal"]'), null, (v) => v, { timeout: TIMEOUT, label: `${label} closes` }));
	return text;
};
const pickFromList = async (page, cmd, name) => {
	const arrow = BTN(`${cmd}-options`);
	await visible(page, arrow).click();
	await expanded(page, arrow, true, `${name} list opens`);
	await page.getByRole('menuitem', { name, exact: true }).click();
	await expanded(page, arrow, false, `${name} list closes`);
};
const menuItem = async (page, button, name) => {
	await visible(page, button).click();
	await expanded(page, button, true, `${name} menu opens`);
	return page.getByRole('menuitem', { name, exact: true });
};
const undo = (page) => page.keyboard.press('Control+z');

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
	const page = await context.newPage();
	await page.goto(`${server.url}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c'));
	}, null, { timeout: 60_000, polling: 'raf' });
	await page.evaluate(() => {
		window.__errors = [];
		window.__nitroErrors = [];
		document.querySelector('nitro-xlsx').addEventListener('nitro-error', (e) => window.__nitroErrors.push(e.detail && e.detail.code));
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push((e.detail && e.detail.code) || (e.detail && e.detail.message)));
	});
	check((await visible(page, FONT).getAttribute('role')) === 'combobox', 'the Font box is not a combobox');
	check((await visible(page, SIZE).getAttribute('role')) === 'combobox', 'the Font Size box is not a combobox');

	// ---- Font and Font Size boxes ----
	// Catches: the boxes keeping the previous cell's font after a selection change.
	await selectCell(page, 'M16');
	const plainName = await waitBox(page, FONT, await boxValue(page, FONT), 'font box').then(() => boxValue(page, FONT));
	const plainSize = await boxValue(page, SIZE);
	check(plainName !== '' && /^\d+(\.\d+)?$/.test(plainSize), `the boxes show "${plainName}" / "${plainSize}" for a plain cell`);
	await selectCell(page, 'M14');

	// Catches: a picked face not saved, or saved next to the old theme-font link so Excel still shows the theme font.
	await pickFromList(page, 'home.font-name', 'Verdana');
	const named = await waitFont(page, 'M14', 'a picked face is saved', (f) => /<name val="Verdana"\/>/.test(f));
	check(!/<scheme /.test(named), 'the picked face kept the theme-font link (scheme)');
	await waitBox(page, FONT, 'Verdana', 'the box shows the picked face');

	// Catches: a typed size not applied, or taking more than one undo step.
	await visible(page, SIZE).click();
	await page.keyboard.type('18');
	await page.keyboard.press('Enter');
	await waitFont(page, 'M14', 'a typed size is saved', (f) => /<sz val="18"\/>/.test(f));
	await waitBox(page, SIZE, '18', 'the box shows the typed size');
	await undo(page);
	await waitFont(page, 'M14', 'one undo takes only the size back', (f) => new RegExp(`<sz val="${plainSize}"/>`).test(f) && /<name val="Verdana"\/>/.test(f));
	await waitBox(page, SIZE, plainSize, 'the box follows the undo');

	// Catches: the boxes not following the selection (a cell that was not changed must show its own font).
	await selectCell(page, 'M15');
	await waitBox(page, FONT, plainName, 'M15 shows its own face');
	await selectCell(page, 'M14');
	await waitBox(page, FONT, 'Verdana', 'M14 shows Verdana again');

	// Catches: a size outside 1 to 409 or not a number applied, no message shown, or the box left on the bad text.
	const before = (await fontOf(page, 'M14')) ?? '';
	for (const bad of ['0', '410', 'abc']) {
		const errors = await errorCount(page);
		await visible(page, SIZE).click();
		await page.keyboard.type(bad);
		await page.keyboard.press('Enter');
		await waitErrors(page, errors, `a size of "${bad}" raises an error`);
		const said = await dismissRefusal(page, `size ${bad}`);
		check(/1 to 409/.test(said), `the size refusal says "${said}"`);
		await waitBox(page, SIZE, plainSize, `the box reverts after "${bad}"`);
		check((await fontOf(page, 'M14')) === before, `a size of "${bad}" changed the saved font`);
	}
	check((await errorCount(page)) > 0 && (await page.evaluate(() => window.__errors.every((c) => c === 'font_size_invalid'))), 'a refused size raised an error other than font_size_invalid');

	// ---- Split Paste ----
	// Catches: the arrow missing one of Excel's ways to paste.
	await put(page, 'M52', '5');
	await put(page, 'N52', '=M52*2');
	await selectCell(page, 'M52', 'N52');
	await visible(page, BTN('copy')).click();
	await visible(page, BTN('paste-options')).click();
	await expanded(page, BTN('paste-options'), true, 'the Paste arrow opens');
	const names = await page.getByRole('menuitem').evaluateAll((n) => n.filter((x) => x.offsetParent).map((x) => x.textContent.trim()));
	check(JSON.stringify(names) === JSON.stringify(PASTES), `the Paste arrow lists ${JSON.stringify(names)}`);
	await page.keyboard.press('Escape');
	await expanded(page, BTN('paste-options'), false, 'the Paste arrow closes');

	// Catches: Values writing the copied formula instead of its value.
	await selectCell(page, 'M54');
	await (await menuItem(page, BTN('paste-options'), 'Values')).click();
	await waitCell(page, 'N54', 'Values pastes the value', (x) => valueOf(x) === '10');
	check(valueOf(await cellXml(page, 'M54')) === '5', 'Values did not paste the first cell');

	// Catches: Formulas losing the relative shift of the copied references.
	await selectCell(page, 'M56');
	await (await menuItem(page, BTN('paste-options'), 'Formulas')).click();
	await waitCell(page, 'N56', 'Formulas pastes the formula shifted', (x) => /<f>M56\*2<\/f>/.test(x ?? ''));

	// Catches: the face button doing nothing (or opening the menu) instead of pasting.
	await selectCell(page, 'M58');
	await visible(page, BTN('home.paste')).click();
	await waitCell(page, 'N58', 'the Paste face pastes the formula', (x) => /<f>M58\*2<\/f>/.test(x ?? ''));

	// Catches: Transpose pasting formulas whose references point at the wrong cells: the cell on the left is now the one above.
	await selectCell(page, 'M60');
	await (await menuItem(page, BTN('paste-options'), 'Transpose')).click();
	await waitCell(page, 'M61', 'Transpose turns the formula with its cells', (x) => /<f>M60\*2<\/f>/.test(x ?? ''));
	check((await cellXml(page, 'N60')) === null, 'Transpose of formulas did not turn a row into a column');

	// Catches: Transpose not swapping rows and columns, or taking more than one undo step.
	await put(page, 'M62', '1');
	await put(page, 'N62', '2');
	await selectCell(page, 'M62', 'N62');
	await visible(page, BTN('copy')).click();
	await selectCell(page, 'M64');
	await (await menuItem(page, BTN('paste-options'), 'Transpose')).click();
	await waitCell(page, 'M65', 'Transpose writes the second value below', (x) => valueOf(x) === '2');
	check(valueOf(await cellXml(page, 'M64')) === '1' && (await cellXml(page, 'N64')) === null, 'Transpose did not turn a row into a column');
	await undo(page);
	await waitCell(page, 'M65', 'one undo takes the whole Transpose back', (x) => x === null);
	check((await cellXml(page, 'M64')) === null, 'undo left the first Transpose cell behind');

	// ---- Fill menu ----
	const FILL = BTN('fill');
	check((await visible(page, FILL).getAttribute('aria-haspopup')) === 'menu', 'Fill is not a menu');
	await visible(page, FILL).click();
	await expanded(page, FILL, true, 'the Fill menu opens');
	const fills = await page.getByRole('menuitem').evaluateAll((n) => n.filter((x) => x.offsetParent).map((x) => x.textContent.trim()));
	check(JSON.stringify(fills) === JSON.stringify(['Down', 'Right', 'Up', 'Left', 'Series...']), `the Fill menu lists ${JSON.stringify(fills)} (Series... opens the Series dialog, #1194)`);
	await page.keyboard.press('Escape');
	await expanded(page, FILL, false, 'the Fill menu closes');

	// Catches: Fill Down copying the wrong end, or taking more than one undo step.
	await put(page, 'O52', '7');
	await selectCell(page, 'O52', 'O54');
	await (await menuItem(page, FILL, 'Down')).click();
	await waitCell(page, 'O54', 'Fill Down fills the last cell', (x) => valueOf(x) === '7');
	check(valueOf(await cellXml(page, 'O53')) === '7', 'Fill Down left a gap');
	await undo(page);
	await waitCell(page, 'O54', 'one undo takes all of Fill Down back', (x) => x === null);
	check((await cellXml(page, 'O53')) === null, 'undo left a filled cell behind');

	// Catches: Fill Up copying the top cell (it copies the bottom one upward).
	await put(page, 'O59', '9');
	await selectCell(page, 'O57', 'O59');
	await (await menuItem(page, FILL, 'Up')).click();
	await waitCell(page, 'O57', 'Fill Up fills the first cell', (x) => valueOf(x) === '9');
	check(valueOf(await cellXml(page, 'O58')) === '9', 'Fill Up left a gap');
	await undo(page);
	await waitCell(page, 'O57', 'one undo takes all of Fill Up back', (x) => x === null);

	// Catches: Fill Right copying the right end, or Fill Left the left end.
	await put(page, 'K52', '4');
	await selectCell(page, 'K52', 'L52');
	await (await menuItem(page, FILL, 'Right')).click();
	await waitCell(page, 'L52', 'Fill Right fills the second cell', (x) => valueOf(x) === '4');
	await put(page, 'L56', '6');
	await selectCell(page, 'K56', 'L56');
	await (await menuItem(page, FILL, 'Left')).click();
	await waitCell(page, 'K56', 'Fill Left fills the first cell', (x) => valueOf(x) === '6');
	await undo(page);
	await waitCell(page, 'K56', 'one undo takes Fill Left back', (x) => x === null);
	check(valueOf(await cellXml(page, 'L56')) === '6', 'undo of Fill Left removed the cell it copied from');

	// Catches: Fill on a cell with nothing above it passing silently (no error, no message).
	await selectCell(page, 'A1');
	const nothing = await errorCount(page);
	const nitroBefore = await page.evaluate(() => window.__nitroErrors.length);
	await (await menuItem(page, FILL, 'Down')).click();
	await waitErrors(page, nothing, 'Fill Down on A1 raises an error');
	await waitNitroError(page, nitroBefore, 'fill_nothing', 'Fill Down on A1');
	check(await page.evaluate(() => window.__errors.at(-1) === 'fill_nothing'), 'the Fill refusal did not carry the fill_nothing code');
	await noRefusalBox(page, 'Fill Down on A1');

	// Catches: Ctrl+D and Ctrl+R with nothing to fill doing nothing (the shortcut path dropped the refusal), or opening a
	// modal for a stray keystroke (Excel shows none: the host gets the coded nitro-error and that is all).
	for (const key of ['Control+d', 'Control+r']) {
		await selectCell(page, 'A1');
		const seen = await errorCount(page);
		const seenNitro = await page.evaluate(() => window.__nitroErrors.length);
		await page.keyboard.press(key);
		await waitErrors(page, seen, `${key} on A1 raises an error`);
		await waitNitroError(page, seenNitro, 'fill_nothing', key);
		await noRefusalBox(page, key);
	}
	await context.close();
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'xlsx ribbon slice 2: ok');
process.exit(failures.length ? 1 : 0);
