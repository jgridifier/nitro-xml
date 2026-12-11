// SPDX-License-Identifier: MIT
/**
 * xlsx Home > Conditional Formatting menu (#1262, slice G2) and the chart shortcut Alt+F1: the menu's submenus (Highlight Cells
 * Rules, Top/Bottom Rules, Data Bars, Color Scales, Icon Sets, Clear Rules) open by mouse and by keyboard, one item of each
 * submenu applies its rule (read back from the saved file), every icon set tile writes its own set, Clear Rules works on the
 * selection and on the sheet, one Ctrl+Z undoes a rule, submenus stay on screen, the pointer may cross to a submenu on a
 * diagonal, a refused rule reaches the host as `nitro-error`, and Alt+F1 inserts the embedded column chart.
 * F11 (a chart on its own chart sheet) is not bound: the editor cannot add a chart sheet, so there is nothing to test.
 * Real mouse and keyboard against the xlsx demo (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: bun tests/interaction/xlsx-cf-menus.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, trackErrors, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
// Six numbers in column O, which the demo's own conditional formats leave alone.
const RANGE = 'O5:O10';
const COL = 14;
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

const ready = (page) =>
	page.waitForFunction(
		() => {
			const el = document.querySelector('nitro-xlsx');
			return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c'));
		},
		null,
		{ timeout: 60_000, polling: 'raf' },
	);

const open = async (page, base) => {
	await trackErrors(page);
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	// Six numbers to colour: 1..6 down column O.
	for (let i = 0; i < 6; i++) {
		await inEl(page, 'xlsx', (el, sr, s) => el.document.applyEdit(JSON.stringify(s)), { command: 'setCellInput', sheet: 0, row: FIRST_ROW + i, col: COL, text: String(i + 1) });
	}
	await step('the seeded numbers paint', page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-O10"]')?.textContent.trim() === '6', null, { timeout: TIMEOUT, polling: 'raf' }));
};

const selection = (page) => inEl(page, 'xlsx', async (el) => (await el.shellAction('ui')).ui?.selection ?? '');
const waitSelection = (page, want) => pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? '', null, (s) => s === want, { timeout: TIMEOUT, label: `selection ${want}` });
const gridFocus = () => {
	const el = document.querySelector('nitro-xlsx');
	const a = el.shadowRoot.activeElement || document.activeElement;
	return !!a && !a.closest('.nx-cs-trap') && (a === el || el.contains(a) || el.shadowRoot.contains(a));
};
const focusOnGrid = (page) => step('focus returns to the grid', page.waitForFunction(gridFocus, null, { timeout: TIMEOUT, polling: 'raf' }));
const selectCell = async (page, ref) => {
	await page.getByTestId(`cell-${ref}`).click();
	await waitSelection(page, ref);
	await focusOnGrid(page);
};
/** The cell, then `down` rows of Shift+Arrow. */
const selectRange = async (page, ref, to, down) => {
	await selectCell(page, ref);
	for (let i = 0; i < down; i++) await page.keyboard.press('Shift+ArrowDown');
	await waitSelection(page, `${ref}:${to}`);
};
const selectNumbers = (page) => selectRange(page, 'O5', 'O10', 5);

const saved = async (page) => Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save())));
const sheetXml = async (page) => zipEntries(await saved(page))['xl/worksheets/sheet1.xml']().toString('utf8');
/** The cfRule elements of every block that covers exactly `sqref`. */
const rulesOn = (xml, sqref = RANGE) =>
	[...xml.matchAll(/<conditionalFormatting\b[^>]*sqref="([^"]*)"[^>]*>([\s\S]*?)<\/conditionalFormatting>/g)]
		.filter((b) => b[1] === sqref)
		.flatMap((b) => [...b[2].matchAll(/<cfRule\b[^>]*?(?:\/>|>[\s\S]*?<\/cfRule>)/g)].map((r) => r[0]));
const rules = async (page, sqref) => rulesOn(await sheetXml(page), sqref);
const blockCount = async (page) => (await sheetXml(page)).match(/<conditionalFormatting\b/g)?.length ?? 0;

const errorsSeen = (page) => page.evaluate(() => window.__nxErrs.slice());
const waitError = (page, code) => until(`nitro-error ${code}`, async () => (await errorsSeen(page)).find((e) => e.startsWith('nitro-error') && e.includes(code)));

