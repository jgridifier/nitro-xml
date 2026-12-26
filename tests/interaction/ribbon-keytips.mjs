// SPDX-License-Identifier: MIT
/**
 * Alt KeyTips on the Excel and PowerPoint ribbon (#1262 slice G, #1285): a lone Alt shows a badge on every tab, a tab's letter
 * selects it and badges its controls, a control's letters run it as a click would (B opens Borders, 1 bolds, FC opens Font
 * Color, SH opens Shapes), multi-letter tips narrow as they are typed, an unmatched key does nothing, Esc steps back one level,
 * and a click or Alt again ends the mode. A menu that a tip opens badges its entries, and their letters run them (Alt H O I fits the
 * column), submenus included; right-click menus take letters too (Shift+F10, C copies). Esc out of a menu, or a command run
 * with the mouse, leaves the keyboard with the sheet. Alt combined with another key (Alt+F1, Alt+Down, Alt+Enter in a cell) keeps its own
 * job and shows no badges, and while a cell is being edited the letters go to KeyTips, not the cell.
 * Real keyboard and mouse against the xlsx and pptx demos (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: bun tests/interaction/ribbon-keytips.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, trackErrors, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const COL = 14; // column O
const FIRST_ROW = 4;

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

/** Poll `fn` (node side, may be async) until it returns something truthy; the label names what never happened. */
const until = async (label, fn, diag = null) => {
	for (const deadline = Date.now() + TIMEOUT; ; ) {
		const v = await fn();
		if (v) return v;
		if (Date.now() >= deadline) throw new Error(`${label}: not met within ${TIMEOUT} ms${diag ? `; last seen ${JSON.stringify(await diag())}` : ''}`);
		await new Promise((r) => setTimeout(r, 50)); // poll interval, as pollUntil
	}
};

// ---- what the ribbon shows (read from the page, never assumed) ----
const visibleTips = (page) => page.evaluate(() => [...document.querySelectorAll('.ox [data-testid="keytip-badge"]:not([hidden])')].map((b) => b.dataset.tip));
const hiddenTips = (page) => page.evaluate(() => [...document.querySelectorAll('.ox [data-testid="keytip-badge"][hidden]')].map((b) => b.dataset.tip));
const mode = (page) => page.evaluate(() => document.querySelector('.ox').dataset.keytips || '');
const waitMode = (page, want) => until(`KeyTips mode ${JSON.stringify(want)}`, async () => (await mode(page)) === want, () => mode(page));
const waitTips = (page, label, pred) => until(label, async () => pred(await visibleTips(page)), () => visibleTips(page));
const has = (...want) => (tips) => want.every((t) => tips.includes(t));
const press = (page, ...keys) => keys.reduce((p, k) => p.then(() => page.keyboard.press(k)), Promise.resolve());

const menuOpen = (page) => page.locator('.ox .dm:not([hidden])');
const focusedId = (page) => page.evaluate(() => document.activeElement?.dataset?.testid || '');

// ---- xlsx ----
const ready = (page) =>
	page.waitForFunction(
		() => {
			const el = document.querySelector('nitro-xlsx');
			return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c'));
		},
		null,
		{ timeout: 60_000, polling: 'raf' },
	);
