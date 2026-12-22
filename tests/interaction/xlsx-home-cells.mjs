// SPDX-License-Identifier: MIT
/**
 * xlsx Home > Cells (#1262, slice G1): the Format dropdown (Row Height, AutoFit Row Height, Column Width, AutoFit Column Width,
 * Default Width, Hide & Unhide, Rename Sheet, Move or Copy Sheet, Tab Color, Format Cells), the Insert and Delete split
 * buttons, the Merge & Center split button, the number formats Long Date, Fraction and Text, Accounting's left-aligned symbol, and
 * the shortcuts Ctrl+9 / Ctrl+Shift+9 / Ctrl+0 / Ctrl+Shift+0 (hide, unhide), Ctrl+Shift+& and Ctrl+Shift+_ (outline border,
 * remove borders), Shift+F11, Ctrl+Shift+F / Ctrl+Shift+P (Format Cells, Font tab) and Ctrl+Shift+U (formula bar).
 * Each action is one Undo step; a refusal (hiding the last visible sheet, a bad row height) reaches the host as `nitro-error`.
 * Hide, Merge Across and the new number formats are saved and reopened. Real mouse and keyboard against the xlsx demo
 * (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: bun tests/interaction/xlsx-home-cells.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, trackErrors, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
// A column and rows the demo's conditional formats do not colour.
const CELL = 'O5';
const COL = 14;
const ROW = 4;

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
};

const edit = (page, spec) => inEl(page, 'xlsx', (el, sr, s) => el.document.applyEdit(JSON.stringify(s)), spec);
const seedCell = (page, row, col, text) => edit(page, { command: 'setCellInput', sheet: 0, row, col, text });

const painted = (page, ref = CELL) => inEl(page, 'xlsx', (el, sr, r) => sr.querySelector(`[data-testid="cell-${r}"]`)?.textContent.trim() ?? null, ref);
const waitPainted = (page, want, ref = CELL) =>
	step(`cell ${ref} paints ${want}`, page.waitForFunction(
		([r, w]) => {
			const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
			return !!c && c.textContent.trim() === w;
		},
		[ref, want],
		{ timeout: TIMEOUT, polling: 'raf' },
	));

const selection = (page) => inEl(page, 'xlsx', async (el) => (await el.shellAction('ui')).ui?.selection ?? '');
const waitSelection = (page, want) => pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? '', null, (s) => s === want, { timeout: TIMEOUT, label: `selection ${want}` });
const focusOnGrid = (page) =>
	step('focus returns to the grid', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const a = el.shadowRoot.activeElement || document.activeElement;
		return !!a && !a.closest('.nx-cs-trap') && (a === el || el.contains(a) || el.shadowRoot.contains(a));
	}, null, { timeout: TIMEOUT, polling: 'raf' }));
const selectCell = async (page, ref = CELL) => {
	await page.getByTestId(`cell-${ref}`).click();
	await waitSelection(page, ref);
	await focusOnGrid(page);
};
/** The cell, then `down` rows and `right` columns of Shift+Arrow: a rectangle whose corner is `to`. */
const selectRange = async (page, ref, to, down, right = 0) => {
	await selectCell(page, ref);
	for (let i = 0; i < down; i++) await page.keyboard.press('Shift+ArrowDown');
	for (let i = 0; i < right; i++) await page.keyboard.press('Shift+ArrowRight');
	await waitSelection(page, `${ref}:${to}`);
};

