// SPDX-License-Identifier: MIT
/**
 * Working in an Excel table (#1466): the Table Design tab that shows while the active cell is in one (name, size, total
 * row, style options, gallery), typing under and beside it, Tab from row to row, its own filter from the Data tab, and
 * the status bar's totals.
 * (Chromium by default; SELECTION_BROWSERS=chromium,webkit,firefox). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-table-design.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { pathToFileURL } from 'node:url';
import { pollUntil } from './lib.mjs';
import { geom, num, open, runChecks, select, shown, snap, step, text, waitCell, waitSelection } from './xlsx-data-tools.mjs';

const TIMEOUT = 15_000;

/** A1:C4 a list of parts, with a note two rows under it. */
const ROWS = [
	[text('A1', 'Item'), text('B1', 'Price'), text('C1', 'Qty')],
	[text('A2', 'Bolt'), num('B2', 2), num('C2', 10)],
	[text('A3', 'Nut'), num('B3', 3), num('C3', 20)],
	[text('A4', 'Cog'), num('B4', 5), num('C4', 30)],
	[],
	[text('A6', 'note')],
];

const cmd = (page, id) => page.locator(`[data-testid="ribbon-command-${id}"]`).locator('visible=true').first();
const tab = (page, name) => page.getByRole('tab', { name, exact: true });
/** The state the grid carries for the table under the active cell. */
const table = (page, want, label) =>
	step(label, pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-root').dataset.table || '', null, (raw) => want(raw ? JSON.parse(raw) : null), { timeout: TIMEOUT, label }));
const type = async (page, keys) => {
	await page.keyboard.type(keys);
	await page.keyboard.press('Enter');
};
/** The list as a table, with its first data cell active and Table Design open. */
const opener = async (page, base) => {
	await open(page, base, 'Parts', ROWS, 'Item');
	const g = await geom(page);
	await select(page, g, 'A2');
	await page.keyboard.press('Control+t');
	await page.getByTestId('table-ok').click();
	await step('the dialog closes', page.getByTestId('table-dialog').waitFor({ state: 'detached', timeout: TIMEOUT }));
	await table(page, (t) => t && t.range === 'A1:C4', 'the list is a table');
};

const CHECKS = [
	{
		id: 'xlsx.table-design.shows-in-a-table-and-its-checks-follow-it',
		// Catches: no Table Design tab, one that stays after the cursor leaves, checks that do not show the table's state or do
		// nothing, a total that is wrong, and a name box that keeps a refused name.
		fn: async (page) => {
			const g = await geom(page);
			await step('the tab is there', tab(page, 'Table Design').waitFor({ state: 'visible', timeout: TIMEOUT }));
			await select(page, g, 'F9');
			await step('it goes with the table', tab(page, 'Table Design').waitFor({ state: 'detached', timeout: TIMEOUT }));
			await select(page, g, 'B3');
			await tab(page, 'Table Design').click();
			const checks = {};
			for (const id of ['total-row', 'banded-rows', 'filter-button', 'first-column']) checks[id] = await cmd(page, `table.${id}`).getAttribute('aria-checked');
			if (JSON.stringify(checks) !== '{"total-row":"false","banded-rows":"true","filter-button":"true","first-column":"false"}') return JSON.stringify(checks);
			await cmd(page, 'table.total-row').click();
			await step('the total row adds up', waitCell(page, 'C5', '60'));
			await step('Total', waitCell(page, 'A5', 'Total'));
			await table(page, (t) => t.totalsRow && t.range === 'A1:C5', 'the table has a total row');
			await snap(page, 'table-design');
			if ((await cmd(page, 'table.total-row').getAttribute('aria-checked')) !== 'true') return 'Total Row is not ticked';
			const name = cmd(page, 'table.name');
			if ((await name.inputValue()) !== 'Table1') return `name box: ${await name.inputValue()}`;
			await name.fill('two words');
			await page.keyboard.press('Enter');
			await step('the reason shows', page.getByTestId('home-refusal').filter({ hasText: 'no spaces' }).waitFor({ timeout: TIMEOUT }));
			await page.getByTestId('home-refusal-ok').click();
			await step('a bad name goes back', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-root').dataset.table, null, (raw) => JSON.parse(raw).name === 'Table1', { timeout: TIMEOUT, label: 'Table1' }));
			await name.fill('Parts_list');
			await page.keyboard.press('Enter');
			await table(page, (t) => t.name === 'Parts_list', 'the table is renamed');
			await page.keyboard.press('Control+z');
			await table(page, (t) => t.name === 'Table1', 'focus is back on the sheet, and Undo takes the name back');
			await page.keyboard.press('Control+z');
			await step('and the total row', waitCell(page, 'A5', ''));
			return (await shown(page, 'A6')) === 'note' ? null : `A6="${await shown(page, 'A6')}"`;
		},
	},
	{
		id: 'xlsx.table-design.a-box-taken-as-the-message-closes-keeps-the-keys',
		// Catches: a name typed right after OK in the "no spaces" message landing in the sheet, because the message's late close event
		// took the focus back from the box.
		fn: async (page) => {
			await tab(page, 'Table Design').click();
			await cmd(page, 'table.name').fill('two words');
			await page.keyboard.press('Enter');
			await step('the reason shows', page.getByTestId('home-refusal').waitFor({ timeout: TIMEOUT }));
			// OK and the box in one task: the close event is still to come when the box takes the focus.
			const box = await cmd(page, 'table.name').elementHandle();
			await page.getByTestId('home-refusal-ok').evaluate((ok, input) => {
				ok.click();
				input.focus();
			}, box);
			await step('the message closes', page.getByTestId('home-refusal').waitFor({ state: 'detached', timeout: TIMEOUT }));
			await page.keyboard.type('Parts_list');
			await page.keyboard.press('Enter');
			await table(page, (t) => t && t.name === 'Parts_list', 'the table is renamed');
			return null;
		},
	},
	{
		id: 'xlsx.table-design.resize-and-styles',
		// Catches: Resize Table closing on a range it refuses, or losing the table, and a style pick that asks for a range.
		fn: async (page) => {
			await tab(page, 'Table Design').click();
			await cmd(page, 'table.resize').click();
			const box = page.getByTestId('cl-range');
			if ((await box.inputValue()) !== 'A1:C4') return `range box: ${await box.inputValue()}`;
			await box.fill('A2:C4');
			await page.keyboard.press('Enter');
			await step('the reason shows', page.getByTestId('table-size-dialog').filter({ hasText: 'must stay in row 1' }).waitFor({ timeout: TIMEOUT }));
			await box.fill('A1:D5');
			await page.keyboard.press('Enter');
			await step('the dialog closes', page.getByTestId('table-size-dialog').waitFor({ state: 'detached', timeout: TIMEOUT }));
			await table(page, (t) => t.range === 'A1:D5', 'the table is A1:D5');
			await step('the new column has a name', waitCell(page, 'D1', 'Column1'));
			await cmd(page, 'table.styles').click();
			await page.getByTestId('table-gallery').getByRole('menuitem', { name: 'Table Style Light 9', exact: true }).click();
			await table(page, (t) => t.style === 'TableStyleLight9', 'the style changed');
			return null;
		},
	},
	{
		id: 'xlsx.table-design.typing-grows-it-and-tab-adds-rows',
		// Catches: an entry under or beside a table left outside it, a formula that fills only its own cell, Tab running on past
		// the last column, and no new row after the last cell.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'D2');
			await type(page, '=B2*C2');
			await step('the formula fills the column', waitCell(page, 'D4', '150'));
			await step('the column has a name', waitCell(page, 'D1', 'Column1'));
			await select(page, g, 'A5');
			await type(page, 'Gear');
			await select(page, g, 'B5');
			await page.keyboard.type('7');
			await page.keyboard.press('Tab');
			await page.keyboard.type('2');
			await page.keyboard.press('Tab');
			await step('the new row has the formula', waitCell(page, 'D5', '14'));
			await step('D5 is next', waitSelection(page, 'D5'));
			await page.keyboard.press('Tab');
			await step('Tab in the last cell goes to a new row', waitSelection(page, 'A6'));
			await step('the note moved down for it', waitCell(page, 'A7', 'note'));
			await table(page, (t) => t && t.range === 'A1:D6', 'the table took the row in');
			await snap(page, 'table-grown');
			await page.keyboard.press('Shift+Tab');
			await step('Shift+Tab goes back a row', waitSelection(page, 'D5'));
			await page.keyboard.press('Control+z');
			await step('Undo takes the row out', waitCell(page, 'A6', 'note'));
			return null;
		},
	},
	{
		id: 'xlsx.table-design.filter-on-the-data-tab-is-the-tables',
		// Catches: Data > Filter in a table adding a second filter over it, Clear greyed while the table is filtered, and no count.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'A3');
			await tab(page, 'Data').click();
			if ((await cmd(page, 'data.filter').getAttribute('aria-pressed')) !== 'true') return 'Filter is not pressed in a table';
			await page.evaluate(async () => {
				const el = document.querySelector('nitro-xlsx');
				await el.document.applyEdit(JSON.stringify({ command: 'filterByCellValue', sheet: 0, row: 2, col: 0 }));
				el._tick();
			});
			await table(page, (t) => t && t.found === '1 of 3 records found', 'the table counts what is on show');
			await step('only Nut shows', waitCell(page, 'A4', ''));
			const clear = cmd(page, 'data.filter-clear');
			await step('Clear is on', pollUntil(page, () => document.querySelector('.ox [data-testid="ribbon-command-data.filter-clear"]')?.disabled, null, (v) => v === false, { timeout: TIMEOUT, label: 'Clear' }));
			await clear.click();
			await step('every row is back', waitCell(page, 'A4', 'Cog'));
			await cmd(page, 'data.filter').click();
			await table(page, (t) => t && t.filterButton === false, 'Filter takes the buttons away');
			return null;
		},
	},
	{
		id: 'xlsx.autocomplete.finishes-an-entry-of-the-column',
		// Catches: an entry of the column not offered while it is typed again, the offered part not shown as selected, and
		// Backspace unable to turn it down.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'A5');
			await page.keyboard.type('bo');
			const marked = () => pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-edit-marked')?.textContent || '', null, (t) => t === 'lt', { timeout: TIMEOUT, label: 'the rest is offered' });
			await step('Bolt is offered', marked());
			await snap(page, 'autocomplete');
			await page.keyboard.press('Enter');
			await step('Enter takes it as the column spells it', waitCell(page, 'A5', 'Bolt'));
			await page.keyboard.press('Control+z');
			await page.keyboard.press('Control+z');
			await step('Undo', waitCell(page, 'A5', ''));
			await select(page, g, 'A5');
			await page.keyboard.type('bo');
			await step('offered again', marked());
			await page.keyboard.press('Backspace');
			await page.keyboard.press('Enter');
			await step('Backspace turns it down', waitCell(page, 'A5', 'bo'));
			return null;
		},
	},
	{
		id: 'xlsx.status-bar.adds-up-what-is-selected-and-paging-goes-sideways',
		// Catches: no Average, Count and Sum for a selection, values that stay after the cells change, and Alt+PageDown not
		// moving a screen to the right.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'B2');
			await page.keyboard.press('Shift+ArrowDown');
			await page.keyboard.press('Shift+ArrowDown');
			await step('B2:B4 is selected', waitSelection(page, 'B2:B4'));
			const bar = (want) => step(want, pollUntil(page, () => document.querySelector('.ox [data-sel-stats]')?.textContent.trim() || '', null, (t) => t.includes(want), { timeout: TIMEOUT, label: want }));
			await bar('Count: 3');
			await bar('Sum: 10');
			await page.keyboard.press('Alt+PageDown');
			await step('a screen to the right', pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => /^[F-Z][A-Z]?2$/.test(s), { timeout: TIMEOUT, label: 'selection moved right' }));
			await page.keyboard.press('Alt+PageUp');
			await step('and back', waitSelection(page, 'B2'));
			return null;
		},
	},
];

export const runXlsxTableDesignChecks = (browserNames) => runChecks(browserNames, 'xlsx table design', CHECKS, opener);

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxTableDesignChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