const openXlsx = async (page, base) => {
	await trackErrors(page);
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	for (let i = 0; i < 6; i++) {
		await inEl(page, 'xlsx', (el, sr, s) => el.document.applyEdit(JSON.stringify(s)), { command: 'setCellInput', sheet: 0, row: FIRST_ROW + i, col: COL, text: String(i + 1) });
	}
	await step('the seeded numbers paint', page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-O10"]')?.textContent.trim() === '6', null, { timeout: TIMEOUT, polling: 'raf' }));
	await step('the ribbon is built', page.waitForFunction(() => !!document.querySelector('.ox [data-testid="ribbon-command-home.bold"]'), null, { timeout: TIMEOUT, polling: 'raf' }));
};
const waitSelection = (page, want) => pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? '', null, (s) => s === want, { timeout: TIMEOUT, label: `selection ${want}` });
const gridFocus = () => {
	const el = document.querySelector('nitro-xlsx');
	const a = el.shadowRoot.activeElement || document.activeElement;
	return !!a && !a.closest('.nx-cs-trap') && (a === el || el.contains(a) || el.shadowRoot.contains(a));
};
const selectCell = async (page, ref) => {
	await page.getByTestId(`cell-${ref}`).click();
	await waitSelection(page, ref);
	await step('focus returns to the grid', page.waitForFunction(gridFocus, null, { timeout: TIMEOUT, polling: 'raf' }));
};
const saved = async (page) => Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save())));
/** Whether the saved cell's style has a bold font (cell -> cellXfs -> fonts). */
const cellIsBold = async (page, ref) => {
	const z = zipEntries(await saved(page));
	const sheet = z['xl/worksheets/sheet1.xml']().toString('utf8');
	const styles = z['xl/styles.xml']().toString('utf8');
	const s = Number(new RegExp(`<c [^>]*r="${ref}"[^>]*?\\bs="(\\d+)"`).exec(sheet)?.[1] ?? 0);
	const xfs = [...(/<cellXfs[^>]*>([\s\S]*?)<\/cellXfs>/.exec(styles)?.[1] ?? '').matchAll(/<xf\b[^>]*?(?:\/>|>[\s\S]*?<\/xf>)/g)].map((m) => m[0]);
	const fontId = Number(/fontId="(\d+)"/.exec(xfs[s] ?? '')?.[1] ?? 0);
	const fonts = [...(/<fonts[^>]*>([\s\S]*?)<\/fonts>/.exec(styles)?.[1] ?? '').matchAll(/<font\b[^>]*?(?:\/>|>[\s\S]*?<\/font>)/g)].map((m) => m[0]);
	return /<b\/>|<b val="1"\/>/.test(fonts[fontId] ?? '');
};
/** Whether the saved cell's style has a top border (cell -> cellXfs -> borders). */
const cellHasTopBorder = async (page, ref) => {
	const z = zipEntries(await saved(page));
	const styles = z['xl/styles.xml']().toString('utf8');
	const s = Number(new RegExp(`<c [^>]*r="${ref}"[^>]*?\\bs="(\\d+)"`).exec(z['xl/worksheets/sheet1.xml']().toString('utf8'))?.[1] ?? 0);
	const xfs = [...(/<cellXfs[^>]*>([\s\S]*?)<\/cellXfs>/.exec(styles)?.[1] ?? '').matchAll(/<xf\b[^>]*?(?:\/>|>[\s\S]*?<\/xf>)/g)].map((m) => m[0]);
	const borders = [...(/<borders[^>]*>([\s\S]*?)<\/borders>/.exec(styles)?.[1] ?? '').matchAll(/<border\b[^>]*?(?:\/>|>[\s\S]*?<\/border>)/g)].map((m) => m[0]);
	return /<top style="/.test(borders[Number(/borderId="(\d+)"/.exec(xfs[s] ?? '')?.[1] ?? 0)] ?? '');
};
const errorsSeen = (page) => page.evaluate(() => window.__nxErrs.slice());
const editorText = (page) => inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-edit')].map((e) => e.textContent).join('|'));

