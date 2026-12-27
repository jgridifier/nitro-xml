// SPDX-License-Identifier: MIT
/**
 * Data > Text to Columns, Flash Fill, Remove Duplicates, Subtotal and What-If Analysis (Goal Seek, Data Table) (#1466): each dialog opened from
 * the ribbon, filled in with the mouse and keyboard, run as one undo step, with focus back on the sheet afterwards; and
 * Data > Outline: grouping rows, the buttons beside the headers, and the level numbers. Home: indent and orientation. File: New workbook.
 * (Chromium by default; SELECTION_BROWSERS=chromium,webkit,firefox). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-data-tools.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { pollUntil } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';

export const text = (ref, s) => `<c r="${ref}" t="inlineStr"><is><t>${s}</t></is></c>`;
/** The same in bold, as a list's headings usually are: that is how a heading row is told from the rows under it. */
const bold = (ref, s) => text(ref, s).replace('<c ', '<c s="1" ');
export const num = (ref, v) => `<c r="${ref}"><v>${v}</v></c>`;
/**
 * A1:B6 a list with repeats; D1:D2 "First,Last" text; F1:G3 price, units and their product; I1:K3 a grid for a data
 * table (I1 reads G3).
 */
const toolsRows = [
	[bold('A1', 'Name'), bold('B1', 'City'), text('D1', 'Ann,007'), text('F1', 'Price'), num('G1', 10), '<c r="I1"><f>G3</f><v>40</v></c>', num('J1', 5), num('K1', 6)],
	[text('A2', 'Bolt'), text('B2', 'Oslo'), text('D2', 'Bo,012'), text('F2', 'Units'), num('G2', 4), num('I2', 100)],
	[text('A3', 'bolt'), text('B3', 'Oslo'), text('F3', 'Total'), '<c r="G3"><f>G1*G2</f><v>40</v></c>', num('I3', 200)],
	[text('A4', 'Nut'), text('B4', 'Rome')],
	[text('A5', 'Bolt'), text('B5', 'Rome')],
	[text('A6', 'Screw'), text('B6', 'Oslo')],
];
/** A one-sheet workbook of `rows` (each a list of `text` / `num` cells). */
export const workbook = (sheet, rows) => {
	const sheetData = rows.map((cells, i) => `<row r="${i + 1}">${cells.join('')}</row>`).join('');
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="${sheet}" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf/><xf fontId="1" applyFont="1"/></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', `${XML}<worksheet ${NS}><sheetData>${sheetData}</sheetData></worksheet>`],
	]);
};

export const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

/** Open `/xlsx-full.html` with a workbook whose sheet is `sheet` and whose A1 shows `first`. */
export const open = async (page, base, sheet = 'Tools', rows = toolsRows, first = 'Name') => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step('viewer is up', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c') && el.shadowRoot.querySelector('.xfb-name'));
	}, null, { timeout: 60_000, polling: 'raf' }));
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
	});
	await page.locator('input[type=file]').setInputFiles({ name: 'tools.xlsx', mimeType: 'application/octet-stream', buffer: workbook(sheet, rows) });
	await step('workbook opens', pollUntil(page, () => {
		const el = document.querySelector('nitro-xlsx');
		return [...el.shadowRoot.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim()).join();
	}, null, (t) => t === sheet, { timeout: TIMEOUT, label: 'sheet tabs' }));
	// The grid is this workbook's (not the demo's, whose geometry differs) once its first cell is painted.
	await step('the workbook is painted', waitCell(page, 'A1', first));
};

/** Centre of every column and row header, in client pixels. */
export const geom = (page) =>
	page.evaluate(() => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const m = (s, a, b) => [...sr.querySelectorAll(s)].map((e) => { const r = e.getBoundingClientRect(); return [r[a], r[b]]; }).sort((p, q) => p[0] - q[0]); // frozen headers come last in the grid
		return { cols: m('.xg-hdr-col .xg-hd', 'x', 'width'), rows: m('.xg-hdr-row .xg-hd', 'y', 'height') };
	});
