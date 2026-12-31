// SPDX-License-Identifier: MIT
/**
 * PivotTables made and changed by hand (#624): Insert > PivotTable, fields put to use by a tick and by dragging, the menu on
 * a field's button by mouse and keyboard, fold boxes, Refresh All, undo, the two PivotTable tabs, and save then reopen.
 * (Chromium by default; SELECTION_BROWSERS=chromium,webkit,firefox). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-pivot-edit.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { pathToFileURL } from 'node:url';
import { inEl, pollUntil } from './lib.mjs';
import { geom, num, open, runChecks, select, shown, snap, step, text, waitCell } from './xlsx-data-tools.mjs';

const TIMEOUT = 15_000;
const HEAD = ['Region', 'Product', 'Quarter', 'Sales'];
const DATA = [
	['East', 'Bolt', 'Q1', 10],
	['East', 'Nut', 'Q1', 20],
	['West', 'Bolt', 'Q1', 30],
	['West', 'Nut', 'Q2', 40],
	['East', 'Bolt', 'Q2', 50],
];
const ROWS = [HEAD, ...DATA].map((row, r) => row.map((v, c) => (typeof v === 'number' ? num : text)(`${'ABCD'[c]}${r + 1}`, v)));

const cmd = (page, id) => page.locator(`[data-testid="ribbon-command-${id}"]`).locator('visible=true').first();
const tab = (page, name) => page.getByRole('tab', { name, exact: true });
const sheetTab = (page, name) => page.locator('.shbar .sheets [role=tab]', { hasText: new RegExp(`^${name}$`) });
/** Every cell of `want` (`{A4: 'East'}`) shows its text. */
const cells = async (page, label, want) => {
	for (const [ref, t] of Object.entries(want)) await step(label, waitCell(page, ref, t));
};
/** The names in an area of the Fields pane, once they are `want`. */
const area = (page, id, want) =>
	step(`${id} holds ${want || 'nothing'}`, pollUntil(page, (a) => [...document.querySelectorAll(`.ox [data-testid^=pivot-chip-${a}-] span`)].map((n) => n.textContent).join(), id, (t) => t === want, { timeout: TIMEOUT, label: `${id} area` }));
