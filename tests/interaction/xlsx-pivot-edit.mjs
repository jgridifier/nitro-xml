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
	const box = await page.getByTestId(id).boundingBox();
	await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
};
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
];

export const runXlsxPivotEditChecks = (browserNames) => runChecks(browserNames, 'xlsx pivot editing', CHECKS, (page, base) => open(page, base, 'Sales', ROWS, 'Region'));

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxPivotEditChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
