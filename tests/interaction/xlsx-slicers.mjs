// SPDX-License-Identifier: MIT
/**
 * Slicers by hand (#1466): Insert > Slicer on a table and on a PivotTable, buttons pressed alone, with Ctrl, Shift and the
 * keyboard, Clear, the settings dialog, undo, Delete, what the host is told, and save then reopen.
 * (Chromium by default; SELECTION_BROWSERS=chromium,webkit,firefox). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-slicers.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { pathToFileURL } from 'node:url';
import { inEl, pollUntil } from './lib.mjs';
import { geom, num, open, runChecks, select, snap, step, text, waitCell } from './xlsx-data-tools.mjs';

const TIMEOUT = 15_000;
const HEAD = ['Region', 'Product', 'Quarter', 'Sales'];
const DATA = [
	['East', 'Bolt', 'Q1', 10],
	['East', 'Nut', 'Q1', 20],
	['West', 'Bolt', 'Q1', 30],
	['West', 'Nut', 'Q2', 40],
	['North', 'Bolt', 'Q2', 50],
];
const ROWS = [HEAD, ...DATA].map((row, r) => row.map((v, c) => (typeof v === 'number' ? num : text)(`${'ABCD'[c]}${r + 1}`, v)));

const cmd = (page, id) => page.locator(`[data-testid="ribbon-command-${id}"]`).locator('visible=true').first();
const tab = (page, name) => page.getByRole('tab', { name, exact: true });
const sheetTab = (page, name) => page.locator('.shbar .sheets [role=tab]', { hasText: new RegExp(`^${name}$`) });
const edit = (page, spec) => inEl(page, 'xlsx', async (el, sr, s) => { await el.document.applyEdit(JSON.stringify(s)); el._tick(); }, spec);

/** The buttons of the slicer `name`, once they are `want`: each button's text, `-` before one that is off. */
const buttons = (page, name, want) =>
	step(`${name} shows ${want}`, pollUntil(page, (n) => {
		const box = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`.xg-slicer[data-slicer="${n}"]`);
		return box ? [...box.querySelectorAll('.xg-sl-item')].map((b) => (b.getAttribute('aria-selected') === 'true' ? '' : '-') + b.textContent).join(' ') : null;
	}, name, (t) => t === want, { timeout: TIMEOUT, label: `the buttons of ${name}` }));
