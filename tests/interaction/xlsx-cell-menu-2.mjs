// SPDX-License-Identifier: MIT
// Catches: the cell menu's last rows (#1248) not doing their job: Pick From Drop-down List listing numbers, blanks or
// case-duplicates, or a pick that is not one undo step; Define Name… not prefilling the selection's absolute reference,
// closing on a refused name, or defining a name formulas cannot use; Link… / Edit Link… / Open Link / Remove Link rows
// out of step with the cell's link, or Remove Link losing the text. Every wait is on state, never a fixed delay.
// Run: node tests/interaction/xlsx-cell-menu-2.mjs  (SELECTION_BROWSERS=chromium; needs scripts/build-wasm.sh output).
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, pollUntil } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const seed = (page, cells) =>
	inEl(page, 'xlsx', async (el, sr, list) => {
		for (const [row, col, text] of list) await el.document.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 0, row, col, text }));
		el._tick();
	}, cells);
const cellText = (page, ref) =>
	inEl(page, 'xlsx', (el, sr, r) => sr.querySelector(`[data-testid="cell-${r}"]`)?.textContent.trim() ?? null, ref);
const waitCell = (page, ref, want) =>
	pollUntil(page, (r) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`)?.textContent.trim() ?? null, ref, (v) => v === want, { timeout: TIMEOUT, label: `${ref} = ${want}` });
const menuLabels = (page) =>
	inEl(page, 'xlsx', (el, sr) => [...(sr.querySelector('.nx-cx')?.children ?? [])].filter((c) => c.getAttribute('role') !== 'separator').map((c) => c.textContent));
const rightClick = async (page, ref) => {
	// The grid repaints its cells after an edit: wait for a laid-out one rather than the first node found.
	const cell = page.getByTestId(`cell-${ref}`);
	const end = Date.now() + TIMEOUT;
	let box = null;
	while (!box && Date.now() < end) {
		box = await cell.boundingBox().catch(() => null);
		if (!box) await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
	}
	if (!box) throw new Error(`cell ${ref} was not laid out within ${TIMEOUT} ms`);
	await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2, { button: 'right' });
	await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-cx'), null, (v) => v === true, { timeout: TIMEOUT, label: 'cell menu open' });
};
const inDialog = (page, id) => page.getByTestId(id);

const CHECKS = [
	{
		id: 'xlsx.pick-from-list',
		fn: async (page) => {
			// M11:M14 text inside a column of numbers (M15 is 195): the list is the block's distinct text, sorted, case-insensitive.
			await seed(page, [[10, 12, 'pear'], [11, 12, 'Apple'], [12, 12, 'apple'], [13, 12, 'fig']]);
			await waitCell(page, 'M14', 'fig');
			await page.getByTestId('cell-M15').click();
			await rightClick(page, 'M15');
			await page.getByRole('menuitem', { name: 'Pick From Drop-down List…', exact: true }).click();
			await page.getByTestId('pick-list').waitFor({ state: 'visible', timeout: TIMEOUT });
			const got = await page.getByTestId('pick-option').allTextContents();
			if (JSON.stringify(got) !== JSON.stringify(['Apple', 'fig', 'pear'])) return `pick list: ${JSON.stringify(got)}`;
			await page.keyboard.press('ArrowDown');
			await page.keyboard.press('Enter');
			await waitCell(page, 'M15', 'fig');
			await page.keyboard.press('Control+z');
			await waitCell(page, 'M15', '195');
			// Alt+Down on a cell without validation opens the same list; Escape closes it and picks nothing.
			await page.keyboard.press('Alt+ArrowDown');
			await page.getByTestId('pick-list').waitFor({ state: 'visible', timeout: TIMEOUT });
			await page.keyboard.press('Escape');
			await page.getByTestId('pick-list').waitFor({ state: 'detached', timeout: TIMEOUT });
			if ((await cellText(page, 'M15')) !== '195') return 'Escape in the pick list changed the cell';
			return null;
		},
	},
	{
		id: 'xlsx.define-name',
		fn: async (page) => {
			await seed(page, [[19, 9, 'Region'], [20, 9, 'x']]);
			await waitCell(page, 'J21', 'x');
			await page.getByTestId('cell-J21').click();
			await rightClick(page, 'J21');
			await page.getByRole('menuitem', { name: 'Define Name…', exact: true }).click();
			const refers = inDialog(page, 'new-name-refers');
			await refers.waitFor({ state: 'visible', timeout: TIMEOUT });
			const value = await refers.inputValue();
			if (!/^=.*\$J\$21$/.test(value)) return `Refers to: ${value}`;
			if ((await inDialog(page, 'new-name-name').inputValue()) !== 'Region') return 'the label above was not offered as the name';
			await inDialog(page, 'new-name-name').fill('has space');
			await inDialog(page, 'new-name-ok').click();
			await pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=new-name-error]')?.textContent || '', null, (v) => v.length > 0, { timeout: TIMEOUT, label: 'refusal shown' });
			if (!(await inDialog(page, 'new-name-refers').isVisible())) return 'the dialog closed on a refused name';
			await inDialog(page, 'new-name-name').fill('Mine');
			await inDialog(page, 'new-name-ok').click();
			await inDialog(page, 'new-name-name').waitFor({ state: 'detached', timeout: TIMEOUT });
			await seed(page, [[20, 8, '=ROWS(Mine)*10']]);
			await waitCell(page, 'I21', '10');
			return null;
		},
	},
	{
		id: 'xlsx.link-rows-and-remove',
		fn: async (page) => {
			await seed(page, [[24, 12, 'docs']]);
			await waitCell(page, 'M25', 'docs');
			await page.getByTestId('cell-M25').click();
			await rightClick(page, 'M25');
			if (!(await menuLabels(page)).includes('Link…')) return `unlinked cell menu: ${await menuLabels(page)}`;
			await page.getByRole('menuitem', { name: 'Link…', exact: true }).click();
			await inDialog(page, 'link-address').fill('https://example.com/');
			await inDialog(page, 'link-ok').click();
			await inDialog(page, 'link-address').waitFor({ state: 'detached', timeout: TIMEOUT });
			await rightClick(page, 'M25');
			const rows = await menuLabels(page);
			if (rows.includes('Link…') || !['Edit Link…', 'Open Link', 'Remove Link'].every((l) => rows.includes(l))) return `linked cell menu: ${rows}`;
			// The menu closes on the click, but the removal lands later (the dialogs module, then two worker round trips): the
			// edit's own `nitro-edit` event is the state to wait on, or the next menu is built from the link still there.
			await page.evaluate(() => {
				window.__removeEdits = 0;
				document.querySelector('nitro-xlsx').addEventListener('nitro-edit', () => { window.__removeEdits++; });
			});
			await page.getByRole('menuitem', { name: 'Remove Link', exact: true }).click();
			await pollUntil(page, () => window.__removeEdits, null, (v) => v > 0, { timeout: TIMEOUT, label: 'Remove Link edit landed' });
			await pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-cx') === null, null, (v) => v === true, { timeout: TIMEOUT, label: 'menu closed' });
			await rightClick(page, 'M25');
			if (!(await menuLabels(page)).includes('Link…')) return 'Remove Link left the link';
			if ((await cellText(page, 'M25')) !== 'docs') return `Remove Link changed the text: ${await cellText(page, 'M25')}`;
			return null;
		},
	},
];

export async function runXlsxCellMenu2Checks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n').slice(0, 6).join(' | ')}`;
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
	const summary = `xlsx cell menu 2: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxCellMenu2Checks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