const COL = (ref) => ref.charCodeAt(0) - 65;
const point = (g, ref) => {
	const c = COL(ref);
	const r = Number(ref.slice(1)) - 1;
	return { x: g.cols[c][0] + g.cols[c][1] / 2, y: g.rows[r][0] + g.rows[r][1] / 2 };
};
/** What a cell shows ('' when nothing is painted for it). */
export const shown = (page, ref) =>
	page.evaluate((r) => { const n = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid=cell-${r}]`); return n ? n.textContent.trim() : ''; }, ref);
export const waitCell = (page, ref, want) =>
	pollUntil(page, (r) => { const n = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid=cell-${r}]`); return n ? n.textContent.trim() : ''; }, ref, (t) => t === want, { timeout: TIMEOUT, label: `${ref} shows "${want}"` });
export const waitSelection = (page, want) =>
	pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === want, { timeout: TIMEOUT, label: `selection is ${want}` });
/** Click a cell and wait until the engine has selected it. */
export const select = async (page, g, ref) => {
	const p = point(g, ref);
	await page.mouse.click(p.x, p.y);
	await step(`${ref} is selected`, waitSelection(page, ref));
};
/** SHOTS=<dir> keeps a picture of the states a person would look at (for a PR); nothing else reads it. */
export const snap = (page, name) => (process.env.SHOTS ? page.screenshot({ path: join(process.env.SHOTS, `${name}.png`) }) : null);
/** Data tab, then one of its buttons (or an entry of What-If Analysis). */
const press = async (page, id, entry) => {
	await page.getByRole('tab', { name: 'Data', exact: true }).click();
	await page.locator(`[data-testid="ribbon-command-${id}"]`).locator('visible=true').first().click();
	if (entry) await page.getByRole('menuitem', { name: entry, exact: true }).click();
};
const opened = (page, id) => step(`${id} opens`, page.getByTestId(id).waitFor({ state: 'visible', timeout: TIMEOUT }));
const closed = (page, id) => step(`${id} closes`, page.getByTestId(id).waitFor({ state: 'detached', timeout: TIMEOUT }));
const says = (page, id, t) => step(`${id} says "${t}"`, page.getByTestId(id).filter({ hasText: t }).waitFor({ state: 'visible', timeout: TIMEOUT }));