/** Clicks a button, or a tool of the caption (`multi`, `clear`), where it stands on the screen. */
const press = async (page, name, what, modifier) => {
	const box = await page.evaluate(([n, w]) => {
		const s = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`.xg-slicer[data-slicer="${n}"]`);
		const node = s.querySelector(`[data-act="${w}"]`) || [...s.querySelectorAll('.xg-sl-item')].find((b) => b.textContent === w);
		const r = node.getBoundingClientRect();
		return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
	}, [name, what]);
	if (modifier) await page.keyboard.down(modifier);
	await page.mouse.click(box.x, box.y);
	if (modifier) await page.keyboard.up(modifier);
};
/** The rows of the sheet that are on screen, by their headings, once they are `want`. */
const rows = (page, label, want) =>
	step(label, pollUntil(page, () => {
		const out = [];
		for (let r = 1; r <= 6; r++) if (document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-A${r}"]`)) out.push(r);
		return out.join();
	}, null, (t) => t === want, { timeout: TIMEOUT, label: 'the rows shown' }));

const insert = async (page, fields) => {
	await tab(page, 'Insert').click();
	await cmd(page, 'insert.slicer').click();
	await step('the dialog lists the fields', page.getByTestId('slicer-field-0').waitFor({ timeout: TIMEOUT }));
	for (const f of fields) await page.getByTestId(`slicer-field-${f}`).check();
	await page.getByTestId('slicer-ok').click();
};

const CHECKS = [
	{
		id: 'xlsx.slicers-table-press-clear-settings-delete',
		// Catches: a press that filters nothing or the wrong rows, Ctrl or Shift that starts over, a Clear or an Undo that leaves rows
		// hidden, arrows that move the active cell and not the button, and a Delete that empties cells.
		fn: async (page) => {
			await edit(page, { command: 'createTable', sheet: 0, range: 'A1:D6', headers: true });
			await select(page, await geom(page), 'B3');
			await insert(page, [0, 1]);
			await buttons(page, 'Region', 'East North West');
			await buttons(page, 'Product', 'Bolt Nut');
			await snap(page, 'slicers');

			await press(page, 'Region', 'East');
			await buttons(page, 'Region', 'East -North -West');
			await rows(page, 'only East is left', '1,2,3');
			await press(page, 'Region', 'West', 'Control');
			await rows(page, 'Ctrl adds West', '1,2,3,4,5');
			await press(page, 'Region', 'North');
			await press(page, 'Region', 'East', 'Shift');
			await buttons(page, 'Region', 'East North -West');
			await rows(page, 'Shift takes the run', '1,2,3,6');
			await press(page, 'Region', 'clear');
			await rows(page, 'Clear shows every row', '1,2,3,4,5,6');
			await page.keyboard.press('Control+z');
			await rows(page, 'Undo filters again', '1,2,3,6');
			await buttons(page, 'Region', 'East North -West');
			await press(page, 'Region', 'clear');
			await rows(page, 'and Clear again', '1,2,3,4,5,6');

			// The keyboard: the last button pressed has the focus.
			await press(page, 'Product', 'Bolt');
			await buttons(page, 'Product', 'Bolt -Nut');
			const place = () => inEl(page, 'xlsx', (el, sr) => { const s = sr.querySelector('.xg-slicer[data-slicer="Product"]').style; return `${s.left} ${s.top}`; });
			const stood = await place();
			await page.keyboard.press('ArrowDown');
			await page.keyboard.press('Space');
			await buttons(page, 'Product', '-Bolt Nut');
			// Catches: a key pressed in the list that the sheet takes too, so the arrows also push the slicer along.
			if ((await place()) !== stood) return `the arrows moved the slicer from ${stood} to ${await place()}`;
			await rows(page, 'Space presses the button under the arrows', '1,3,5');
			await page.keyboard.press('Alt+c');
			await rows(page, 'Alt+C clears', '1,2,3,4,5,6');

			await tab(page, 'Slicer').click();
			await cmd(page, 'slicer.settings').click();
			await page.getByTestId('slicer-caption').fill('What');
			await page.getByTestId('slicer-descending').check();
			await page.keyboard.press('Enter');
			await buttons(page, 'Product', 'Nut Bolt');
			await step('the caption is the new one', page.locator('.xg-sl-caption', { hasText: /^What$/ }).waitFor({ timeout: TIMEOUT }));
			await page.keyboard.press('Delete');
			await buttons(page, 'Product', null);
			await buttons(page, 'Region', 'East North West');
			await step('the cells keep their text', waitCell(page, 'B3', 'Nut'));
			const left = await inEl(page, 'xlsx', async (el) => (await el.getSlicers()).slicers.map((s) => s.field).join());
			if (left !== 'Region') return `getSlicers lists ${left}`;

			// Catches: Delete that does nothing while the button pressed last has the focus.
			await press(page, 'Region', 'East');
			await buttons(page, 'Region', 'East -North -West');
			await page.keyboard.press('Delete');
			await buttons(page, 'Region', null);
			await page.keyboard.press('Control+z');
			await buttons(page, 'Region', 'East -North -West');

			// Catches: a list that jumps back to its top with the next frame of the grid.
			await edit(page, { command: 'setSlicer', name: 'Region', box: { x: 420, y: 20, w: 180, h: 90 } });
			const list = () => inEl(page, 'xlsx', (el, sr) => { const l = sr.querySelector('.xg-slicer[data-slicer="Region"] .xg-sl-list'); const r = l.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, h: r.height, top: l.scrollTop, most: l.scrollHeight - l.clientHeight }; });
			let l = await list();
			for (const end = Date.now() + TIMEOUT; l.h > 80 && Date.now() < end; l = await list()) await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
			await page.mouse.move(l.x, l.y);
			await page.mouse.wheel(0, 200);
			for (const end = Date.now() + TIMEOUT; !(l.top > 0) && Date.now() < end; l = await list()) await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
			const down = l.top;
			if (!(down > 0)) return `the wheel does not scroll the list: ${JSON.stringify(l)}`;
			await press(page, 'Region', 'West');
			await buttons(page, 'Region', '-East -North West');
			l = await list();
			if (Math.abs(l.top - Math.min(down, l.most)) > 1) return `the list jumped from ${down} to ${l.top} after a press`;
			return null;
		},
	},
	{
		id: 'xlsx.slicers-pivot-field-off-the-report-save-and-reopen',
		// Catches: a PivotTable that ignores a slicer of a field it does not show, a host that is not told, and a saved slicer that comes
		// back without its filter, without its buttons, or dead.
		fn: async (page) => {
			await edit(page, { command: 'createPivotTable', sheet: 0, source: 'Sales!A1:D6', to: 'Sales!G3', rows: ['Region'], values: ['Sales'] });
			await step('the report shows', waitCell(page, 'H7', '150'));
			await inEl(page, 'xlsx', async (el) => {
				el.__told = 0;
				el.addEventListener('nitro-pivot-change', (e) => (el.__told += e.detail.sheets.length));
			});
			await select(page, await geom(page), 'G4');
			await insert(page, [1]);
			await buttons(page, 'Product', 'Bolt Nut');
			await press(page, 'Product', 'Nut');
			await step('East has its nuts only', waitCell(page, 'H4', '20'));
			await step('and the total follows', waitCell(page, 'H6', '60'));
			await snap(page, 'slicer-pivot');
			const told = await inEl(page, 'xlsx', async (el) => el.__told);
			if (told < 2) return `the host was told ${told} times of a new slicer and a press`;

			const saved = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
			await inEl(page, 'xlsx', async (el, sr, a) => { await el.loadBuffer(new Uint8Array(a).buffer, 'slicer-saved.xlsx'); }, saved);
			await step('the saved file opens', sheetTab(page, 'Sales').waitFor({ timeout: TIMEOUT }));
			await buttons(page, 'Product', '-Bolt Nut');
			await step('as it was', waitCell(page, 'H6', '60'));
			await press(page, 'Product', 'Bolt');
			await buttons(page, 'Product', 'Bolt -Nut');
			await step('and it still filters', waitCell(page, 'H7', '90'));
			const now = await inEl(page, 'xlsx', async (el) => JSON.stringify((await el.getPivots()).pivots.map((p) => [p.name, p.rows, p.filtered])));
			return now === '[["PivotTable1",["Region"],["Product"]]]' ? null : `getPivots says ${now}`;
		},
	},
];

export const runXlsxSlicersChecks = (browserNames) => runChecks(browserNames, 'xlsx slicers', CHECKS, (page, base) => open(page, base, 'Sales', ROWS, 'Region'));

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxSlicersChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