// ---- pptx ----
const SLIDE = 'ppt/slides/slide2.xml';
const BODY_NAME = 'TextBox 13'; // the third card body, shape 12 of slide 2
const openPptx = async (page, base) => {
	await trackErrors(page);
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step('viewer ready', page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return !!(e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]'));
	}, null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('.ox .pl > button').nth(1).click();
	await step('slide 2 painted', page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-element-id$="slide2.xml-shape-12"]'), null, { timeout: TIMEOUT, polling: 'raf' }));
	await step('the ribbon is built', page.waitForFunction(() => document.querySelectorAll('.ox [role=tab]').length >= 4, null, { timeout: TIMEOUT, polling: 'raf' }));
};
/** Select the card body by a click on its left edge band (selects the shape without entering its text). */
const selectBody = async (page) => {
	const at = await page.evaluate(() => {
		const r = document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-element-id$="slide2.xml-shape-12"]').getBoundingClientRect();
		return { x: r.x + 3, y: r.y + 40 };
	});
	await page.mouse.click(at.x, at.y);
	await step('the shape is selected', page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === 1, null, { timeout: TIMEOUT, polling: 'raf' }));
	if (await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxEditing())) {
		await page.keyboard.press('Escape');
		await step('selected, not edited', page.waitForFunction(() => !document.querySelector('nitro-pptx')._nxPptxEditing(), null, { timeout: TIMEOUT, polling: 'raf' }));
	}
	await step('shape commands enabled', page.waitForFunction(() => !document.querySelector('.ox [data-testid="ribbon-command-home.bold"]').disabled, null, { timeout: TIMEOUT, polling: 'raf' }));
};
const bodyXml = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	const xml = zipEntries(bytes)[SLIDE]().toString('utf8');
	const sp = xml.split('<p:sp>').find((s) => s.includes(`name="${BODY_NAME}"`)) || '';
	return sp.slice(0, sp.indexOf('</p:sp>'));
};