const CHECKS = [
	{
		id: 'xlsx.data-tools.flash-fill-follows-one-example-and-says-when-there-is-no-pattern',
		// Catches: Ctrl+E left to the browser, a fill that overwrites the example or needs the mouse, more than one undo step, and a
		// silent nothing when no pattern fits.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'C2');
			await page.keyboard.type('Oslo: Bolt');
			await page.keyboard.press('Enter');
			await step('the next cell is active', waitSelection(page, 'C3'));
			await page.keyboard.press('Control+e');
			await step('the row below follows the example', waitCell(page, 'C3', 'Oslo: bolt'));
			await step('to the end of the list', waitCell(page, 'C6', 'Oslo: Screw'));
			await snap(page, 'flash-fill');
			await page.keyboard.press('Control+z');
			await step('one Undo takes them back', waitCell(page, 'C6', ''));
			if ((await shown(page, 'C2')) !== 'Oslo: Bolt') return 'Undo took the example too';
			await page.keyboard.type('something else');
			await page.keyboard.press('Enter');
			await press(page, 'data.flash-fill');
			await says(page, 'name-box-alert-text', 'No pattern was found');
			await page.getByTestId('name-box-alert-ok').click();
			await closed(page, 'name-box-alert');
			return null;
		},
	},
	{
		id: 'xlsx.file.new-workbook-is-empty-and-ready-to-type-in',
		// Catches: no New in the File menu, a file the engine refuses, and a new workbook that still shows the old cells.
		fn: async (page) => {
			await page.getByRole('button', { name: 'File', exact: true }).click();
			await page.getByTestId('file-new').click();
			await step('one empty sheet', pollUntil(page, () => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				return `${[...sr.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim()).join()}|${[...sr.querySelectorAll('[data-testid^=cell-]')].map((c) => c.textContent.trim()).join('')}`;
			}, null, (t) => t === 'Sheet1|', { timeout: TIMEOUT, label: 'sheet and cells' }));
			await step('it can be edited', page.waitForFunction(() => { const d = document.querySelector('nitro-xlsx').document; return d && !d._eR; }, null, { timeout: TIMEOUT, polling: 'raf' }));
			await select(page, await geom(page), 'B2');
			await page.keyboard.type('=2+3');
			await page.keyboard.press('Enter');
			await step('it calculates', waitCell(page, 'B2', '5'));
			return null;
		},
	},
	{
		id: 'xlsx.data-tools.remove-duplicates-counts-first-then-removes-in-one-undo-step',
		// Catches: no button on the Data tab, a header row offered for removal, a count that does not follow the ticked columns,
		// a result other than the count promised, focus left on the ribbon (Ctrl+Z then does nothing), and more than one undo step.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'A2');
			await press(page, 'data.remove-duplicates');
			await opened(page, 'remove-duplicates');
			await says(page, 'rd-count', '1 duplicate row will be removed. 4 will stay.');
			const names = await page.locator('[data-testid=remove-duplicates] .cols label').allTextContents();
			if (names.join() !== 'Name,City') return `columns: ${names.join()}`;
			await snap(page, 'remove-duplicates');
			await page.getByTestId('rd-col-B').uncheck();
			await says(page, 'rd-count', '2 duplicate rows will be removed. 3 will stay.');
			await page.getByTestId('rd-none').click();
			await says(page, 'remove-duplicates-error', 'at least one column');
			await page.getByTestId('rd-col-A').check();
			await says(page, 'rd-count', '2 duplicate rows');
			await page.getByTestId('remove-duplicates-ok').click();
			await says(page, 'name-box-alert-text', '2 duplicate values found and removed; 3 unique values remain.');
			await page.getByTestId('name-box-alert-ok').click();
			await closed(page, 'name-box-alert');
			await step('Screw moved up to A4', waitCell(page, 'A4', 'Screw'));
			if ((await shown(page, 'A5')) !== '' || (await shown(page, 'D2')) !== 'Bo,012') return `A5="${await shown(page, 'A5')}" D2="${await shown(page, 'D2')}"`;
			await page.keyboard.press('Control+z');
			await step('one Undo brings the rows back', waitCell(page, 'A6', 'Screw'));
			return (await shown(page, 'A3')) === 'bolt' ? null : `after Undo A3="${await shown(page, 'A3')}"`;
		},
	},
	{
		id: 'xlsx.data-tools.text-to-columns-previews-keeps-zeros-and-asks-before-replacing',
		// Catches: a delimiter that is not guessed from the data, a preview that does not match, a Text column losing its leading
		// zeros, and data to the right replaced without asking.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'D1');
			await page.keyboard.press('Shift+ArrowDown');
			await step('D1:D2 is selected', waitSelection(page, 'D1:D2'));
			await press(page, 'data.text-to-columns');
			await opened(page, 'text-to-columns');
			await step('comma is guessed', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=tc-comma]').checked, null, (v) => v, { timeout: TIMEOUT, label: 'comma' }));
			await page.getByTestId('tc-format-2').selectOption('text');
			await snap(page, 'text-to-columns');
			const cells = await page.locator('[data-testid=tc-preview] tbody td').allTextContents();
			if (cells.join() !== 'Ann,007,Bo,012') return `preview: ${cells.join()}`;
			await page.getByTestId('tc-destination').fill('F5');
			await page.getByTestId('text-to-columns-ok').click();
			await closed(page, 'text-to-columns');
			await step('F5 is Ann', waitCell(page, 'F5', 'Ann'));
			await step('G6 is 012', waitCell(page, 'G6', '012'));
			await page.keyboard.press('Control+z');
			await step('one Undo clears the split', waitCell(page, 'G6', ''));
			// Undo selects the cells it changed, as Excel does; Text to Columns takes one column.
			await select(page, g, 'D1');
			await page.keyboard.press('Shift+ArrowDown');
			await step('D1:D2 is selected again', waitSelection(page, 'D1:D2'));
			await press(page, 'data.text-to-columns');
			await opened(page, 'text-to-columns');
			await page.getByTestId('tc-destination').fill('F1');
			await page.getByTestId('text-to-columns-ok').click();
			await opened(page, 'clip-replace');
			await page.getByTestId('clip-replace-cancel').click();
			await closed(page, 'clip-replace');
			if ((await shown(page, 'F1')) !== 'Price') return `F1="${await shown(page, 'F1')}" after Cancel`;
			await page.keyboard.press('Escape');
			await closed(page, 'text-to-columns');
			return null;
		},
	},
	{
		id: 'xlsx.data-tools.goal-seek-and-data-table',
		// Catches: Goal Seek writing its answer before OK, an answer that does not give the target, a bad reference closing the
		// dialog, and a data table that stays blank or does not follow its inputs.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'G3');
			await press(page, 'what-if', 'Goal Seek...');
			await opened(page, 'goal-seek');
			await page.getByTestId('gs-target').fill('100');
			await page.getByTestId('gs-input').fill('G3');
			await page.keyboard.press('Enter');
			await says(page, 'goal-seek-error', 'Cell must contain a value.');
			await page.getByTestId('gs-input').fill('$G$1');
			await page.keyboard.press('Enter');
			await says(page, 'gs-status', 'found a solution');
			await snap(page, 'goal-seek');
			if ((await shown(page, 'G1')) !== '10') return `G1="${await shown(page, 'G1')}" before OK`;
			await page.keyboard.press('Enter');
			await closed(page, 'goal-seek');
			await step('G1 is 25', waitCell(page, 'G1', '25'));
			await step('G3 is 100', waitCell(page, 'G3', '100'));
			await select(page, g, 'I1');
			await page.keyboard.press('Shift+ArrowDown');
			await page.keyboard.press('Shift+ArrowDown');
			await page.keyboard.press('Shift+ArrowRight');
			await page.keyboard.press('Shift+ArrowRight');
			await step('I1:K3 is selected', waitSelection(page, 'I1:K3'));
			await press(page, 'what-if', 'Data Table...');
			await opened(page, 'data-table');
			await page.getByTestId('dt-row').fill('G2');
			await page.getByTestId('dt-col').fill('G1');
			await page.keyboard.press('Enter');
			await closed(page, 'data-table');
			await step('J2 is 5 x 100', waitCell(page, 'J2', '500'));
			await step('K3 is 6 x 200', waitCell(page, 'K3', '1200'));
			await snap(page, 'data-table');
			await page.keyboard.press('Control+z');
			await step('one Undo removes the table', waitCell(page, 'K3', ''));
			return null;
		},
	},
	{
		id: 'xlsx.data-tools.group-rows-shows-buttons-that-hide-and-show-them',
		// Catches: Alt+Shift+Right doing nothing, no buttons beside the headers, a button drawn over the sheet instead of beside
		// it, a press that hides the wrong rows or takes the keyboard from the sheet, and Undo leaving the buttons behind.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'A2');
			await page.keyboard.press('Shift+ArrowDown');
			await page.keyboard.press('Shift+ArrowDown');
			await step('A2:A4 is selected', waitSelection(page, 'A2:A4'));
			await page.keyboard.press('Alt+Shift+ArrowRight');
			await opened(page, 'outline-axis');
			await page.keyboard.press('Enter');
			await closed(page, 'outline-axis');
			const button = page.getByTestId('outline-row-5-1');
			await step('the button of rows 2 to 4 is at row 5', button.waitFor({ state: 'visible', timeout: TIMEOUT }));
			await snap(page, 'group-open');
			await step('the button is beside its row', pollUntil(page, () => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				const b = sr.querySelector('[data-testid=outline-row-5-1]').getBoundingClientRect();
				const h = sr.querySelector('.xg-hdr-row .xg-hd[data-index="4"]').getBoundingClientRect();
				return b.right <= h.left + 1 && Math.abs((b.top + b.bottom) / 2 - (h.top + h.bottom) / 2) <= 3;
			}, null, (v) => v, { timeout: TIMEOUT, label: 'button position' }));
			await button.click();
			await step('rows 2 to 4 are hidden', waitCell(page, 'A3', ''));
			if ((await shown(page, 'A5')) !== 'Bolt') return `A5="${await shown(page, 'A5')}" with rows 2 to 4 hidden`;
			await snap(page, 'group-closed');
			await page.getByTestId('outline-row-level-2').click();
			await step('level 2 shows them', waitCell(page, 'A3', 'bolt'));
			await page.keyboard.press('Control+z');
			await step('Undo closes the group again', waitCell(page, 'A3', ''));
			await page.keyboard.press('Control+z');
			await page.keyboard.press('Control+z');
			await step('Undo of Group takes the buttons away', button.waitFor({ state: 'detached', timeout: TIMEOUT }));
			return (await shown(page, 'A3')) === 'bolt' ? null : `A3="${await shown(page, 'A3')}" after undoing everything`;
		},
	},
	{
		id: 'xlsx.data-tools.subtotal-adds-totals-groups-the-rows-and-takes-them-out-again',
		// Catches: no Subtotal button, a dialog that opens without the list's own headers, totals in the wrong rows, no buttons
		// to close the groups, more than one undo step, and Remove All leaving rows or groups behind.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'A2');
			await press(page, 'data.subtotal');
			await opened(page, 'subtotal');
			const by = await page.getByTestId('st-by').locator('option').allTextContents();
			if (by.join() !== 'Name,City') return `columns: ${by.join()}`;
			if ((await page.getByTestId('st-function').inputValue()) !== 'count') return 'a text column is not counted by default';
			if (!(await page.getByTestId('subtotal-remove').isDisabled())) return 'Remove All is on with nothing to remove';
			await snap(page, 'subtotal');
			await page.getByTestId('subtotal-ok').click();
			await closed(page, 'subtotal');
			await step('the first group is counted', waitCell(page, 'B4', '2'));
			await step('the grand total is under the list', waitCell(page, 'A11', 'Grand Count'));
			if ((await shown(page, 'A4')) !== 'Bolt Count' || (await shown(page, 'B11')) !== '5') return `A4="${await shown(page, 'A4')}" B11="${await shown(page, 'B11')}"`;
			await page.getByTestId('outline-row-level-2').click();
			await step('level 2 keeps only the totals', waitCell(page, 'A3', ''));
			if ((await shown(page, 'A4')) !== 'Bolt Count') return 'the totals went with the rows';
			await snap(page, 'subtotal-closed');
			await page.keyboard.press('Control+z');
			await step('Undo opens the groups', waitCell(page, 'A3', 'bolt'));
			await page.keyboard.press('Control+z');
			await step('one Undo takes every total out', waitCell(page, 'A4', 'Nut'));
			await page.keyboard.press('Control+y');
			await step('Redo', waitCell(page, 'A4', 'Bolt Count'));
			await press(page, 'data.subtotal');
			await opened(page, 'subtotal');
			await page.getByTestId('subtotal-remove').click();
			await closed(page, 'subtotal');
			await step('Remove All closes the rows up', waitCell(page, 'A6', 'Screw'));
			// The outline is drawn after the frame that shows the cells.
			await step('the groups are gone', page.getByTestId('outline-row-level-2').waitFor({ state: 'detached', timeout: TIMEOUT }));
			return null;
		},
	},
	{
		id: 'xlsx.home.indent-and-orientation',
		// Catches: no indent or orientation buttons on Home, a press that does not move the text, turned text cut off by a
		// one-line row, and a second pick of the same angle not turning it back.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'A2');
			const at = () => page.evaluate(() => {
				const n = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-A2]');
				const r = document.createRange();
				r.selectNodeContents(document.createTreeWalker(n, NodeFilter.SHOW_TEXT).nextNode());
				return { x: r.getBoundingClientRect().x, h: n.getBoundingClientRect().height };
			});
			const row = () => geom(page).then((v) => v.rows[1][1]);
			const before = await at();
			await page.locator('[data-testid="ribbon-command-home.indent-increase"]').click();
			const moved = async (test, label) => {
				const end = Date.now() + TIMEOUT;
				while (!(await test())) {
					if (Date.now() > end) throw new Error(label);
					await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
				}
			};
			await moved(async () => (await at()).x > before.x + 4, 'the text did not move right');
			await page.locator('[data-testid="ribbon-command-home.indent-decrease"]').click();
			await moved(async () => Math.abs((await at()).x - before.x) < 2, 'the text did not move back');
			const level = await row();
			const turn = async () => {
				await page.locator('[data-testid="ribbon-command-home.orientation"]').click();
				await page.getByRole('menuitem', { name: 'Rotate Text Up', exact: true }).click();
			};
			await turn();
			await moved(async () => (await row()) > level + 8, 'the row did not grow for the turned text');
			await snap(page, 'orientation-up');
			await turn();
			await moved(async () => Math.abs((await row()) - level) < 2, 'the row did not go back to one line');
			return null;
		},
	},
];

/** Run `checks` ({ id, fn }) each on a fresh page that `opener` got ready; `title` heads the summary. */
export async function runChecks(browserNames, title, checks, opener) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of checks.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
						await opener(page, server.url);
						msg = await c.fn(page, server);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
					if (msg && process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, `${c.id}@${name}.png`) });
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
	const summary = `${title}: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

export const runXlsxDataToolsChecks = (browserNames) => runChecks(browserNames, 'xlsx data tools', CHECKS, (page, base) => open(page, base));

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxDataToolsChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