const button = (page) => page.getByTestId('ribbon-command-conditional-formatting').locator('visible=true');
const menu = (page) => page.getByTestId('cf-menu');
const row = (page, tid) => menu(page).getByTestId(`ribbon-command-${tid}`);
const sub = (page, tid) => page.getByTestId(`cf-submenu-${tid}`);
const leaf = (page, tid, id) => sub(page, tid).getByTestId(`ribbon-command-${id}`);
const dialog = (page) => page.getByTestId('cf-dialog');

const openMenu = async (page) => {
	await button(page).click();
	await step('the menu opens', menu(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
};
/** Open the menu and a submenu by mouse: rest the pointer on its row until it opens. */
const openSubByMouse = async (page, tid) => {
	await openMenu(page);
	await row(page, tid).hover();
	await step(`${tid} opens on hover`, sub(page, tid).waitFor({ state: 'visible', timeout: TIMEOUT }));
};
const menuClosed = (page) => step('the menu closes', menu(page).waitFor({ state: 'hidden', timeout: TIMEOUT }));

const labels = (loc) => loc.locator('[role=menuitem]').evaluateAll((els) => els.map((e) => e.getAttribute('aria-label') || e.textContent.trim()));
const focusedIn = (page, sel) => step(`focus is in ${sel}`, page.waitForFunction((s) => !!document.activeElement?.closest(s), sel, { timeout: TIMEOUT, polling: 'raf' }));
const focusedLabel = (page) => page.evaluate(() => document.activeElement?.getAttribute('aria-label') || document.activeElement?.textContent?.trim() || '');

const MORE = 'More Rules…';
const TOP = ['Highlight Cells Rules', 'Top/Bottom Rules', 'Data Bars', 'Color Scales', 'Icon Sets', 'New Rule…', 'Clear Rules', 'Manage Rules…'];
const SCALES = ['Green - Yellow - Red', 'Red - Yellow - Green', 'Green - White - Red', 'Red - White - Green', 'Blue - White - Red', 'Red - White - Blue', 'White - Red', 'Red - White', 'White - Green', 'Green - White', 'Green - Yellow', 'Yellow - Green'];
// Excel's twenty icon sets, grouped as its gallery groups them, with the iconSet the saved rule must name.
const ICONS = [
	['Directional', [['3 Arrows', '3Arrows', 'icons-3arrows'], ['3 Arrows (Gray)', '3ArrowsGray', 'icons-3arrows-gray'], ['3 Triangles', '3Triangles', 'icons-3triangles'], ['4 Arrows (Gray)', '4ArrowsGray', 'icons-4arrows-gray'], ['4 Arrows', '4Arrows', 'icons-4arrows'], ['5 Arrows (Gray)', '5ArrowsGray', 'icons-5arrows-gray'], ['5 Arrows', '5Arrows', 'icons-5arrows']]],
	['Shapes', [['3 Traffic Lights', '3TrafficLights1', 'icons-3lights'], ['3 Traffic Lights (Rimmed)', '3TrafficLights2', 'icons-3lights-rimmed'], ['3 Signs', '3Signs', 'icons-3signs'], ['4 Traffic Lights', '4TrafficLights', 'icons-4lights'], ['Red to Black', '4RedToBlack', 'icons-redtoblack']]],
	['Indicators', [['3 Symbols', '3Symbols', 'icons-3symbols'], ['3 Symbols (Uncircled)', '3Symbols2', 'icons-3symbols-plain'], ['3 Flags', '3Flags', 'icons-3flags']]],
	['Ratings', [['3 Stars', '3Stars', 'icons-3stars'], ['4 Ratings', '4Rating', 'icons-4rating'], ['5 Quarters', '5Quarters', 'icons-5quarters'], ['5 Ratings', '5Rating', 'icons-5rating'], ['5 Boxes', '5Boxes', 'icons-5boxes']]],
];
const SUBMENUS = [
	['cf-highlight', 'Highlight Cells Rules', ['Greater Than…', 'Less Than…', 'Between…', 'Equal To…', 'Text that Contains…', 'Duplicate Values', 'Unique Values', MORE]],
	['cf-topbottom', 'Top/Bottom Rules', ['Top 10 Items', 'Top 10 %', 'Bottom 10 Items', 'Bottom 10 %', 'Above Average', 'Below Average', MORE]],
	['cf-databars', 'Data Bars', [...['Blue', 'Green', 'Red', 'Orange', 'Light Blue', 'Purple'].map((c) => `Data Bar: ${c}`), MORE]],
	['cf-colorscales', 'Color Scales', [...SCALES.map((s) => `Color Scale: ${s}`), MORE]],
	['cf-iconsets', 'Icon Sets', [...ICONS.flatMap(([, sets]) => sets.map(([l]) => `Icon Set: ${l}`)), MORE]],
	['cf-clear', 'Clear Rules', ['Clear Rules from Selected Cells', 'Clear Rules from Entire Sheet']],
];

const CHECKS = [
	{
		id: 'xlsx.cf-menus.structure-and-every-submenu-opens-by-mouse-and-by-keyboard',
		// Catches: a flat list again (a submenu missing or out of Excel's order), a submenu row that opens only for the mouse or
		// only for the keyboard (hover with no delay-open, Right / Enter not opening it, Left / Esc not closing back to the row,
		// the second Esc leaving the menu open), and focus not returning to the grid when the menu closes.
		fn: async (page) => {
			await selectNumbers(page);
			await openMenu(page);
			const top = await labels(menu(page));
			if (JSON.stringify(top) !== JSON.stringify(TOP)) return `menu is ${JSON.stringify(top)}`;
			await button(page).click();
			await menuClosed(page);
			await focusOnGrid(page);
			for (const [tid, name, want] of SUBMENUS) {
				// Mouse: rest the pointer on the row.
				await openSubByMouse(page, tid);
				const got = await labels(sub(page, tid));
				if (JSON.stringify(got) !== JSON.stringify(want)) return `${name} holds ${JSON.stringify(got)}`;
				if ((await row(page, tid).getAttribute('aria-expanded')) !== 'true') return `${name} row is not marked expanded`;
				await page.keyboard.press('Escape');
				await step(`${name} closes on the first Esc`, sub(page, tid).waitFor({ state: 'hidden', timeout: TIMEOUT }));
				await page.keyboard.press('Escape');
				await menuClosed(page);
				await focusOnGrid(page);
				// Keyboard: Down to the row, Right opens it with focus inside, Left closes it back to the row, Esc closes the menu.
				await openMenu(page);
				for (let n = 0; n < TOP.indexOf(name); n++) await page.keyboard.press('ArrowDown');
				await page.keyboard.press('ArrowRight');
				await step(`${name} opens on Right`, sub(page, tid).waitFor({ state: 'visible', timeout: TIMEOUT }));
				await focusedIn(page, `[data-testid="cf-submenu-${tid}"]`);
				await page.keyboard.press('ArrowLeft');
				await step(`${name} closes on Left`, sub(page, tid).waitFor({ state: 'hidden', timeout: TIMEOUT }));
				await focusedIn(page, `[data-testid="ribbon-command-${tid}"]`);
				await page.keyboard.press('Enter');
				await step(`${name} opens on Enter`, sub(page, tid).waitFor({ state: 'visible', timeout: TIMEOUT }));
				await page.keyboard.press('Escape');
				await step(`${name} closes on Esc`, sub(page, tid).waitFor({ state: 'hidden', timeout: TIMEOUT }));
				if (await menu(page).isHidden()) return `${name}: the first Esc closed the whole menu`;
				await focusedIn(page, `[data-testid="ribbon-command-${tid}"]`);
				await page.keyboard.press('Escape');
				await menuClosed(page);
				await focusOnGrid(page);
			}
			return null;
		},
	},
	{
		id: 'xlsx.cf-menus.one-item-of-each-submenu-applies-and-one-undo',
		// Catches: an item that sits in the menu but writes no rule (or the wrong one), a Highlight rule that never asks for its
		// value, New Rule and More Rules opening nothing, a rule that takes two Undos, and the menu leaving focus off the grid.
		fn: async (page) => {
			await selectNumbers(page);
			const added = async (before) => {
				const now = await rules(page);
				const fresh = now.filter((r) => !before.includes(r));
				return fresh.length === 1 && now.length === before.length + 1 ? fresh[0] : null;
			};
			const apply = async (tid, id, test, what) => {
				const before = await rules(page);
				await openSubByMouse(page, tid);
				await leaf(page, tid, id).click();
				await menuClosed(page);
				await focusOnGrid(page);
				const rule = await until(`${what} adds one rule`, () => added(before));
				if (!test(rule)) throw new Error(`${what} saved ${rule}`);
				return before;
			};
			// Highlight Cells Rules > Greater Than: asks for the value first.
			const hb = await rules(page);
			await openSubByMouse(page, 'cf-highlight');
			await leaf(page, 'cf-highlight', 'cf-gt').click();
			await step('Greater Than opens its dialog', dialog(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
			if (!(await page.getByTestId('cf-ok').isDisabled())) return 'OK enabled with no value typed';
			await page.getByTestId('cf-value').fill('3');
			await page.getByTestId('cf-ok').click();
			await step('the dialog closes', dialog(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
			const gt = await until('Greater Than adds one rule', async () => {
				const now = await rules(page);
				return now.length === hb.length + 1 ? now.find((r) => !hb.includes(r)) : null;
			});
			if (!/type="cellIs"/.test(gt) || !/operator="greaterThan"/.test(gt) || !/<formula>3<\/formula>/.test(gt)) return `Greater Than saved ${gt}`;
			await focusOnGrid(page);
			await apply('cf-highlight', 'home.cf-unique', (r) => /type="uniqueValues"/.test(r), 'Unique Values');
			// Top/Bottom Rules, with one Undo.
			const tb = await apply('cf-topbottom', 'home.cf-top10-items', (r) => /type="top10"/.test(r) && /rank="10"/.test(r) && !/bottom=/.test(r), 'Top 10 Items');
			await page.keyboard.press('Control+z');
			await until('one Ctrl+Z removes the Top 10 rule and nothing else', async () => JSON.stringify(await rules(page)) === JSON.stringify(tb));
			await apply('cf-topbottom', 'home.cf-below-average', (r) => /type="aboveAverage"/.test(r) && /aboveAverage="0"/.test(r), 'Below Average');
			// One tile of each gallery.
			await apply('cf-databars', 'home.cf-bar-green', (r) => /type="dataBar"/.test(r) && /rgb="FF63C384"/.test(r), 'Green data bar');
			await apply('cf-colorscales', 'home.cf-scale-gyr', (r) => /type="colorScale"/.test(r) && /FF63BE7B/.test(r) && /FFF8696B/.test(r), 'Green - Yellow - Red scale');
			await apply('cf-iconsets', 'home.cf-icons-3triangles', (r) => /type="iconSet"/.test(r) && /iconSet="3Triangles"/.test(r), '3 Triangles');
			// New Rule and More Rules open the New Formatting Rule dialog; Escape closes it and focus is on the grid.
			for (const open of [
				async () => {
					await openMenu(page);
					await row(page, 'cf-new-rule').click();
				},
				async () => {
					await openSubByMouse(page, 'cf-topbottom');
					await leaf(page, 'cf-topbottom', 'cf-more-topbottom').click();
				},
			]) {
				await open();
				await step('the rule dialog opens', dialog(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
				if ((await dialog(page).getAttribute('aria-label')) !== 'New Formatting Rule') return 'the dialog is not the New Formatting Rule dialog';
				await page.keyboard.press('Escape');
				await step('the dialog closes', dialog(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
				await focusOnGrid(page);
			}
			return null;
		},
	},
	{
		id: 'xlsx.cf-menus.every-icon-set-tile-writes-its-own-set-with-a-preview',
		// Catches: a tile wired to the wrong preset (its label and the saved iconSet disagree), an icon set the engine draws
		// but the gallery cannot reach, a gallery tile with no preview, and an icon set whose icons are not the engine's.
		fn: async (page) => {
			await selectNumbers(page);
			await openSubByMouse(page, 'cf-iconsets');
			const heads = await sub(page, 'cf-iconsets').locator('.lgm-h').allTextContents();
			if (JSON.stringify(heads) !== JSON.stringify(ICONS.map(([h]) => h))) return `icon set groups are ${JSON.stringify(heads)}`;
			// Every tile is previewed with the engine's icons: as many drawings as the set has icons.
			const counts = await sub(page, 'cf-iconsets').locator('.cfi').evaluateAll((tiles) => tiles.map((t) => t.querySelectorAll('svg').length));
			const wantCounts = ICONS.flatMap(([, sets]) => sets.map(([l]) => Number(l.match(/^(\d)/)?.[1] ?? 4)));
			await until('every icon tile shows its icons', async () => JSON.stringify(await sub(page, 'cf-iconsets').locator('.cfi').evaluateAll((tiles) => tiles.map((t) => t.querySelectorAll('svg').length))) === JSON.stringify(wantCounts), async () => counts);
			await button(page).click();
			await menuClosed(page);
			for (const [, sets] of ICONS) {
				for (const [label, name, id] of sets) {
					const before = await rules(page);
					await openSubByMouse(page, 'cf-iconsets');
					await leaf(page, 'cf-iconsets', `home.cf-${id}`).click();
					await menuClosed(page);
					const rule = await until(`${label} adds one rule`, async () => {
						const now = await rules(page);
						return now.length === before.length + 1 ? now.find((r) => !before.includes(r)) : null;
					});
					if (!rule.includes(`iconSet="${name}"`)) return `${label} saved ${rule}`;
				}
			}
			return null;
		},
	},
	{
		id: 'xlsx.cf-menus.bar-and-scale-tiles-preview-the-colours-they-paint',
		// Catches: a preview drawn in a colour the rule does not paint (the tile is kept by hand, not read from the engine),
		// a gallery without its Gradient Fill heading, a tile that names one preset and previews another, and a scale preview
// that runs high to low while the rule it applies runs low to high.
		fn: async (page) => {
			await openSubByMouse(page, 'cf-databars');
			const heads = await sub(page, 'cf-databars').locator('.lgm-h').allTextContents();
			if (JSON.stringify(heads) !== JSON.stringify(['Gradient Fill'])) return `data bar groups are ${JSON.stringify(heads)}`;
			await until('the orange bar previews its colour', async () => (await leaf(page, 'cf-databars', 'home.cf-bar-orange').locator('.cfp').evaluate((e) => e.style.getPropertyValue('--c'))) === '#FFB628');
			await page.keyboard.press('Escape');
			await page.keyboard.press('Escape');
			await menuClosed(page);
			await openSubByMouse(page, 'cf-colorscales');
			await until('the Green - Yellow - Red tile previews its three colours', async () => {
				const bg = await leaf(page, 'cf-colorscales', 'home.cf-scale-gyr').locator('.cfp').evaluate((e) => e.style.background);
				return /99, 190, 123/.test(bg) && /255, 235, 132/.test(bg) && /248, 105, 107/.test(bg);
			});
			// The preview runs in the rule's order (lowest value first): its first and last stops are the rule's first and last colours.
			const bg = await leaf(page, 'cf-colorscales', 'home.cf-scale-gyr').locator('.cfp').evaluate((e) => e.style.background);
			const hex = (n) => Number(n).toString(16).toUpperCase().padStart(2, '0');
			const stops = [...bg.matchAll(/rgb\((\d+), (\d+), (\d+)\)/g)].map((m) => `FF${hex(m[1])}${hex(m[2])}${hex(m[3])}`);
			await page.keyboard.press('Escape');
			await page.keyboard.press('Escape');
			await menuClosed(page);
			await selectNumbers(page);
			const before = await rules(page);
			await openSubByMouse(page, 'cf-colorscales');
			await leaf(page, 'cf-colorscales', 'home.cf-scale-gyr').click();
			await menuClosed(page);
			const rule = await until('the scale tile adds one rule', async () => {
				const now = await rules(page);
				return now.length === before.length + 1 ? now.find((r) => !before.includes(r)) : null;
			});
			const painted = [...rule.matchAll(/<color rgb="([0-9A-F]{8})"/g)].map((m) => m[1]);
			if (stops.length < 2 || painted.length < 2) return `scale preview ${JSON.stringify(stops)} or rule ${JSON.stringify(painted)} has fewer than two colours`;
			if (stops[0] !== painted[0] || stops[stops.length - 1] !== painted[painted.length - 1]) return `the tile previews ${JSON.stringify(stops)} but the rule paints ${JSON.stringify(painted)}`;
			return null;
		},
	},
	{
		id: 'xlsx.cf-menus.gallery-arrow-keys-move-by-tile-and-enter-applies',
		// Catches: a gallery that is a plain list (Down skipping a row of tiles), Left from the first tile not closing the
		// submenu, Enter on a tile not applying, and focus left in the closed menu.
		fn: async (page) => {
			await selectNumbers(page);
			await openMenu(page);
			for (let n = 0; n < 4; n++) await page.keyboard.press('ArrowDown');
			await page.keyboard.press('ArrowRight');
			await focusedIn(page, '[data-testid="cf-submenu-cf-iconsets"]');
			if ((await focusedLabel(page)) !== 'Icon Set: 3 Arrows') return `the first tile is ${await focusedLabel(page)}`;
			await page.keyboard.press('ArrowRight');
			if ((await focusedLabel(page)) !== 'Icon Set: 3 Arrows (Gray)') return `Right reached ${await focusedLabel(page)}`;
			// Four tiles to a line: Down from the second tile is the sixth.
			await page.keyboard.press('ArrowDown');
			if ((await focusedLabel(page)) !== 'Icon Set: 5 Arrows (Gray)') return `Down reached ${await focusedLabel(page)}`;
			await page.keyboard.press('ArrowUp');
			if ((await focusedLabel(page)) !== 'Icon Set: 3 Arrows (Gray)') return `Up reached ${await focusedLabel(page)}`;
			await page.keyboard.press('ArrowLeft');
			if ((await focusedLabel(page)) !== 'Icon Set: 3 Arrows') return `Left reached ${await focusedLabel(page)}`;
			await page.keyboard.press('ArrowLeft');
			await step('Left from the first tile closes the gallery', sub(page, 'cf-iconsets').waitFor({ state: 'hidden', timeout: TIMEOUT }));
			await page.keyboard.press('ArrowRight');
			await focusedIn(page, '[data-testid="cf-submenu-cf-iconsets"]');
			await page.keyboard.press('ArrowRight');
			await page.keyboard.press('ArrowRight');
			if ((await focusedLabel(page)) !== 'Icon Set: 3 Triangles') return `the third tile is ${await focusedLabel(page)}`;
			const before = await rules(page);
			await page.keyboard.press('Enter');
			await menuClosed(page);
			await focusOnGrid(page);
			const rule = await until('Enter adds the 3 Triangles rule', async () => {
				const now = await rules(page);
				return now.length === before.length + 1 ? now.find((r) => !before.includes(r)) : null;
			});
			if (!rule.includes('iconSet="3Triangles"')) return `Enter saved ${rule}`;
			return null;
		},
	},
	{
		id: 'xlsx.cf-menus.clear-rules-from-selection-and-from-the-sheet',
		// Catches: Clear Rules from Selected Cells removing rules of cells outside the selection, Clear Rules from Entire Sheet
		// leaving a block behind, and either taking more than one Undo.
		fn: async (page) => {
			const pick = async (clear) => {
				await openSubByMouse(page, 'cf-clear');
				await leaf(page, 'cf-clear', clear).click();
				await menuClosed(page);
				await focusOnGrid(page);
			};
			const addBar = async (id, sqref) => {
				const n = (await rules(page, sqref)).length;
				await openSubByMouse(page, 'cf-databars');
				await leaf(page, 'cf-databars', id).click();
				await menuClosed(page);
				await until('the bar is added', async () => (await rules(page, sqref)).length === n + 1);
			};
			await selectNumbers(page);
			await addBar('home.cf-bar-blue', RANGE);
			await addBar('home.cf-bar-red', RANGE);
			// A rule on another column: it survives clearing the first column's selection.
			await selectRange(page, 'Q5', 'Q10', 5);
			await addBar('home.cf-bar-green', 'Q5:Q10');
			await selectNumbers(page);
			await pick('home.cf-clear-selection');
			await until('Clear Rules from Selected Cells removes the selection\'s rules', async () => (await rules(page)).length === 0);
			if ((await rules(page, 'Q5:Q10')).length !== 1) return 'the rule outside the selection was removed';
			await page.keyboard.press('Control+z');
			await until('one Ctrl+Z brings both bars back', async () => (await rules(page)).length === 2);
			await pick('home.cf-clear-sheet');
			await until('Clear Rules from Entire Sheet leaves no block', async () => (await blockCount(page)) === 0);
			await page.keyboard.press('Control+z');
			await until('one Ctrl+Z brings the sheet\'s rules back', async () => (await blockCount(page)) > 0 && (await rules(page)).length === 2 && (await rules(page, 'Q5:Q10')).length === 1);
			return null;
		},
	},
	{
		id: 'xlsx.cf-menus.a-refused-rule-reaches-nitro-error',
		// Catches: a rule the engine refuses (a formula it cannot parse) vanishing from the dialog with no message, so the
		// person believes it applied.
		fn: async (page) => {
			await selectNumbers(page);
			const before = await rules(page);
			await openSubByMouse(page, 'cf-highlight');
			await leaf(page, 'cf-highlight', 'cf-gt').click();
			await step('the dialog opens', dialog(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await page.getByTestId('cf-value').fill('=SUM(');
			await page.getByTestId('cf-ok').click();
			await waitError(page, 'cf_failed');
			if (JSON.stringify(await rules(page)) !== JSON.stringify(before)) return 'a refused rule changed the sheet';
			return null;
		},
	},
	{
		id: 'xlsx.cf-menus.submenus-stay-on-screen-and-flip-near-the-edge',
		// Catches: a gallery that opens below the bottom edge or past the right edge of a small window, so its tiles cannot be
		// reached, instead of opening higher up or to the left of the menu.
		fn: async (first, server) => {
			const inView = (loc) => loc.evaluate((e) => { const r = e.getBoundingClientRect(); return { l: r.left, t: r.top, r: r.right, b: r.bottom, w: innerWidth, h: innerHeight, side: e.dataset.side, flip: e.dataset.flip }; });
			const flips = new Set();
			for (const [w, h] of [[1280, 800], [1280, 460], [1100, 460]]) {
				// A window of that size from the start: the page lays itself out for it, as a person's window is.
				const context = await first.context().browser().newContext({ viewport: { width: w, height: h } });
				try {
					const page = await context.newPage();
					await open(page, server.url);
					for (const [tid] of SUBMENUS) {
						await openSubByMouse(page, tid);
						const m = await inView(menu(page));
						const s = await inView(sub(page, tid));
						if (m.l < 0 || m.r > m.w || s.l < 0 || s.r > s.w || s.t < 0 || s.b > s.h) return `${tid} at ${w}x${h}: submenu ${JSON.stringify(s)} leaves the window`;
						flips.add(`${s.side}${s.flip ? `-${s.flip}` : ''}`);
						await page.keyboard.press('Escape');
						await page.keyboard.press('Escape');
						await menuClosed(page);
					}
				} finally {
					await context.close();
				}
			}
			if (![...flips].some((f) => f.endsWith('-up'))) return `no submenu opened upwards (saw ${[...flips]})`;
			if (![...flips].some((f) => f.startsWith('left'))) return `no submenu opened to the left (saw ${[...flips]})`;
			return null;
		},
	},
	{
		id: 'xlsx.cf-menus.pointer-may-cross-to-the-submenu-on-a-diagonal',
		// Catches: the open submenu switching to the row the pointer crosses on its way into it (so the submenu under the
		// pointer's target vanishes), and the opposite: a submenu that never gives way to the row the pointer really goes to.
		fn: async (page) => {
			await openSubByMouse(page, 'cf-highlight');
			const r1 = await row(page, 'cf-highlight').boundingBox();
			const r2 = await row(page, 'cf-topbottom').boundingBox();
			const s = await sub(page, 'cf-highlight').boundingBox();
			// Step 1: rest on the open row, so its position is known to the menu.
			await page.mouse.move(r1.x + r1.width / 2, r1.y + r1.height / 2);
			// Step 2: onto the next row, towards the submenu (inside the triangle): the menu holds the switch.
			await page.mouse.move(r2.x + r2.width - 12, r2.y + 6, { steps: 4 });
			await step('the menu holds the switch while the pointer heads for the submenu', menu(page).and(page.locator('[data-switch=hold]')).waitFor({ state: 'visible', timeout: TIMEOUT }));
			if ((await sub(page, 'cf-highlight').getAttribute('aria-label')) !== 'Highlight Cells Rules') return 'the submenu switched while the pointer was heading into it';
			// Step 3: into the submenu: the switch is dropped and the submenu stays.
			await page.mouse.move(s.x + 40, s.y + s.height / 2, { steps: 4 });
			await step('the held switch is dropped in the submenu', menu(page).and(page.locator(':not([data-switch])')).waitFor({ state: 'visible', timeout: TIMEOUT }));
			if (!(await sub(page, 'cf-highlight').isVisible())) return 'the submenu closed under the pointer';
			// Step 4: back on the first row, then straight down onto the next row away from the submenu: now it does switch.
			await page.mouse.move(r1.x + 30, r1.y + r1.height / 2, { steps: 4 });
			await page.mouse.move(r2.x + 30, r2.y + r2.height / 2, { steps: 2 });
			await step('the submenu follows the pointer to the next row', page.waitForFunction(() => document.querySelector('[data-testid^="cf-submenu-"]:not([hidden])')?.getAttribute('aria-label') === 'Top/Bottom Rules', null, { timeout: TIMEOUT, polling: 'raf' }));
			return null;
		},
	},
	{
		id: 'xlsx.cf-menus.alt-f1-inserts-the-embedded-column-chart-and-refuses-nothing-to-chart',
		// Catches: Alt+F1 doing nothing (or opening the shortcut help), a chart on the wrong sheet or of the wrong kind, an insert
		// that takes two Undos, and Alt+F1 over an empty region failing without a nitro-error.
		fn: async (page) => {
			await selectNumbers(page);
			const charts = () => inEl(page, 'xlsx', (el, sr) => sr.querySelectorAll('.xg-chart').length);
			await page.keyboard.press('Alt+F1');
			await until('Alt+F1 paints one chart', async () => (await charts()) === 1);
			await until('the saved workbook has a clustered column chart on this sheet', async () => {
				const z = zipEntries(await saved(page));
				const chart = z['xl/charts/chart1.xml']?.().toString('utf8') ?? '';
				const drawing = z['xl/drawings/drawing1.xml']?.().toString('utf8') ?? '';
				const sheetRels = z['xl/worksheets/_rels/sheet1.xml.rels']?.().toString('utf8') ?? '';
				return chart.includes('<c:barDir val="col"/>') && chart.includes('<c:grouping val="clustered"/>') && drawing.includes('xdr:graphicFrame') && /drawings\/drawing\d+\.xml/.test(sheetRels);
			});
			await page.keyboard.press('Control+z');
			await until('one Ctrl+Z removes the chart', async () => (await charts()) === 0);
			// Nothing to chart: the engine refuses and the refusal reaches the host.
			await inEl(page, 'xlsx', (el, sr, r) => el.shellAction('select', r), 'AE31:AF32');
			await waitSelection(page, 'AE31:AF32');
			await page.keyboard.press('Alt+F1');
			await waitError(page, 'chart_empty_selection');
			if ((await charts()) !== 0) return 'a chart was inserted over an empty range';
			return null;
		},
	},
	{
		id: 'xlsx.cf-menus.an-item-follows-its-command-state-in-the-engine-chrome',
		// Catches: a Conditional Formatting item that stays pressable when the engine's chrome marks its command disabled (the
		// engine disables none of these today, so the chrome's state strip is edited to say so), and one that disables its neighbours.
		fn: async (page) => {
			await selectNumbers(page);
			const off = await inEl(page, 'xlsx', (el) => {
				const cs = el._ch.querySelector('.nx-cs');
				if (!cs) return 'the chrome has no command state strip';
				const next = cs.dataset.cs.replace(/home\.cf-clear-sheet:(\d+)/, (_, f) => `home.cf-clear-sheet:${Number(f) & ~1}`);
				if (next === cs.dataset.cs) return 'the strip does not list home.cf-clear-sheet as enabled';
				cs.dataset.cs = next;
				return '';
			});
			if (off) return off;
			const before = await rules(page);
			await openSubByMouse(page, 'cf-clear');
			if (!(await leaf(page, 'cf-clear', 'home.cf-clear-sheet').isDisabled())) return 'Clear Rules from Entire Sheet is pressable though the engine disabled it';
			if (await leaf(page, 'cf-clear', 'home.cf-clear-selection').isDisabled()) return 'Clear Rules from Selected Cells is disabled with it';
			await leaf(page, 'cf-clear', 'home.cf-clear-sheet').click({ force: true });
			if (!(await sub(page, 'cf-clear').isVisible())) return 'a press on a disabled item closed the menu';
			if (JSON.stringify(await rules(page)) !== JSON.stringify(before)) return 'a disabled item changed the rules';
			return null;
		},
	},
];

export async function runXlsxCfMenusChecks(browserNames) {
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
						await open(page, server.url);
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
	const summary = `xlsx cf menus: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxCfMenusChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