const drag = async (page, from, to) => {
	const [a, b] = [await from.boundingBox(), await to.boundingBox()];
	await page.mouse.move(a.x + a.width / 2, a.y + a.height / 2);
	await page.mouse.down();
	await page.mouse.move(b.x + b.width / 2, b.y + b.height - 12, { steps: 6 });
	await page.mouse.up();
};
/** A box or a button drawn over a cell of the report, pressed with the mouse. */
const pressMark = async (page, id) => {
	// Read in the page: a frame draws the grid anew, and a box asked for by node can be of one that is gone.
	const at = () => inEl(page, 'xlsx', (el, sr, t) => {
		const r = sr.querySelector(`[data-testid="${t}"]`)?.getBoundingClientRect();
		return r && r.width ? { x: r.x + r.width / 2, y: r.y + r.height / 2 } : null;
	}, id);
	let p = null;
	for (const end = Date.now() + TIMEOUT; !(p = await at()) && Date.now() < end; ) await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
	if (!p) throw new Error(`${id} is not on the sheet`);
	await page.mouse.click(p.x, p.y);
};
/** The Name Box shows `want`: the page's selection is on the cell the engine's is on. */
const nameBox = (page, label, want) =>
	step(label, pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name')?.value, null, (v) => v === want, { timeout: TIMEOUT, label: `Name Box ${want}` }));
/** Insert > PivotTable with the active cell in the list, on a new sheet, whose name comes back. */
const insert = async (page) => {
	await select(page, await geom(page), 'B3');
	await tab(page, 'Insert').click();
	await cmd(page, 'insert.pivot-table').click();
	const source = await page.getByTestId('pivot-source').inputValue();
	if (source !== 'Sales!$A$1:$D$6') throw new Error(`the dialog starts with ${source}`);
	await page.keyboard.press('Enter');
	await step('the empty report shows', page.getByTestId('pivot-empty').waitFor({ timeout: TIMEOUT }));
	await step('the Fields pane opens', page.getByTestId('pivot-field-3').waitFor({ timeout: TIMEOUT }));
	// Catches: the Name Box (and the outline) left on the cell of the sheet the data is on.
	await nameBox(page, 'the report is selected on its new sheet', 'A3');
	return page.locator('.shbar .sheets [role=tab][aria-selected=true]').innerText();
};

const CHECKS = [
	{
		id: 'xlsx.pivot-edit.build-drag-undo-filter-refresh',
		// Catches: a dialog that does not find the list, ticks that put a field in the wrong area, a drag that changes nothing, a
		// change Undo does not take back, a filter menu the keyboard can't open, and a Refresh All that keeps the old numbers.
		fn: async (page) => {
			await insert(page);
			await page.getByTestId('pivot-field-0').check();
			await cells(page, 'a ticked name makes rows', { A3: 'Row Labels', A4: 'East', A5: 'West', A6: 'Grand Total' });
			await page.getByTestId('pivot-field-3').check();
			await cells(page, 'ticked numbers are added up', { B3: 'Sum of Sales', B4: '80', B5: '70', B6: '150' });
			await area(page, 'rows', 'Region');
			await area(page, 'values', 'Sum of Sales');

			await drag(page, page.locator('.pv-f', { hasText: 'Quarter' }), page.getByTestId('pivot-area-columns'));
			await cells(page, 'a dragged field makes columns', { B3: 'Column Labels', B4: 'Q1', C4: 'Q2', D4: 'Grand Total', B5: '30', C5: '50', D7: '150' });
			await area(page, 'columns', 'Quarter');
			await snap(page, 'pivot');
			const g = await geom(page);
			await select(page, g, 'A5');
			await page.keyboard.press('Control+z');
			await cells(page, 'Undo takes the drag back', { B3: 'Sum of Sales', B4: '80', D4: '' });
			await area(page, 'columns', '');

			await pressMark(page, 'pivot-field-button-2-0');
			await step('the menu lists the items', page.getByTestId('pivot-item-1').waitFor({ timeout: TIMEOUT }));
			await snap(page, 'pivot-menu');
			await page.getByTestId('pivot-item-1').uncheck();
			await page.getByTestId('pivot-menu-ok').click();
			await cells(page, 'the unticked item leaves', { A5: 'Grand Total', B5: '80', A6: '' });
			await select(page, g, 'A3');
			await page.keyboard.press('Alt+ArrowDown');
			await step('Alt+Down opens the same menu', page.getByTestId('pivot-item-all').waitFor({ timeout: TIMEOUT }));
			await page.getByTestId('pivot-item-all').check();
			await page.keyboard.press('Enter');
			await cells(page, 'and brings it back', { A5: 'West', B6: '150' });
			// Catches: a double-click on a number that only says the cell can't be changed.
			const box = await page.getByTestId('cell-B5').boundingBox();
			await page.mouse.dblclick(box.x + box.width / 2, box.y + box.height / 2);
			await cells(page, 'a double-click lists the rows behind the number', { A1: 'Region', D1: 'Sales', A2: 'West', D2: '30', D3: '40', A4: '' });
			// Catches: an undo that goes back to another sheet and leaves the page's selection on the sheet it took away.
			await nameBox(page, 'the list starts at A1', 'A1');
			await page.keyboard.press('Control+z');
			await cells(page, 'Undo takes the list away', { A5: 'West', B6: '150' });
			await nameBox(page, 'back on the number', 'B5');
			return null;
		},
	},
	{
		id: 'xlsx.pivot-edit.refresh-fold-design-save',
		// Catches: a Refresh All that keeps the old numbers, fold boxes that take no press, design commands that change nothing, and a
		// saved report that comes back as plain cells or can't be changed any more.
		fn: async (page) => {
			const name = await insert(page);
			for (const n of [0, 1, 3]) {
				await page.getByTestId(`pivot-field-${n}`).check();
				await area(page, n === 3 ? 'values' : 'rows', ['Region', 'Region,Product', '', 'Sum of Sales'][n]);
			}
			await cells(page, 'two levels of rows', { A4: 'East', A5: 'Bolt', A6: 'Nut', A7: 'West', B4: '80', B10: '150' });

			await sheetTab(page, 'Sales').click();
			await step('the data is on screen', waitCell(page, 'D2', '10'));
			if (await page.getByTestId('pivot-pane').isVisible()) return 'the Fields pane stays open away from the report';
			await select(page, await geom(page), 'D2');
			await page.keyboard.type('110');
			await page.keyboard.press('Enter');
			await step('the number is changed', waitCell(page, 'D2', '110'));
			await tab(page, 'Data').click();
			await cmd(page, 'data.refresh-all').click();
			await sheetTab(page, name).click();
			await cells(page, 'Refresh All works the report out again', { B4: '180', B10: '250' });

			await pressMark(page, 'pivot-drill-3-0');
			await cells(page, 'East is folded up', { A4: 'East', A5: 'West', B5: '70', A8: 'Grand Total' });
			const g = await geom(page);
			await select(page, g, 'A5');
			await tab(page, 'PivotTable Design').click();
			await cmd(page, 'pivot.row-headers').click();
			await step('Row Headers is unticked', pollUntil(page, () => document.querySelector('.ox [data-testid="ribbon-command-pivot.row-headers"]')?.getAttribute('aria-checked'), null, (v) => v === 'false', { timeout: TIMEOUT, label: 'Row Headers' }));

			const saved = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
			await inEl(page, 'xlsx', async (el, sr, a) => { await el.loadBuffer(new Uint8Array(a).buffer, 'pivot-saved.xlsx'); }, saved);
			await step('the saved report opens', sheetTab(page, name).waitFor({ timeout: TIMEOUT }));
			await sheetTab(page, name).click();
			await cells(page, 'as it was, East still folded', { A3: 'Row Labels', A5: 'West', B4: '180', A8: 'Grand Total' });
			await select(page, await geom(page), 'A4');
			await area(page, 'rows', 'Region,Product');
			await page.getByTestId('pivot-chip-rows-1').focus();
			await page.keyboard.press('Delete');
			await area(page, 'rows', 'Region');
			await cells(page, 'and it can be changed', { A5: 'West', A6: 'Grand Total', B6: '250' });
			if ((await shown(page, 'A7')) !== '') return 'the old rows stay under the report';
			return null;
		},
	},
	{
		id: 'xlsx.pivot-edit.group-dates',
		// Catches: a ticked column of dates listed day by day, months of two years added together, a second undo step for the
		// grouping, and a Group shortcut, dialog or menu that changes nothing.
		fn: async (page) => {
			const days = ['Day', '11/3/2025', '12/31/2025', '2/14/2026', '2/1/2026', '7/9/2026'];
			await inEl(page, 'xlsx', async (el, sr, d) => { for (const [row, text] of d.entries()) await el.document.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 0, row, col: 2, text })); }, days);
			await insert(page);
			await page.getByTestId('pivot-field-3').check();
			await area(page, 'values', 'Sum of Sales');
			await page.getByTestId('pivot-field-2').check();
			await area(page, 'rows', 'Years (Day),Quarters (Day),Day');
			await cells(page, 'years, quarters and months', { A4: '2025', B4: '30', A5: 'Qtr4', A6: 'Nov', A7: 'Dec', A8: '2026', B8: '120', A9: 'Qtr1', A10: 'Feb', B10: '70', A12: 'Jul', A13: 'Grand Total', B13: '150' });
			await snap(page, 'pivot-dates');
			const g = await geom(page);
			// A cell that stays in the report when its rows go: the pane follows the active cell.
			await select(page, g, 'A3');
			await page.keyboard.press('Control+z');
			await area(page, 'rows', '');
			await page.keyboard.press('Control+y');
			await area(page, 'rows', 'Years (Day),Quarters (Day),Day');

			await select(page, g, 'A6');
			await page.keyboard.press('Alt+Shift+ArrowRight');
			await step('the shortcut opens Grouping', page.getByTestId('pivot-group').waitFor({ timeout: TIMEOUT }));
			await page.getByTestId('pivot-group-quarters').uncheck();
			await page.keyboard.press('Enter');
			await area(page, 'rows', 'Years (Day),Day');
			await cells(page, 'the quarters leave', { A4: '2025', A5: 'Nov', A7: '2026', A8: 'Feb', B8: '70', A10: 'Grand Total' });
			await page.locator('.pv-f', { hasText: /^Day/ }).click({ button: 'right' });
			await step('the menu opens', page.getByRole('menuitem', { name: 'Ungroup Dates' }).waitFor({ timeout: TIMEOUT }));
			// Catches: a right press that unticks the field under its menu (Safari sends a click after it).
			if (!(await page.locator('.pv-f', { hasText: /^Day/ }).locator('input').isChecked())) return 'the right press unticks the field';
			await page.getByRole('menuitem', { name: 'Ungroup Dates' }).click();
			await area(page, 'rows', 'Day');
			await cells(page, 'every date by itself', { A4: '11/3/2025', A8: '7/9/2026', A9: 'Grand Total', B9: '150' });
			return null;
		},
	},
	{
		id: 'xlsx.pivot-edit.calculated-field-running-total-number-groups',
		// Catches: a Calculated Field dialog that inserts nothing, says nothing of a wrong formula or leaves the field out of Values; a
		// share added up instead of worked out again on the total line; a running total that asks for no base field; numbers that
		// can't be grouped, and any of it lost in the saved file.
		fn: async (page) => {
			const name = await insert(page);
			await page.getByTestId('pivot-field-0').check();
			await area(page, 'rows', 'Region');
			await page.getByTestId('pivot-field-3').check();
			await area(page, 'values', 'Sum of Sales');
			const g = await geom(page);
			await select(page, g, 'A4');
			await tab(page, 'PivotTable Analyze').click();
			await cmd(page, 'pivot.calculated-field').click();
			await page.getByTestId('pivot-calc-name').fill('Tax');
			await page.getByTestId('pivot-calc-formula').fill('=Salez/10');
			await page.keyboard.press('Enter');
			await step('a wrong name is said', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="pivot-calc-error"]')?.textContent, null, (t) => /no field called Salez/.test(t || ''), { timeout: TIMEOUT, label: 'the formula error' }));
			await page.getByTestId('pivot-calc-formula').fill('=IF(');
			await page.getByTestId('pivot-calc-fields').selectOption({ label: 'Sales' });
			await page.getByTestId('pivot-calc-insert').click();
			await page.keyboard.type('>100,0.5,0.1)');
			await page.keyboard.press('Enter');
			await area(page, 'values', 'Sum of Sales,Sum of Tax');
			await cells(page, 'worked out on every line, the total too', { B4: '80', C4: '0.1', C5: '0.1', B6: '150', C6: '0.5' });

			await page.getByTestId('pivot-chip-values-0').click();
			await page.getByRole('menuitem', { name: 'Value Field Settings...' }).click();
			await page.getByTestId('pivot-value-show-as').selectOption('runTotal');
			await step('it asks for a base field', page.getByTestId('pivot-value-base').waitFor({ timeout: TIMEOUT }));
			await page.getByTestId('pivot-value-ok').click();
			await cells(page, 'a running total', { B4: '80', B5: '150', B6: '' });

			// A cell that stays in the report when its rows go: the pane follows the active cell.
			await select(page, g, 'A3');
			await page.getByTestId('pivot-field-0').uncheck();
			await area(page, 'rows', '');
			await page.locator('.pv-f', { hasText: /^Sales/ }).click({ button: 'right' });
			await page.getByRole('menuitem', { name: 'Add to Rows' }).click();
			await area(page, 'rows', 'Sales');
			await select(page, g, 'A4');
			await tab(page, 'PivotTable Analyze').click();
			await cmd(page, 'pivot.group').click();
			await step('Grouping offers the ends of the data', page.getByTestId('pivot-group-by').waitFor({ timeout: TIMEOUT }));
			const ends = [await page.getByTestId('pivot-group-start').inputValue(), await page.getByTestId('pivot-group-end').inputValue()].join();
			if (ends !== '10,50') return `the ends are ${ends}`;
			await page.getByTestId('pivot-group-by').fill('20');
			await page.keyboard.press('Enter');
			await cells(page, 'numbers in steps', { A4: '10-29', A5: '30-50', A6: 'Grand Total' });
			await snap(page, 'pivot-numbers');

			const saved = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
			await inEl(page, 'xlsx', async (el, sr, a) => { await el.loadBuffer(new Uint8Array(a).buffer, 'pivot-saved.xlsx'); }, saved);
			await step('the saved report opens', sheetTab(page, name).waitFor({ timeout: TIMEOUT }));
			await sheetTab(page, name).click();
			await cells(page, 'as it was', { A4: '10-29', A5: '30-50' });
			await select(page, await geom(page), 'A4');
			await page.locator('.pv-f', { hasText: /^Tax/ }).click({ button: 'right' });
			await page.getByRole('menuitem', { name: 'Delete Field' }).click();
			await area(page, 'values', 'Sum of Sales');
			return null;
		},
	},
];

export const runXlsxPivotEditChecks = (browserNames) => runChecks(browserNames, 'xlsx pivot editing', CHECKS, (page, base) => open(page, base, 'Sales', ROWS, 'Region'));

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxPivotEditChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