const CHECKS = [
	{
		id: 'xlsx.keytips.alt-badges-the-tabs-letters-narrow-and-esc-steps-back-one-level',
		// Catches: Alt alone showing nothing (or only on keydown, so Alt+F1 would flash badges); a tab letter that does not select
		// its tab or badge its controls; F leaving every control's badge up instead of narrowing to F-tips; Esc that skips a level
		// or ends KeyTips at once; and badges left behind after the last Esc.
		fn: async (page) => {
			await selectCell(page, 'O5');
			await page.keyboard.press('Alt');
			await waitMode(page, 'tabs');
			await waitTips(page, 'tab badges for File, Home, Insert, Formulas, Data, Review and View', has('F', 'H', 'N', 'M', 'A', 'R', 'W'));
			await press(page, 'h');
			await waitMode(page, 'controls');
			await waitTips(page, 'Home badges: Paste, Bold, Borders, Font, Font Color', has('V', '1', '2', '3', 'B', 'FF', 'FS', 'FC', 'AL', 'N'));
			if ((await page.locator('.ox [role=tab][data-t=Home]').getAttribute('aria-selected')) !== 'true') return 'H did not select the Home tab';
			await press(page, 'f');
			await waitTips(page, 'narrowed to the F tips', (t) => t.length > 0 && t.every((x) => x.startsWith('F')));
			if (!(await hiddenTips(page)).includes('B')) return `the B badge did not hide while F was typed (hidden: ${await hiddenTips(page)})`;
			await press(page, 'Escape');
			await waitTips(page, 'Esc clears the typed letter and the Home badges are back', has('B', '1', 'FC'));
			if ((await mode(page)) !== 'controls') return `the first Esc left ${await mode(page)}, not the control tips`;
			await press(page, 'Escape');
			await waitMode(page, 'tabs');
			await waitTips(page, 'the second Esc is back at the tab badges', has('H', 'N', 'W'));
			await press(page, 'Escape');
			await waitMode(page, '');
			if ((await visibleTips(page)).length) return 'badges stayed after the last Esc';
			return null;
		},
	},
	{
		id: 'xlsx.keytips.b-opens-borders-and-an-unmatched-key-does-nothing',
		// Catches: a control tip that does not run the control (B must open the Borders menu with the arrow keys on its first
		// item); an unmatched letter that ends the mode or goes to the grid; and Alt pressed again leaving the badges up.
		fn: async (page) => {
			await selectCell(page, 'O5');
			await press(page, 'Alt', 'h', '!');
			await waitTips(page, 'Home badges', has('B'));
			if ((await mode(page)) !== 'controls') return `an unmatched key left ${await mode(page)}`;
			await press(page, 'b');
			await step('the Borders menu opens', menuOpen(page).locator('[data-testid="ribbon-command-home.border-bottom"]').waitFor({ state: 'visible', timeout: TIMEOUT }));
			await waitMode(page, 'menu');
			await until('focus is on the first Borders item', async () => (await focusedId(page)) === 'ribbon-command-home.border-bottom', () => focusedId(page));
			await press(page, 'ArrowDown');
			await until('ArrowDown moves to the next item', async () => (await focusedId(page)) === 'ribbon-command-home.border-top', () => focusedId(page));
			await press(page, 'Escape');
			await until('Esc closes the menu', async () => (await menuOpen(page).count()) === 0);
			await waitMode(page, '');
			await selectCell(page, 'O5');
			await press(page, 'Alt');
			await waitMode(page, 'tabs');
			await press(page, 'Alt');
			await waitMode(page, '');
			if ((await visibleTips(page)).length) return 'Alt again left badges up';
			return null;
		},
	},
	{
		id: 'xlsx.keytips.alt-h-1-bolds-the-selected-cell',
		// Catches: the 1 tip running a different command or nothing; a KeyTip command that bypasses the engine (the saved cell
		// stays plain); and a bold that is not one undo step.
		fn: async (page) => {
			await selectCell(page, 'O5');
			if (await cellIsBold(page, 'O5')) return 'O5 starts bold';
			await press(page, 'Alt', 'h', '1');
			await until('Bold reads as pressed', async () => (await page.getByTestId('ribbon-command-home.bold').locator('visible=true').getAttribute('aria-pressed')) === 'true');
			await until('the saved cell has a bold font', () => cellIsBold(page, 'O5'));
			await waitMode(page, '');
			await press(page, 'Control+z');
			await until('one Ctrl+Z takes the bold back', async () => !(await cellIsBold(page, 'O5')));
			return null;
		},
	},
	{
		id: 'xlsx.keytips.a-command-run-with-focus-nowhere-hands-the-keyboard-to-the-grid',
		// Catches: Alt, H, 1 on a page where nothing has focus yet bolding the cell but leaving the keyboard nowhere, so the next
		// arrow key or letter is lost.
		fn: async (page) => {
			await selectCell(page, 'O5');
			await page.evaluate(() => {
				document.activeElement?.blur();
				document.querySelector('nitro-xlsx').shadowRoot.activeElement?.blur();
			});
			await until('nothing has focus', () => page.evaluate(() => document.activeElement === document.body));
			await press(page, 'Alt', 'h', '1');
			await waitMode(page, '');
			await step('the grid has the keyboard', page.waitForFunction(gridFocus, null, { timeout: TIMEOUT, polling: 'raf' }));
			await press(page, 'ArrowDown');
			await waitSelection(page, 'O6');
			return null;
		},
	},
	{
		id: 'xlsx.keytips.alt-h-fc-opens-font-color',
		// Catches: a two-letter tip whose second letter is lost (F alone running something), and FC opening nothing.
		fn: async (page) => {
			await selectCell(page, 'O5');
			await press(page, 'Alt', 'h', 'f');
			await waitTips(page, 'only F tips are showing', (t) => t.length > 0 && t.every((x) => x.startsWith('F')) && t.includes('FC'));
			if (await page.getByTestId('color-menu').isVisible()) return 'F alone opened a colour menu';
			await press(page, 'c');
			await step('the Font Color menu opens', page.getByTestId('color-menu').waitFor({ state: 'visible', timeout: TIMEOUT }));
			// Swatches have no letter, as in Excel; More Colors has.
			await waitMode(page, 'menu');
			await waitTips(page, 'the menu\'s own entries have badges', has('M'));
			return null;
		},
	},
	{
		id: 'xlsx.keytips.menu-entries-have-letters-that-run-them',
		// Catches: Alt H B, Alt H O and Alt W F opening menus in which every letter does nothing (or reaches the cell), entries
		// with no badge, a submenu (Hide & Unhide) that takes no letters, and the keyboard not back on the sheet afterwards.
		fn: async (page) => {
			const focus = () => step('the grid has the keyboard', page.waitForFunction(gridFocus, null, { timeout: TIMEOUT, polling: 'raf' }));
			const width = () => page.locator('nitro-xlsx .xg-hdr-col .xg-hd[data-index="14"]').evaluate((n) => n.getBoundingClientRect().width);
			await selectCell(page, 'O5');
			// The header is drawn again as the selection moves: read it once it has a width.
			const before = await until('column O has a width', width, width);
			await press(page, 'Alt', 'h', 'o');
			await waitTips(page, 'the Format menu has badges', has('H', 'A', 'W', 'I', 'U', 'E'));
			await press(page, 'i');
			await until('Alt H O I fits column O to its one digit', async () => (await width()) < before, async () => ({ before, now: await width() }));
			await waitMode(page, '');
			await focus();
			await press(page, 'Alt', 'h', 'b');
			await waitTips(page, 'the Borders menu has badges', has('O', 'P', 'N', 'A'));
			await press(page, 'p');
			await until('Alt H B P gives the saved cell a top border', () => cellHasTopBorder(page, 'O5'));
			await focus();
			await press(page, 'Alt', 'h', 'o', 'u');
			await waitTips(page, 'the Hide & Unhide submenu has its own badges', (t) => has('R', 'C', 'S', 'O')(t) && !t.includes('W'));
			await press(page, 'c');
			const header = (col) => page.locator(`nitro-xlsx .xg-hdr-col .xg-hd[data-index="${col}"]`).count();
			await until('Alt H O U C hides column O, not its neighbours', async () => (await header(14)) === 0 && (await header(13)) === 1);
			await selectCell(page, 'C4');
			await press(page, 'Alt', 'w', 'f');
			await waitTips(page, 'the Freeze Panes menu has badges', has('F', 'R', 'C'));
			await press(page, 'f');
			await until('Alt W F F freezes the saved sheet above and left of C4', async () => /<pane\b[^>]*topLeftCell="C4"[^>]*>/.test(zipEntries(await saved(page))['xl/worksheets/sheet1.xml']().toString('utf8')));
			await focus();
			if (await editorText(page)) return `a letter reached the cell (${await editorText(page)})`;
			if ((await errorsSeen(page)).length) return `page errors ${JSON.stringify(await errorsSeen(page))}`;
			return null;
		},
	},
	{
		id: 'xlsx.keytips.shift-f10-c-copies',
		// Catches: a letter in the right-click menu doing nothing, so Shift+F10, C, Enter ran the first row, Cut; and a letter that
		// several rows share running one of them.
		fn: async (page) => {
			const menu = page.locator('nitro-xlsx .nx-cx[role=menu]');
			const row = () => inEl(page, 'xlsx', (el, sr) => sr.activeElement?.textContent || '');
			const openCellMenu = async () => {
				await press(page, 'Shift+F10');
				await step('the cell menu opens', menu.first().waitFor({ state: 'visible', timeout: TIMEOUT }));
				await until('focus is in the menu', async () => (await row()) === 'Cut', row);
			};
			await selectCell(page, 'O7');
			await openCellMenu();
			await press(page, 'c');
			await step('the menu closes', menu.waitFor({ state: 'detached', timeout: TIMEOUT }));
			await until('the editor holds the copied cells', () => inEl(page, 'xlsx', (el) => !!el._nxpHoldsCells()));
			await selectCell(page, 'P7');
			await page.getByTestId('ribbon-command-home.paste').locator('visible=true').click();
			await step('Paste writes the copy', page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-P7"]')?.textContent.trim() === '3', null, { timeout: TIMEOUT, polling: 'raf' }));
			if ((await page.getByTestId('cell-O7').textContent()).trim() !== '3') return 'O7 was cut, not copied';
			await selectCell(page, 'O8');
			await openCellMenu();
			await press(page, 'n');
			await until('N goes to Clear Contents', async () => (await row()) === 'Clear Contents', row);
			await press(page, 'n');
			await until('N again goes to Insert Note', async () => (await row()) === 'Insert Note', row);
			await press(page, 'Escape');
			await step('Esc closes the menu', menu.waitFor({ state: 'detached', timeout: TIMEOUT }));
			await step('the grid has the keyboard', page.waitForFunction(gridFocus, null, { timeout: TIMEOUT, polling: 'raf' }));
			if ((await page.getByTestId('cell-O8').textContent()).trim() !== '4') return 'a shared letter cleared O8';
			return null;
		},
	},
	{
		id: 'xlsx.keytips.esc-out-of-a-menu-then-typing-goes-into-the-cell',
		// Catches: Esc leaving the focus on the ribbon button (or the sheet tab), so arrows and typing are lost until the sheet is
		// clicked: from a menu, a gallery, a colour menu and the File menu opened with the mouse, a menu reached by key tips, a
		// ribbon control reached with Tab, and the sheet tab's right-click menu. And a toggle that the mouse left the focus on.
		fn: async (page) => {
			const id = (x) => page.getByTestId(`ribbon-command-${x}`).locator('visible=true');
			const openMenus = page.locator('.ox .dm:not([hidden]), .ox .fm:not([hidden]), .ox .shm');
			const ways = [
				['Borders by mouse', () => id('borders-menu').click()],
				['Font Color by mouse', () => id('home.font-color-options').click()],
				['Format as Table by mouse', () => id('home.format-as-table').click()],
				['Conditional Formatting by mouse', () => id('conditional-formatting').click()],
				['File by mouse', () => page.locator('.ox .tabs .file').click()],
				['a sheet tab by right-click', () => page.locator('.ox .sheets [role=tab]').first().click({ button: 'right' })],
				['Sort & Filter by key tips', () => press(page, 'Alt', 'h', 's')],
			];
			for (const [name, open] of ways) {
				await selectCell(page, 'O5');
				await open();
				await step(`${name} opens`, openMenus.first().waitFor({ state: 'visible', timeout: TIMEOUT }));
				await until(`${name}: focus is in the menu`, () => page.evaluate(() => !!document.activeElement?.closest('[role=menu]')));
				await press(page, 'Escape');
				await until(`${name}: Esc closes it`, async () => (await openMenus.count()) === 0);
				await page.keyboard.type('x');
				await until(`${name}: typing after Esc goes into the cell`, async () => (await editorText(page)) === 'x', () => editorText(page));
				await press(page, 'Escape');
				await until(`${name}: the cell edit ends`, async () => (await editorText(page)) === '');
			}
			await id('home.bold').focus();
			await press(page, 'Escape');
			await step('Esc on a ribbon button gives the grid the keyboard', page.waitForFunction(gridFocus, null, { timeout: TIMEOUT, polling: 'raf' }));
			await id('home.bold').click();
			await press(page, 'ArrowDown');
			await waitSelection(page, 'O6');
			return null;
		},
	},
	{
		id: 'xlsx.keytips.alt-with-another-key-keeps-its-job-and-shows-no-badges',
		// Catches: KeyTips armed on Alt keydown (badges flashing, or Alt+F1 / Alt+Down / Alt+Enter swallowed or shown as KeyTips).
		fn: async (page) => {
			const none = async (what) => {
				if ((await mode(page)) !== '' || (await visibleTips(page)).length) return `${what} showed KeyTips`;
				return null;
			};
			const charts = () => inEl(page, 'xlsx', (el, sr) => sr.querySelectorAll('.xg-chart').length);
			await selectCell(page, 'O5');
			await page.keyboard.down('Shift');
			for (let i = 0; i < 5; i++) await page.keyboard.press('ArrowDown');
			await page.keyboard.up('Shift');
			await waitSelection(page, 'O5:O10');
			await press(page, 'Alt+F1');
			await until('Alt+F1 still inserts the chart', async () => (await charts()) === 1);
			let bad = await none('Alt+F1');
			if (bad) return bad;
			await selectCell(page, 'O5');
			await press(page, 'Alt+ArrowDown');
			await step('Alt+Down still opens the pick list', page.getByTestId('pick-list').waitFor({ state: 'visible', timeout: TIMEOUT }));
			bad = await none('Alt+ArrowDown');
			if (bad) return bad;
			await press(page, 'Escape');
			await step('Esc closes the pick list', page.getByTestId('pick-list').waitFor({ state: 'hidden', timeout: TIMEOUT }));
			await selectCell(page, 'F3');
			await page.keyboard.type('a');
			await press(page, 'Alt+Enter');
			await page.keyboard.type('b');
			await until('Alt+Enter still breaks the line', async () => (await editorText(page)) === 'a\nb', () => editorText(page));
			bad = await none('Alt+Enter');
			if (bad) return bad;
			await press(page, 'Escape');
			return null;
		},
	},
	{
		id: 'xlsx.keytips.while-a-cell-is-edited-letters-go-to-keytips-not-the-text',
		// Catches: KeyTips refusing to start while a cell editor is open, a letter reaching the cell after Alt, and Esc cancelling
		// the cell edit instead of stepping back a KeyTips level.
		fn: async (page) => {
			await selectCell(page, 'F3');
			await page.keyboard.type('a');
			await until('the editor holds a', async () => (await editorText(page)) === 'a', () => editorText(page));
			await press(page, 'Alt');
			await waitMode(page, 'tabs');
			await press(page, 'z', 'h');
			await waitMode(page, 'controls');
			if ((await editorText(page)) !== 'a') return `the editor holds ${JSON.stringify(await editorText(page))} after KeyTips letters`;
			await press(page, 'Escape', 'Escape');
			await waitMode(page, '');
			if ((await editorText(page)) !== 'a') return `Esc cancelled the cell edit (${JSON.stringify(await editorText(page))})`;
			await page.keyboard.type('b');
			await until('typing goes back to the cell', async () => (await editorText(page)) === 'ab', () => editorText(page));
			await press(page, 'Escape');
			return null;
		},
	},
	{
		id: 'xlsx.keytips.a-click-elsewhere-ends-them',
		// Catches: badges that stay after a click, and the click being swallowed by KeyTips.
		fn: async (page) => {
			await selectCell(page, 'O5');
			await press(page, 'Alt', 'h');
			await waitMode(page, 'controls');
			await selectCell(page, 'O6');
			await waitMode(page, '');
			if ((await visibleTips(page)).length) return 'badges stayed after a click on the grid';
			return null;
		},
	},
	{
		id: 'pptx.keytips.alt-h-1-bolds-the-selected-shape-and-alt-n-sh-opens-shapes',
		// Catches: the Home and Insert tab letters or SH not working on a deck; 1 bolding nothing with a shape selected; and a
		// shape selection lost to the keys (the badges must not change what is selected).
		fn: async (page) => {
			await selectBody(page);
			if (/\bb="1"/.test(await bodyXml(page))) return 'the card body starts bold';
			await press(page, 'Alt');
			await waitTips(page, 'PowerPoint tab badges', has('F', 'H', 'N', 'S', 'W'));
			await press(page, 'h');
			await waitTips(page, 'PowerPoint Home badges', has('V', '1', 'FC', 'I', 'SH', 'AL'));
			await press(page, '1');
			await until('the saved shape text is bold', async () => /<a:rPr[^>]*\bb="1"/.test(await bodyXml(page)));
			await waitMode(page, '');
			await press(page, 'Alt', 'n');
			await waitTips(page, 'Insert badges', has('T', 'P', 'SH', 'X'));
			await press(page, 's');
			await waitTips(page, 'narrowed to S tips', (t) => t.length > 0 && t.every((x) => x.startsWith('S')));
			await press(page, 'h');
			await step('the Shapes gallery opens', page.getByTestId('shape-gallery').waitFor({ state: 'visible', timeout: TIMEOUT }));
			await waitMode(page, 'menu');
			if ((await errorsSeen(page)).length) return `page errors ${JSON.stringify(await errorsSeen(page))}`;
			return null;
		},
	},
	{
		id: 'pptx.keytips.alt-h-g-a-l-aligns-left',
		// Catches: PowerPoint's Alt H G A L stopping in the Arrange menu: A must narrow to the Align entries and L run Align Left.
		fn: async (page) => {
			await selectBody(page);
			const off = async () => Number(/<a:off x="(-?\d+)"/.exec(await bodyXml(page))?.[1]);
			if ((await off()) === 0) return 'the card body starts at the left edge';
			await press(page, 'Alt', 'h', 'g');
			await waitTips(page, 'the Arrange menu has badges', has('R', 'K', 'F', 'B', 'AL', 'AC')); // the last rows may be scrolled out of the menu
			await press(page, 'a');
			await waitTips(page, 'narrowed to the Align entries', (t) => t.length > 0 && t.every((x) => x.startsWith('A')));
			await press(page, 'l');
			await until('the saved shape is at the left edge of the slide', async () => (await off()) === 0, off);
			await waitMode(page, '');
			return null;
		},
	},
	{
		id: 'pptx.keytips.a-chart-inserted-by-key-tip-can-be-deleted-at-once',
		// Catches: the keyboard left on the ribbon button after a menu item was chosen with Enter, so the next Delete, arrow or letter
		// never reached the chart that was just inserted.
		fn: async (page) => {
			const charts = () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[aria-roledescription=slide] svg[role=img]').length);
			const before = await charts();
			await press(page, 'Alt', 'n');
			await waitTips(page, 'Insert badges', has('C'));
			await press(page, 'c');
			await step('the Chart menu opens', menuOpen(page).locator('button').first().waitFor({ state: 'visible', timeout: TIMEOUT }));
			await press(page, 'Enter');
			await until('the chart is on the slide', async () => (await charts()) === before + 1, charts);
			await step('the slide has the keyboard', page.waitForFunction(() => {
				const el = document.querySelector('nitro-pptx');
				return document.activeElement === el || el.contains(document.activeElement);
			}, null, { timeout: TIMEOUT, polling: 'raf' }));
			await press(page, 'Delete');
			await until('Delete removes the chart', async () => (await charts()) === before, charts);
			return null;
		},
	},
	{
		id: 'pptx.keytips.a-control-in-a-folded-group-still-runs',
		// Catches: a control folded into its group's chip (a window narrower than the Home tab) losing its KeyTip, or its tip
		// doing nothing because the group's popup never opened.
		fn: async (page) => {
			await selectBody(page);
			if (/\balgn="ctr"/.test(await bodyXml(page))) return 'the card body starts centred';
			// The Home tab fits at 1280 with Paragraph open (#1313), so narrow the window until Paragraph is folded into its chip.
			// `until` throws after TIMEOUT if it never folds, so this check cannot pass without a folded group.
			await page.setViewportSize({ width: 1100, height: 800 });
			await until('the Paragraph group folds into its chip at 1100 wide', () => page.evaluate(() => document.querySelector('.ox [data-testid="ribbon-command-home.align-center"]').offsetParent === null));
			await press(page, 'Alt', 'h');
			await waitTips(page, 'the folded Align Center badge', has('AC'));
			await press(page, 'a', 'c');
			await until('the saved shape text is centred', async () => /\balgn="ctr"/.test(await bodyXml(page)));
			await waitMode(page, '');
			return null;
		},
	},
];

export async function runRibbonKeytipsChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch({ executablePath: process.env.NITRO_CHROME || undefined });
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
						await (c.id.startsWith('pptx') ? openPptx : openXlsx)(page, server.url);
						msg = await c.fn(page, server);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
					rows.push({ case: `${c.id}@${name}`, ok: !msg, detail: msg || '' });
					await context.close();
				}
			} finally {
				await browser.close();
			}
		}
	} finally {
		server.close();
	}
	const bad = rows.filter((r) => !r.ok);
	const summary = `ribbon keytips: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runRibbonKeytipsChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