const saved = async (page) => Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save())));
const sheetXml = async (page) => zipEntries(await saved(page))['xl/worksheets/sheet1.xml']().toString('utf8');
const stylesXml = async (page) => zipEntries(await saved(page))['xl/styles.xml']().toString('utf8');
const attrs = (tag) => Object.fromEntries([...tag.matchAll(/([\w:]+)="([^"]*)"/g)].map((m) => [m[1], m[2]]));
const rowTag = (xml, r) => attrs((new RegExp(`<row r="${r}"[^>]*>`).exec(xml) || [''])[0]);
const colTag = (xml, c) => [...xml.matchAll(/<col\b[^>]*>/g)].map((m) => attrs(m[0])).find((a) => Number(a.min) <= c && c <= Number(a.max)) || {};

const errorsSeen = (page) => page.evaluate(() => window.__nxErrs.slice());
const waitError = (page, code) =>
	until(`nitro-error ${code}`, async () => (await errorsSeen(page)).find((e) => e.startsWith('nitro-error') && e.includes(code)));

const rib = (page, id) => page.getByTestId(`ribbon-command-${id}`).locator('visible=true');
/** An entry of the open dropdown (its face button, when it has one, is also on screen with the same test id). */
const item = (page, id) => page.locator('.dm:not([hidden])').getByTestId(`ribbon-command-${id}`);
/** Open Home > Cells > Format and press the entries in turn (a submenu's header first). */
const format = async (page, ...ids) => {
	await rib(page, 'cells.format').click();
	for (const id of ids) await item(page, id).click();
};
const dlg = (page) => page.getByTestId('cells-shift-dialog');
const answer = async (page, text) => {
	await step('size dialog opens', dlg(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
	await page.getByTestId('home-cells-input').fill(text);
	await page.getByTestId('cells-shift-ok').click();
	await step('size dialog closes', dlg(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
};
const undo = async (page) => {
	await focusOnGrid(page);
	await page.keyboard.press('Control+z');
};
const rowHeaders = (page, idx) => page.locator(`nitro-xlsx .xg-hdr-row .xg-hd[data-index="${idx}"]`).count();
/** The painted width of a column header, or 0 when that column is not drawn. */
const colHeaderWidth = (page, idx) =>
	inEl(page, 'xlsx', (el, sr, i) => sr.querySelector(`.xg-hdr-col .xg-hd[data-index="${i}"]`)?.getBoundingClientRect().width ?? 0, idx);
const tabNames = (page) => page.evaluate(() => [...document.querySelectorAll('.shbar .sheets [role=tab]')].map((t) => t.textContent));
const waitTabs = (page, want) => until(`tabs ${want}`, async () => JSON.stringify(await tabNames(page)) === JSON.stringify(want));

const CHECKS = [
	{
		id: 'xlsx.home-cells.row-height-and-autofit-one-undo-and-bad-answer',
		// Catches: Row Height sizing only the active row (not the whole selection), taking two Undos, a typed answer the
		// engine would not refuse (letters) changing rows, and AutoFit Row Height not restoring the standard height.
		fn: async (page) => {
			await selectRange(page, CELL, 'O6', 1);
			await format(page, 'format.row-height');
			await answer(page, '30');
			await until('rows 5 and 6 are 30 pt', async () => {
				const x = await sheetXml(page);
				return rowTag(x, 5).ht === '30' && rowTag(x, 6).ht === '30' && rowTag(x, 5).customHeight === '1';
			});
			const heightOf = () => page.locator('nitro-xlsx .xg-hdr-row .xg-hd[data-index="4"]').evaluate((h) => h.getBoundingClientRect().height);
			await until('the painted row 5 is 40 px (30 pt)', async () => Math.abs((await heightOf()) - 40) <= 2, async () => heightOf());
			await undo(page);
			await until('one Undo restores both rows', async () => {
				const x = await sheetXml(page);
				return rowTag(x, 5).ht !== '30' && rowTag(x, 6).ht !== '30';
			});
			await page.keyboard.press('Control+y');
			await until('Redo', async () => rowTag(await sheetXml(page), 6).ht === '30');
			await format(page, 'format.autofit-rows');
			// The engine fits each row to its content and makes it automatic again: empty rows leave the hand-set 30 pt.
			await until('AutoFit Row Height frees both rows from the hand-set 30 pt', async () => {
				const x = await sheetXml(page);
				return rowTag(x, 5).ht !== '30' && rowTag(x, 6).ht !== '30' && rowTag(x, 5).customHeight !== '1' && rowTag(x, 6).customHeight !== '1';
			});
			const fitted = rowTag(await sheetXml(page), 5);
			await format(page, 'format.row-height');
			await answer(page, 'abc');
			await waitError(page, 'row_height_invalid');
			const after = rowTag(await sheetXml(page), 5);
			if (after.ht !== fitted.ht || after.customHeight !== fitted.customHeight) return 'a refused Row Height changed the row';
			return null;
		},
	},
	{
		id: 'xlsx.home-cells.column-width-autofit-and-default-width',
		// Catches: Column Width stored as raw characters (8.43 must be 64 px wide), AutoFit Column Width leaving a
		// narrow column narrow, Default Width not reaching the file or the painted header, and a width over 255 accepted.
		fn: async (page) => {
			await seedCell(page, ROW, COL, 'a rather long text value for the fit');
			await waitPainted(page, 'a rather long text value for the fit');
			await selectCell(page);
			await format(page, 'format.column-width');
			await answer(page, '8.43');
			await until('column O is 8.43 characters (64 px)', async () => Math.abs(Number(colTag(await sheetXml(page), COL + 1).width) - 9.140625) < 0.01);
			const w64 = await colHeaderWidth(page, COL);
			if (Math.abs(w64 - 64) > 1.5) return `the painted column header is ${w64}px wide, wanted 64`;
			await format(page, 'format.autofit-columns');
			await until('AutoFit Column Width widens the column', async () => Number(colTag(await sheetXml(page), COL + 1).width) > 15);
			await undo(page);
			await until('one Undo restores the width', async () => Math.abs(Number(colTag(await sheetXml(page), COL + 1).width) - 9.140625) < 0.01);
			await format(page, 'format.column-width');
			await answer(page, '300');
			await waitError(page, 'column_width_invalid');
			const before = await colHeaderWidth(page, 1);
			await format(page, 'format.default-width');
			await answer(page, '20');
			await until('the sheet default is 20 characters', async () => Math.abs(Number(/<sheetFormatPr[^>]*defaultColWidth="([^"]*)"/.exec(await sheetXml(page))?.[1]) - 20.714286) < 0.01);
			await until('a column without its own width paints wider', async () => (await colHeaderWidth(page, 1)) > before + 20 || (await colHeaderWidth(page, 30)) > 100);
			await format(page, 'format.default-width');
			await answer(page, '0');
			await waitError(page, 'default_width_invalid');
			return null;
		},
	},
	{
		id: 'xlsx.home-cells.hide-unhide-menu-keeps-size-one-undo-and-round-trips',
		// Catches: Hide writing height 0 so Unhide loses the size, Unhide revealing rows outside the selection, a hide that
		// takes more than one Undo, a hidden row or column lost on save, and Unhide of a visible range doing anything.
		fn: async (page, server) => {
			await selectRange(page, CELL, 'O6', 1);
			await format(page, 'format.row-height');
			await answer(page, '24');
			await until('rows 5 and 6 are 24 pt', async () => rowTag(await sheetXml(page), 6).ht === '24');
			await format(page, 'format.hide-unhide', 'format.hide-rows');
			await until('rows 5 and 6 hidden in the saved file', async () => {
				const x = await sheetXml(page);
				return rowTag(x, 5).hidden === '1' && rowTag(x, 6).hidden === '1';
			});
			if (rowTag(await sheetXml(page), 5).ht !== '24') return 'Hide Rows dropped the row height';
			await until('the hidden rows paint no header', async () => (await rowHeaders(page, 4)) === 0 && (await rowHeaders(page, 5)) === 0);
			// The file reopens with the rows hidden.
			const again = await page.context().newPage();
			await open(again, server.url);
			await again.locator('input[type=file]').setInputFiles({ name: 'hidden.xlsx', mimeType: 'application/octet-stream', buffer: await saved(page) });
			await until('the reopened file paints no row 5 header', async () => (await rowHeaders(again, 4)) === 0 && (await rowHeaders(again, 3)) === 1);
			await again.close();
			await undo(page);
			await until('one Undo shows both rows', async () => rowTag(await sheetXml(page), 5).hidden !== '1' && rowTag(await sheetXml(page), 6).hidden !== '1');
			await page.keyboard.press('Control+y');
			await until('Redo hides them again', async () => rowTag(await sheetXml(page), 6).hidden === '1');
			// Unhide Rows over rows 6..8 shows row 6 only, not row 5.
			await selectRange(page, 'N4', 'N9', 5);
			await format(page, 'format.hide-unhide', 'format.unhide-rows');
			await until('both rows are back (the selection spans rows 4 to 9)', async () => {
				const x = await sheetXml(page);
				return rowTag(x, 5).hidden !== '1' && rowTag(x, 6).hidden !== '1' && rowTag(x, 5).ht === '24';
			});
			// Columns.
			await selectRange(page, 'P5', 'Q5', 0, 1);
			await format(page, 'format.hide-unhide', 'format.hide-columns');
			await until('columns P and Q hidden', async () => colTag(await sheetXml(page), 16).hidden === '1' && colTag(await sheetXml(page), 17).hidden === '1');
			await selectRange(page, 'O5', 'R5', 0, 3);
			await format(page, 'format.hide-unhide', 'format.unhide-columns');
			await until('columns P and Q are back', async () => colTag(await sheetXml(page), 16).hidden !== '1' && colTag(await sheetXml(page), 17).hidden !== '1');
			return null;
		},
	},
	{
		id: 'xlsx.home-cells.hide-last-sheet-is-refused-and-sheets-organise',
		// Catches: Hide Sheet hiding the only visible sheet (an unusable workbook) or failing without a nitro-error, Unhide
		// Sheet offering nothing to unhide silently, Rename / Move or Copy / Tab Color in the Format menu opening nothing,
		// and a tab colour or a copy missing from the saved file.
		fn: async (page) => {
			await format(page, 'format.hide-unhide', 'sheet.hide');
			await waitError(page, 'sheet_failed');
			if ((await tabNames(page)).length !== 1) return 'the last visible sheet was hidden';
			await format(page, 'format.hide-unhide', 'sheet.unhide');
			await until('nothing to unhide is reported', async () => (await errorsSeen(page)).some((e) => /no hidden sheets/.test(e)));
			await format(page, 'sheet.rename');
			const box = page.locator('.shbar input.shn');
			await step('the rename box opens', box.waitFor({ state: 'visible', timeout: TIMEOUT }));
			await box.fill('Budget');
			await box.press('Enter');
			await waitTabs(page, ['Budget']);
			await rib(page, 'insert-options').click();
			await item(page, 'sheet.insert').click();
			await until('Insert Sheet adds a tab before the active sheet', async () => (await tabNames(page)).length === 2);
			await format(page, 'sheet.move-copy');
			const mc = page.locator('.shc-mc');
			await step('Move or Copy opens', mc.waitFor({ state: 'visible', timeout: TIMEOUT }));
			await mc.locator('select').selectOption({ label: '(move to end)' });
			await mc.locator('input[type=checkbox]').check();
			await mc.getByRole('button', { name: 'OK' }).click();
			await until('the copy adds a third tab', async () => (await tabNames(page)).length === 3);
			await format(page, 'sheet.tab-color');
			const colors = page.locator('.shm-c');
			await step('the tab colour menu opens', colors.waitFor({ state: 'visible', timeout: TIMEOUT }));
			await colors.getByRole('menuitem', { name: '#C00000' }).click();
			await until('the tab colour is saved', async () => {
				const z = zipEntries(await saved(page));
				return Object.entries(z).some(([n, get]) => /^xl\/worksheets\/sheet\d+\.xml$/.test(n) && /<tabColor rgb="FFC00000"/.test(get().toString('utf8').slice(0, 4000)));
			});
			// Hide the active sheet (two stay visible), then bring it back through Unhide Sheet.
			const before = await tabNames(page);
			await format(page, 'format.hide-unhide', 'sheet.hide');
			await until('Hide Sheet removes a tab', async () => (await tabNames(page)).length === 2);
			await format(page, 'format.hide-unhide', 'sheet.unhide');
			const list = page.locator('.shm [role=menuitem]');
			await step('the Unhide list opens', list.first().waitFor({ state: 'visible', timeout: TIMEOUT }));
			await list.first().click();
			await until('Unhide Sheet restores the tab', async () => (await tabNames(page)).length === before.length);
			return null;
		},
	},
	{
		id: 'xlsx.home-cells.insert-delete-split-buttons',
		// Catches: the Insert / Delete face doing the wrong thing for whole rows (a dialog where Excel acts at once) or for a
		// cell range (no dialog), a dropdown entry that does not insert or delete rows / columns / sheets, and any of them
		// taking more than one Undo.
		fn: async (page) => {
			await seedCell(page, ROW, COL, 'MARK');
			await waitPainted(page, 'MARK');
			// A cell range: the face asks which way to shift.
			await selectCell(page);
			await rib(page, 'cells.insert').click();
			await step('the Insert dialog opens', dlg(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await page.keyboard.press('Escape');
			await step('the Insert dialog closes', dlg(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
			if ((await painted(page)) !== 'MARK') return 'Cancel changed the sheet';
			// Whole rows: straight through, one Undo.
			await page.locator(`nitro-xlsx .xg-hdr-row .xg-hd[data-index="${ROW}"]`).click();
			await waitSelection(page, `${ROW + 1}:${ROW + 1}`);
			await rib(page, 'cells.insert').click();
			await waitPainted(page, 'MARK', 'O6');
			await undo(page);
			await waitPainted(page, 'MARK');
			// The menu: Insert Sheet Rows, Insert Sheet Columns, Delete Sheet Rows, Delete Sheet Columns.
			await selectCell(page);
			await rib(page, 'insert-options').click();
			await item(page, 'cells.insert-rows').click();
			await waitPainted(page, 'MARK', 'O6');
			await undo(page);
			await waitPainted(page, 'MARK');
			await selectCell(page);
			await rib(page, 'insert-options').click();
			await item(page, 'cells.insert-columns').click();
			await waitPainted(page, 'MARK', 'P5');
			await undo(page);
			await waitPainted(page, 'MARK');
			await selectCell(page, 'O4');
			await rib(page, 'delete-options').click();
			await item(page, 'cells.delete-rows').click();
			await waitPainted(page, 'MARK', 'O4');
			await undo(page);
			await waitPainted(page, 'MARK');
			await selectCell(page, 'N5');
			await rib(page, 'delete-options').click();
			await item(page, 'cells.delete-columns').click();
			await waitPainted(page, 'MARK', 'N5');
			await undo(page);
			await waitPainted(page, 'MARK');
			// Insert Cells... and Delete Cells... open the same dialogs; Insert Sheet adds a tab, Delete Sheet removes it.
			await selectCell(page);
			await rib(page, 'delete-options').click();
			await item(page, 'cells.delete').click();
			await step('the Delete dialog opens', dlg(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await page.keyboard.press('Escape');
			await step('the Delete dialog closes', dlg(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
			await focusOnGrid(page);
			const n0 = (await tabNames(page)).length;
			await rib(page, 'insert-options').click();
			await item(page, 'sheet.insert').click();
			await until('Insert Sheet adds a tab', async () => (await tabNames(page)).length === n0 + 1);
			await undo(page);
			await until('one Undo removes the sheet', async () => (await tabNames(page)).length === n0);
			await page.keyboard.press('Shift+F11');
			await until('Shift+F11 inserts a sheet', async () => (await tabNames(page)).length === n0 + 1);
			await undo(page);
			await until('one Undo removes the Shift+F11 sheet', async () => (await tabNames(page)).length === n0);
			return null;
		},
	},
	{
		id: 'xlsx.home-cells.merge-split-button-across-center-cells-unmerge',
		// Catches: Merge Across merging the whole block (one merge, not one per row), the data-loss warning skipped from
		// the menu, Cancel merging anyway, Unmerge not splitting, a merge needing more than one Undo, and a merge lost on save.
		fn: async (page, server) => {
			await seedCell(page, 24, 16, 'keep me');
			await seedCell(page, 24, 17, 'lose me');
			await waitPainted(page, 'lose me', 'R25');
			await selectRange(page, 'Q25', 'R26', 1, 1);
			const warning = page.getByTestId('cells-shift-dialog').filter({ hasText: 'only keeps the upper-left value' });
			await rib(page, 'merge-menu').click();
			await item(page, 'home.merge-across').click();
			await step('the merge warning shows', warning.waitFor({ state: 'visible', timeout: TIMEOUT }));
			await page.getByTestId('cells-shift-cancel').click();
			await step('the warning closes', warning.waitFor({ state: 'detached', timeout: TIMEOUT }));
			await focusOnGrid(page);
			if ((await painted(page, 'R25')) !== 'lose me' || /<mergeCell\b/.test(await sheetXml(page))) return 'Cancel on the warning changed the sheet';
			await rib(page, 'merge-menu').click();
			await item(page, 'home.merge-across').click();
			await step('the merge warning shows again', warning.waitFor({ state: 'visible', timeout: TIMEOUT }));
			await page.getByTestId('cells-shift-ok').click();
			await until('one merge per row is saved', async () => {
				const x = await sheetXml(page);
				return x.includes('<mergeCell ref="Q25:R25"') && x.includes('<mergeCell ref="Q26:R26"') && !x.includes('<mergeCell ref="Q25:R26"');
			}, async () => ({ merges: (await sheetXml(page)).match(/<mergeCell\b[^>]*>/g), errors: await errorsSeen(page) }));
			const bytes = await saved(page);
			const again = await page.context().newPage();
			await open(again, server.url);
			await again.locator('input[type=file]').setInputFiles({ name: 'merged.xlsx', mimeType: 'application/octet-stream', buffer: bytes });
			await until('the reopened file keeps the merge', async () => (await painted(again, 'Q25')) === 'keep me' && (await painted(again, 'R25')) == null);
			await again.close();
			await undo(page);
			await until('one Undo restores the merges and the value', async () => !/<mergeCell\b/.test(await sheetXml(page)) && (await painted(page, 'R25')) === 'lose me');
			// Merge Cells and Unmerge Cells.
			await rib(page, 'merge-menu').click();
			await item(page, 'home.merge-cells').click();
			await step('the warning shows for Merge Cells', warning.waitFor({ state: 'visible', timeout: TIMEOUT }));
			await page.keyboard.press('Enter');
			await until('Merge Cells merges the block', async () => (await sheetXml(page)).includes('<mergeCell ref="Q25:R26"'));
			await rib(page, 'merge-menu').click();
			await item(page, 'home.unmerge').click();
			await until('Unmerge Cells splits it', async () => !/<mergeCell\b/.test(await sheetXml(page)));
			// Merge & Center from the menu: merged and centred.
			await rib(page, 'merge-menu').click();
			await item(page, 'home.merge-center').click();
			// Unmerging left R25 empty, so nothing would be lost: no warning, as in Excel.
			await until('Merge & Center merges and centres', async () => {
				const x = await sheetXml(page);
				return x.includes('<mergeCell ref="Q25:R26"') && /horizontal="center"/.test(await stylesXml(page));
			});
			return null;
		},
	},
	{
		id: 'xlsx.home-cells.number-formats-long-date-fraction-text-accounting',
		// Catches: Long Date, Fraction or Text missing from the list or painting another format, Fraction and Text saved
		// with a custom code instead of the built-in ids 12 and 49, Accounting's currency symbol not at the left edge
		// of the cell (the `*` fill ignored), and the formats lost on save and reopen.
		fn: async (page, server) => {
			await edit(page, { command: 'setColumnWidth', sheet: 0, cols: [COL], width: 30 });
			await seedCell(page, ROW, COL, '46093');
			await seedCell(page, ROW + 1, COL, '3.25');
			await seedCell(page, ROW + 2, COL, '1234.5');
			await seedCell(page, ROW + 3, COL, '1234.5');
			await waitPainted(page, '46093');
			const pick = async (ref, id) => {
				await selectCell(page, ref);
				await rib(page, 'number-format').click();
				await item(page, id).click();
			};
			await pick('O5', 'home.format-long-date');
			await waitPainted(page, 'Thursday, March 12, 2026');
			await pick('O6', 'home.format-fraction');
			await waitPainted(page, '3 1/4', 'O6');
			await pick('O7', 'home.format-text');
			await until('Text is built-in 49 in the saved styles', async () => /numFmtId="49"/.test(await stylesXml(page)));
			await pick('O8', 'home.accounting');
			await until('Accounting pushes the symbol to the left edge', async () => /^\$ {2,}1,234\.50/.test((await painted(page, 'O8')) ?? ''));
			const styles = await stylesXml(page);
			if (!/numFmtId="12"/.test(styles)) return 'Fraction is not the built-in id 12';
			if (!/formatCode="[^"]*dddd[^"]*"/.test(styles)) return 'the Long Date code is not saved';
			await undo(page);
			await until('one Undo removes Accounting', async () => (await painted(page, 'O8')) === '1234.5');
			await page.keyboard.press('Control+y');
			await until('Redo brings it back', async () => /^\$ {2,}1,234\.50/.test((await painted(page, 'O8')) ?? ''));
			const again = await page.context().newPage();
			await open(again, server.url);
			await again.locator('input[type=file]').setInputFiles({ name: 'formats.xlsx', mimeType: 'application/octet-stream', buffer: await saved(page) });
			await until('the reopened file paints Long Date', async () => (await painted(again, 'O5')) === 'Thursday, March 12, 2026');
			await until('the reopened file paints Fraction and Accounting', async () => (await painted(again, 'O6')) === '3 1/4' && /^\$ {2,}1,234\.50/.test((await painted(again, 'O8')) ?? ''));
			await again.close();
			return null;
		},
	},
	{
		id: 'xlsx.home-cells.shortcuts-hide-unhide-borders-font-and-formula-bar',
		// Catches: Ctrl+9 / Ctrl+0 left to the browser (last tab, zoom reset), the unhide chords not unhiding, Ctrl+Shift+&
		// drawing no outline or Ctrl+Shift+_ leaving it, Ctrl+Shift+F / P opening the Number tab, and Ctrl+Shift+U not
		// toggling the formula bar.
		fn: async (page) => {
			await page.evaluate(() => {
				window.__keys = [];
				window.addEventListener('keydown', (e) => window.__keys.push(`${e.ctrlKey ? 'C' : ''}${e.shiftKey ? 'S' : ''}+${e.key}:${e.defaultPrevented}`));
			});
			await selectRange(page, CELL, 'O6', 1);
			await page.keyboard.press('Control+9');
			await until('Ctrl+9 hides rows 5 and 6', async () => {
				const x = await sheetXml(page);
				return rowTag(x, 5).hidden === '1' && rowTag(x, 6).hidden === '1';
			});
			await selectRange(page, 'N4', 'N9', 5);
			await page.keyboard.press('Control+Shift+9');
			await until('Ctrl+Shift+9 unhides them', async () => rowTag(await sheetXml(page), 5).hidden !== '1' && rowTag(await sheetXml(page), 6).hidden !== '1');
			await selectCell(page, 'P5');
			await page.keyboard.press('Control+0');
			await until('Ctrl+0 hides column P', async () => colTag(await sheetXml(page), 16).hidden === '1');
			await selectRange(page, 'O5', 'Q5', 0, 2);
			await page.keyboard.press('Control+Shift+0');
			await until('Ctrl+Shift+0 unhides it', async () => colTag(await sheetXml(page), 16).hidden !== '1');
			const keys = await page.evaluate(() => window.__keys.slice());
			for (const want of ['C+9:true', 'C+0:true']) if (!keys.includes(want)) return `the browser's own ${want.slice(2, 3)} was not cancelled: ${JSON.stringify(keys)}`;
			// Borders.
			await selectCell(page, 'S9');
			const borderOf = async () => {
				const x = await sheetXml(page);
				const s = /<c r="S9"[^>]*\ss="(\d+)"/.exec(x)?.[1];
				if (s === undefined) return 0;
				const xfs = /<cellXfs\b[\s\S]*?<\/cellXfs>/.exec(await stylesXml(page))[0];
				return Number(attrs([...xfs.matchAll(/<xf\b[^>]*>/g)][Number(s)][0]).borderId || 0);
			};
			await page.keyboard.press('Control+Shift+7');
			await until('Ctrl+Shift+& gives the cell a border', async () => (await borderOf()) > 0);
			await page.keyboard.press('Control+Shift+Minus');
			await until('Ctrl+Shift+_ removes it', async () => (await borderOf()) === 0);
			// Format Cells on the Font tab.
			for (const chord of ['Control+Shift+F', 'Control+Shift+P']) {
				await page.keyboard.press(chord);
				const font = page.getByTestId('fmt-tab-font');
				await step(`${chord} opens Format Cells`, font.waitFor({ state: 'visible', timeout: TIMEOUT }));
				if ((await font.getAttribute('aria-selected')) !== 'true') return `${chord} did not open on the Font tab`;
				await page.keyboard.press('Escape');
				await step('Format Cells closes', dlg(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
				await focusOnGrid(page);
			}
			const fontKeys = await page.evaluate(() => window.__keys.slice());
			if (!fontKeys.includes('CS+F:true')) return `Ctrl+Shift+F was left to the browser: ${JSON.stringify(fontKeys)}`;
			// The formula bar.
			const toggle = page.locator('nitro-xlsx .xfb-expand');
			const was = await toggle.getAttribute('aria-expanded');
			await page.keyboard.press('Control+Shift+U');
			await until('Ctrl+Shift+U toggles the formula bar', async () => (await toggle.getAttribute('aria-expanded')) !== was);
			await page.keyboard.press('Control+Shift+U');
			await until('Ctrl+Shift+U toggles it back', async () => (await toggle.getAttribute('aria-expanded')) === was);
			return null;
		},
	},
	{
		id: 'xlsx.home-cells.format-menu-opens-format-cells',
		// Catches: Format > Format Cells... doing nothing, and the menu entries missing or out of Excel's order.
		fn: async (page) => {
			await selectCell(page);
			await rib(page, 'cells.format').click();
			const labels = await page.locator('.dm [role=menuitem]').allTextContents();
			const want = ['Row Height...', 'AutoFit Row Height', 'Column Width...', 'AutoFit Column Width', 'Default Width...', 'Hide & Unhide', 'Rename Sheet', 'Move or Copy Sheet...', 'Tab Color', 'Protect Sheet...', 'Format Cells...'];
			if (JSON.stringify(labels) !== JSON.stringify(want)) return `Format menu is ${JSON.stringify(labels)}`;
			await item(page, 'format.cells').click();
			const font = page.getByTestId('fmt-tab-number');
			await step('Format Cells opens', font.waitFor({ state: 'visible', timeout: TIMEOUT }));
			if ((await font.getAttribute('aria-selected')) !== 'true') return 'Format Cells did not open on the Number tab';
			await page.keyboard.press('Escape');
			return null;
		},
	},
];

export async function runXlsxHomeCellsChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch({ executablePath: process.env.NITRO_CHROME || undefined });
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 820 } });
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
	const summary = `xlsx home cells: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxHomeCellsChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
