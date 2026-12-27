// SPDX-License-Identifier: MIT
/**
 * PowerPoint table Merge Cells, Split Cells and cell alignment, and the grid columns' ids (#1211, #1279), on the built pptx-full
 * demo (Chromium). A range of cells is selected by a drag or Shift+click and merged: the painted table shows one cell spanning them
 * with the covered cells' text in it, the caret sits in it, a click anywhere in it lands in it, and Tab and Shift+Tab skip the
 * covered cells. A range that touches part of a merged cell takes in all of it, and merges with it. Split Cells asks for columns and rows
 * and splits the merged cell back into its grid (anything else is refused). Align Top / Center Vertically / Align Bottom set where
 * the text sits, in one cell or a range. Each action is one undo step, and a save and reopen keep it. Insert Left / Right keep
 * the authored column ids and give the new columns ids of their own. Real mouse and keyboard; waits on state only.
 * Run: node tests/interaction/pptx-table-merge.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const TIMEOUT = 20_000;
const DECK = readFileSync(join(ROOT, 'fixtures/agent-generated/pptxgenjs.pptx'));
const IDS_DECK = readFileSync(join(ROOT, 'fixtures/upstream/pptx/e0dce36d2088_table-paragraph-layout.pptx'));
const GRID = [['A1', 'B1', 'C1'], ['A2', 'B2', 'C2'], ['A3', 'B3', 'C3']];

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	page.setDefaultTimeout(15_000);
	const pageErrors = [];
	page.on('pageerror', (e) => pageErrors.push(String(e)));	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.readonly === false && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	const errors = [];
	await page.exposeFunction('__nxErr', (m) => errors.push(m));
	await page.evaluate(() => document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__nxErr(String((e.detail && e.detail.code) || (e.detail && e.detail.message) || e.detail))));

	/** Poll `read` until `want` accepts its value; a frame between reads, never a fixed wait. */
	const until = async (read, want = (v) => !!v) => {
		const end = Date.now() + TIMEOUT;
		for (;;) {
			const value = await read();
			if (want(value)) return true;
			if (Date.now() > end) return false;
			await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
		}
	};
	const veilGone = () => {
		const veil = document.querySelector('.over');
		const name = document.querySelector('[data-doc]');
		return !!veil && veil.hidden && [...document.querySelectorAll('div.drop')].every((d) => d.getClientRects().length === 0) && !!name && name.textContent === 'deck.pptx';
	};
	await page.waitForFunction(veilGone, null, { timeout: 60_000 });

	const open = async (bytes, name) => {
		await page.evaluate(async ([b64, n]) => {
			const bin = atob(b64);
			const u8 = new Uint8Array(bin.length);
			for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
			await document.querySelector('nitro-pptx').loadBuffer(u8.buffer, n);
		}, [Buffer.from(bytes).toString('base64'), name]);
		check(await until(() => page.evaluate(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('td[data-row-index="1"]'))), `${name}: the table never painted`);
		await page.waitForFunction(() => {
			const veil = document.querySelector('.over');
			return !!veil && veil.hidden && [...document.querySelectorAll('div.drop')].every((d) => d.getClientRects().length === 0);
		}, null, { timeout: 60_000 });
	};
	const rect = (sel) =>
		page.evaluate((s) => {
			const n = document.querySelector('nitro-pptx').shadowRoot.querySelector(s);
			if (!n) return null;
			const r = n.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height };
		}, sel);
	const barrier = () => page.evaluate(() => document.querySelector('nitro-pptx').getContent());
	const savedBytes = async () => Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	const slideXml = async () => {
		await barrier();
		return zipEntries(await savedBytes())['ppt/slides/slide1.xml']().toString('utf8');
	};
	const count = (xml, needle) => xml.split(needle).length - 1;
	/** Rows of cell texts of the saved slide's first table (paragraphs of one cell joined by `\n`). */
	const cellTexts = (xml) =>
		xml
			.split('<a:tr ')
			.slice(1)
			.map((row) =>
				row
					.split(/<a:tc[ >]/)
					.slice(1)
					.map((tc) => [...tc.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join('\n')),
			);
	const colIds = (xml) => [...xml.matchAll(/<a16:colId[^>]*val="(\d+)"/g)].map((m) => Number(m[1]));
	const merges = (xml) => [count(xml, 'gridSpan='), count(xml, 'rowSpan='), count(xml, 'hMerge='), count(xml, 'vMerge=')];
	const textsAre = (want) => async () => JSON.stringify(cellTexts(await slideXml())) === JSON.stringify(want);
	const mergesAre = (want) => async () => JSON.stringify(merges(await slideXml())) === JSON.stringify(want);
	const selection = () => page.evaluate(() => document.querySelector('nitro-pptx').getSelection());
	const td = (r, c) => `td[data-row-index="${r}"][data-cell-index="${c}"]`;
	const caretIn = (r, c) =>
		page.evaluate(([row, col]) => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const bar = sr.querySelector('[part="pptx-caret"]');
			const cell = sr.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"]`);
			if (!bar || !cell || bar.style.display === 'none') return false;
			const b = bar.getBoundingClientRect();
			const t = cell.getBoundingClientRect();
			return b.left >= t.left - 1 && b.right <= t.right + 1 && b.top >= t.top - 1 && b.bottom <= t.bottom + 1;
		}, [r, c]);
	const highlightIn = (r, c) =>
		page.evaluate(([row, col]) => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const cell = sr.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"]`);
			if (!cell) return false;
			const t = cell.getBoundingClientRect();
			return [...sr.querySelectorAll('.nxph-r')].some((n) => {
				const b = n.getBoundingClientRect();
				return b.width > 0 && b.left >= t.left - 1 && b.right <= t.right + 1 && b.top >= t.top - 1 && b.bottom <= t.bottom + 1;
			});
		}, [r, c]);
	/** The caret is in cell (r, c): shown there, or its text is selected (a selection hides the caret bar). */
	const inCell = async (r, c) => (await caretIn(r, c)) || (await highlightIn(r, c));
	/** The painted cell: its spans, text, and where its text sits. Null when the cell is not painted (a merge covers it). */
	const painted = (r, c) =>
		page.evaluate(([row, col]) => {
			const cell = document.querySelector('nitro-pptx').shadowRoot.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"]`);
			return cell && { colspan: cell.getAttribute('colspan'), rowspan: cell.getAttribute('rowspan'), text: cell.innerText.replace(/\s+$/, ''), vAlign: getComputedStyle(cell).verticalAlign };
		}, [r, c]);
	const rangeBoxes = () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.nxpr-c').length);
	/** The point of a cell to press: its box once it holds still (the slide is fitted and repainted after a load). */
	const spot = async (r, c, at = 'left') => {
		let box = null;
		let last = '';
		check(
			await until(async () => {
				await page.evaluate((s) => document.querySelector('nitro-pptx').shadowRoot.querySelector(s)?.scrollIntoView({ block: 'center', inline: 'center' }), td(r, c));
				box = await rect(td(r, c));
				const now = JSON.stringify(box);
				const still = !!box && now === last;
				last = now;
				return still;
			}),
			`cell ${r},${c} never held still`,
		);
		if (at === 'left') {
			// The middle of the cell's first line of text: a press in the cell's padding is not a press in its text.
			const text = await page.evaluate((s) => {
				const cell = document.querySelector('nitro-pptx').shadowRoot.querySelector(s);
				const range = document.createRange();
				range.selectNodeContents(cell);
				const r = range.getClientRects()[0];
				return r && { x: r.x + r.width / 2, y: r.y + r.height / 2 };
			}, td(r, c));
			if (text) return text;
		}
		return at === 'left' ? { x: box.x + 6, y: box.y + box.h / 2 } : at === 'centre' ? { x: box.x + box.w / 2, y: box.y + box.h / 2 } : { x: box.x + box.w - 12, y: box.y + box.h - 8 };
	};
	const clickCell = async (r, c, at = 'left') => {
		const p = await spot(r, c, at);
		await page.mouse.click(p.x, p.y);
		check(await until(() => inCell(r, c)), `a click did not put the caret in cell ${r},${c}`);
	};
	const drag = async (from, to) => {
		// Not where the last click was: a second press at one point within half a second is a double-click.
		const a = await spot(...from, 'centre');
		const b = await spot(...to, 'corner');
		await page.mouse.move(a.x, a.y);
		await page.mouse.down();
		await page.mouse.move(b.x, b.y, { steps: 6 });
		await page.mouse.up();
	};
	const clickEmptySlide = async () => {
		const slide = await rect('[aria-roledescription=slide]');
		await page.mouse.click(slide.x + slide.w - 8, slide.y + slide.h - 8);
		check(await until(async () => !(await selection()).shapeId), 'a click on the empty slide did not clear the selection');
	};
	const tabNames = () => page.evaluate(() => [...document.querySelectorAll('.ox [role=tab][data-t]')].map((t) => t.dataset.t));
	const openTab = async (name) => {
		if (!(await until(tabNames, (t) => t.includes(name)))) throw new Error(`no ${name} tab: ${await tabNames()}; failures so far: ${failures.join(' | ')}; selection ${JSON.stringify(await selection())}; chrome ${await page.evaluate(() => document.querySelector('nitro-pptx')._ch?.querySelector('[data-ptable]')?.outerHTML)}`);
		await page.getByRole('tab', { name, exact: true }).click();
		check(await until(() => page.evaluate((n) => document.querySelector(`.ox [role=tab][data-t="${n}"]`)?.getAttribute('aria-selected') === 'true', name)), `the ${name} tab did not open`);
	};
	const button = (id) => page.locator(`.ox .rbn [data-testid="ribbon-command-${id}"]`);
	const enabled = (id, want) => until(() => page.evaluate((i) => { const b = document.querySelector(`.ox .rbn [data-testid="ribbon-command-${i}"]`); return !!b && !b.disabled; }, id), (v) => v === want);
	const pressed = (id) => button(id).getAttribute('aria-pressed');
	const sleepFrames = async () => {
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
	};
	const errorsSince = (n) => errors.slice(n);

	// ---- a deck with a 3 x 3 table of known text ----
	await open(DECK, 'table.pptx');
	await clickCell(1, 0);
	await openTab('Table Layout');
	await button('table.delete').click();
	check(await until(async () => count(await slideXml(), '<a:tbl>') === 0), 'Delete Table left the table');
	await openTab('Insert');
	await page.getByRole('button', { name: 'Insert a table' }).click();
	await page.locator('[data-testid="table-picker-cell-3x3"]').click();
	check(await until(async () => count(await slideXml(), '<a:gridCol ') === 3 && count(await slideXml(), '<a:tr ') === 3), 'Insert > Table 3 x 3 did not add the table');
	await clickCell(0, 0);
	for (let i = 0; i < 9; i++) {
		await page.keyboard.type(GRID[Math.floor(i / 3)][i % 3]);
		if (i < 8) {
			await page.keyboard.press('Tab');
			check(await until(() => inCell(Math.floor((i + 1) / 3), (i + 1) % 3)), `Tab did not reach cell ${i + 1}`);
		}
	}
	check(await until(textsAre(GRID)), `the typed table holds ${JSON.stringify(cellTexts(await slideXml()))}`);
	const typedXml = await slideXml();
	check(JSON.stringify(merges(typedXml)) === '[0,0,0,0]', 'the new table starts merged');

	// ---- Merge Cells is for a range of more than one cell ----
	// Straight from Insert > Table: the new table is selected and the Table Layout tab is there at once (#1287).
	await clickCell(0, 0);
	await openTab('Table Layout');
	// Catches: Merge enabled with the caret in one cell (PowerPoint greys it).
	check(await enabled('tablelayout.merge', false), 'Merge Cells is enabled with the caret in one cell');
	// Catches: Split enabled on a cell that is not merged.
	check(await enabled('tablelayout.split', false), 'Split Cells is enabled in a cell that is not merged');
	check(await until(() => pressed('tablelayout.anchor-top'), (v) => v === 'true'), `Align Top is not pressed in a cell that names no alignment (${await pressed('tablelayout.anchor-top')}; strip ${await page.evaluate(() => document.querySelector('nitro-pptx')._ch?.querySelector('[data-g="tablelayout.anchor-top"]')?.outerHTML)})`);

	// ---- a drag across cells selects a range; Merge Cells merges it ----
	await drag([0, 0], [1, 1]);
	// Catches: a drag from one cell into another staying a text selection in the first cell, so there is no range to merge.
	check(await until(rangeBoxes, (n) => n === 4), `the drag did not select 4 cells: ${await rangeBoxes()} boxes`);
	check(await enabled('tablelayout.merge', true), 'Merge Cells stayed disabled with 4 cells selected');
	await button('tablelayout.merge').click();
	// Catches: the merged cell not painted as one cell spanning the range, or the covered cells' text lost.
	check(await until(() => painted(0, 0), (c) => c && c.colspan === '2' && c.rowspan === '2'), `the merged cell is ${JSON.stringify(await painted(0, 0))}`);
	check((await painted(0, 1)) === null && (await painted(1, 0)) === null && (await painted(1, 1)) === null, 'a cell the merge covers is still painted');
	const merged = await painted(0, 0);
	check(['A1', 'B1', 'A2', 'B2'].every((t) => merged.text.includes(t)), `the merged cell lost text: ${JSON.stringify(merged.text)}`);
	check(await until(() => caretIn(0, 0)), 'the caret is not in the merged cell');
	check(await until(textsAre([['A1\nB1\nA2\nB2', '', 'C1'], ['', '', 'C2'], ['A3', 'B3', 'C3']])), `the saved merge holds ${JSON.stringify(cellTexts(await slideXml()))}`);
	// Catches: the merge written without the span or covered flags PowerPoint writes.
	check(await until(mergesAre([1, 1, 2, 2])), `the saved merge flags are ${JSON.stringify(merges(await slideXml()))}`);
	check((await rangeBoxes()) === 0, 'the range stayed drawn after Merge');
	check(await enabled('tablelayout.merge', false), 'Merge Cells stayed enabled after the range went');
	check(await enabled('tablelayout.split', true), 'Split Cells is disabled with the caret in a merged cell');

	// ---- one undo step ----
	await page.keyboard.press('Control+z');
	// Catches: Merge taking several undo steps, or Undo leaving the spans or the moved text.
	check(await until(textsAre(GRID)), `one Ctrl+Z did not restore the text: ${JSON.stringify(cellTexts(await slideXml()))}`);
	check(await until(mergesAre([0, 0, 0, 0])), 'one Ctrl+Z left the merge flags');
	check(await until(async () => (await painted(1, 1)) !== null && (await painted(0, 0)).colspan === null), 'Undo did not paint the cells back');
	await page.keyboard.press('Control+y');
	check(await until(mergesAre([1, 1, 2, 2])), 'Ctrl+Y did not merge again');
	check(await until(() => painted(0, 0), (c) => c && c.colspan === '2'), 'Redo did not paint the merge');

	// ---- a click anywhere in the merged cell lands in it; Tab skips the cells it covers ----
	await clickCell(2, 2);
	await clickCell(0, 0, 'corner');
	check(await until(() => caretIn(0, 0)), 'a click in the far corner of the merged cell did not put the caret in it');
	// Catches: Tab from the merged cell going to a cell it covers (0,1) and refusing, or stopping.
	await page.keyboard.press('Tab');
	check(await until(() => inCell(0, 2)), 'Tab from the merged cell did not skip to cell 0,2');
	await page.keyboard.press('Tab');
	check(await until(() => inCell(1, 2)), 'Tab did not skip the covered cells of row 1');
	await page.keyboard.press('Tab');
	check(await until(() => inCell(2, 0)), 'Tab did not go on to cell 2,0');
	await page.keyboard.press('Shift+Tab');
	check(await until(() => inCell(1, 2)), 'Shift+Tab did not go back to cell 1,2');
	await page.keyboard.press('Shift+Tab');
	await page.keyboard.press('Shift+Tab');
	check(await until(() => inCell(0, 0)), 'Shift+Tab did not skip back into the merged cell');
	check(errors.length === 0, `error events so far: ${errors}`);

	// ---- the merged cell takes text like any cell ----
	await clickCell(0, 0, 'corner');
	await page.keyboard.press('Control+End');
	await page.keyboard.type('Z');
	check(await until(textsAre([['A1\nB1\nA2\nB2Z', '', 'C1'], ['', '', 'C2'], ['A3', 'B3', 'C3']])), `typing in the merged cell gave ${JSON.stringify(cellTexts(await slideXml()))}`);
	await page.keyboard.press('Control+z');
	check(await until(textsAre([['A1\nB1\nA2\nB2', '', 'C1'], ['', '', 'C2'], ['A3', 'B3', 'C3']])), 'Ctrl+Z did not take the typed letter out of the merged cell');

	// ---- a range that touches part of a merged cell takes in the whole of it, as in PowerPoint ----
	await clickCell(0, 2);
	await page.keyboard.down('Shift');
	const corner = await spot(0, 0, 'corner');
	await page.mouse.click(corner.x, corner.y);
	await page.keyboard.up('Shift');
	// Catches: Shift+click in another cell not selecting a range, or the range stopping at row 0 though the merged cell goes on.
	check(await until(rangeBoxes, (n) => n === 3), `Shift+click did not select the merged cell, C1 and C2: ${await rangeBoxes()} boxes`);
	await openTab('Table Layout');
	check(await enabled('tablelayout.merge', true), `Merge Cells is disabled for a range of 2 cells (ptable ${await page.evaluate(() => document.querySelector('nitro-pptx')._ch?.querySelector('[data-ptable]')?.dataset.ptable)} boxes ${await rangeBoxes()} sel ${JSON.stringify(await selection())} tabs ${await tabNames()}, open ${await page.evaluate(() => document.querySelector('.ox [role=tab][aria-selected=true]')?.dataset.t)})`);
	const errs = errors.length;
	const before = JSON.stringify(cellTexts(await slideXml()));
	await button('tablelayout.merge').click();
	// Catches: a range over part of a merged cell refused, or merged without the rows the merged cell covers.
	check(await until(async () => JSON.stringify(merges(await slideXml())) === '[1,1,4,3]'), `merging the merged cell with C1 and C2 wrote ${JSON.stringify(merges(await slideXml()))}`);
	check(errors.length === errs, `the merge raised ${errorsSince(errs)}`);
	await page.keyboard.press('Control+z');
	check(await until(async () => JSON.stringify(cellTexts(await slideXml())) === before && JSON.stringify(merges(await slideXml())) === '[1,1,2,2]'), 'Ctrl+Z did not take the second merge back');

	// ---- Split Cells: a dialog asks for columns and rows; only the way back to the merged grid is done ----
	await clickCell(1, 2);
	await openTab('Table Layout');
	check(await enabled('tablelayout.split', false), 'Split Cells is enabled in a cell that is not merged (second time)');
	await clickCell(0, 0, 'corner');
	check(await enabled('tablelayout.split', true), 'Split Cells is disabled in the merged cell');
	await button('tablelayout.split').click();
	const dialog = page.locator('[data-testid="split-dialog"]');
	check(await until(() => dialog.isVisible()), 'Split Cells did not open its dialog');
	// Catches: the dialog starting from a size that is not the cells the merged cell covers.
	check((await page.locator('[data-testid="split-dialog-cols"]').inputValue()) === '2' && (await page.locator('[data-testid="split-dialog-rows"]').inputValue()) === '2', 'the dialog does not start from the merged cell\'s 2 columns and 2 rows');
	await page.locator('[data-testid="split-dialog-cols"]').fill('0');
	await page.locator('[data-testid="split-dialog-ok"]').click();
	check(await until(async () => /whole number/.test((await dialog.locator('[data-e]').textContent()) || '')), 'a size of 0 columns showed no message');
	await page.locator('[data-testid="split-dialog-cols"]').fill('3');
	await page.locator('[data-testid="split-dialog-rows"]').fill('1');
	const errsSplit = errors.length;
	await page.keyboard.press('Enter');
	// Catches: a split into another size silently doing nothing or something else.
	check(await until(() => errors.length > errsSplit), 'a split into 3 x 1 raised no error event');
	check(errorsSince(errsSplit).every((c) => c === 'table_split_unsupported'), `the split refusal has the wrong code: ${errorsSince(errsSplit)}`);
	check(!(await dialog.isVisible().catch(() => false)), 'the dialog stayed open after OK');
	check(JSON.stringify(merges(await slideXml())) === '[1,1,2,2]', 'a refused split changed the table');
	await clickCell(0, 0, 'corner');
	await button('tablelayout.split').click();
	check(await until(() => dialog.isVisible()), 'Split Cells did not open its dialog (second time)');
	await page.locator('[data-testid="split-dialog-ok"]').click();
	// Catches: Split Cells not giving the covered cells back, or taking the merged text out of the anchor.
	check(await until(async () => (await painted(1, 1)) !== null && (await painted(0, 1)) !== null && (await painted(1, 0)) !== null && (await painted(0, 0)).colspan === null), 'the split did not paint the cells again');
	check(await until(mergesAre([0, 0, 0, 0])), `the split left merge flags: ${JSON.stringify(merges(await slideXml()))}`);
	check((await painted(0, 0)).text.includes('B2'), 'the merged text left the anchor cell on split');
	check(await until(() => caretIn(0, 0)), 'the caret left the cell after Split');
	await page.keyboard.press('Control+z');
	check(await until(mergesAre([1, 1, 2, 2])), 'one Ctrl+Z did not undo the split');
	await page.keyboard.press('Control+z');
	check(await until(textsAre(GRID)), 'the second Ctrl+Z did not undo the merge');

	// ---- Shift+click selects a range too ----
	await clickCell(1, 0);
	await page.keyboard.down('Shift');
	const to = await spot(2, 1, 'centre');
	await page.mouse.click(to.x, to.y);
	await page.keyboard.up('Shift');
	check(await until(rangeBoxes, (n) => n === 4), `Shift+click did not select 4 cells: ${await rangeBoxes()} boxes`);
	await button('tablelayout.merge').click();
	check(await until(() => painted(1, 0), (c) => c && c.colspan === '2' && c.rowspan === '2'), 'a Shift+click range did not merge');
	await page.keyboard.press('Control+z');
	check(await until(mergesAre([0, 0, 0, 0])), 'Ctrl+Z did not undo the Shift+click merge');

	// ---- Align Top / Center Vertically / Align Bottom ----
	await clickCell(2, 0);
	await openTab('Table Layout');
	await button('tablelayout.anchor-bottom').click();
	// Catches: the painter ignoring `a:tcPr@anchor`, or the alignment set on another cell.
	check(await until(() => painted(2, 0), (c) => c && c.vAlign === 'bottom'), `Align Bottom painted ${JSON.stringify(await painted(2, 0))}`);
	check((await painted(2, 1)).vAlign !== 'bottom', 'the neighbour cell was aligned too');
	check(await until(() => pressed('tablelayout.anchor-bottom'), (v) => v === 'true'), 'Align Bottom is not pressed in a bottom-aligned cell');
	check((await pressed('tablelayout.anchor-top')) === 'false', 'Align Top is still pressed in a bottom-aligned cell');
	await drag([2, 0], [2, 2]);
	check(await until(rangeBoxes, (n) => n === 3), `the drag along row 2 selected ${await rangeBoxes()} cells`);
	await button('tablelayout.anchor-middle').click();
	check(await until(async () => (await Promise.all([0, 1, 2].map(async (c) => (await painted(2, c)).vAlign))).every((v) => v === 'middle')), 'Center Vertically did not centre the text of the 3 selected cells');
	check((await rangeBoxes()) === 3, 'an alignment ended the range of cells');
	await page.keyboard.press('Control+z');
	check(await until(async () => (await painted(2, 0)).vAlign === 'bottom' && (await painted(2, 1)).vAlign !== 'middle'), 'one Ctrl+Z did not undo Center Vertically');
	await page.keyboard.press('Control+y');
	check(await until(async () => (await painted(2, 2)).vAlign === 'middle'), 'Ctrl+Y did not centre again');

	// ---- a save and reopen keep the merge and the alignment ----
	await clickCell(0, 0);
	await drag([0, 0], [1, 1]);
	check(await until(rangeBoxes, (n) => n === 4), 'the drag before the save did not select 4 cells');
	await openTab('Table Layout');
	await button('tablelayout.merge').click();
	check(await until(mergesAre([1, 1, 2, 2])), 'Merge did not reach the saved slide');
	const deck = await savedBytes();
	await open(deck, 'reopened.pptx');
	check(await until(() => painted(0, 0), (c) => c && c.colspan === '2' && c.rowspan === '2'), 'the reopened table is not merged');
	check((await painted(0, 1)) === null, 'the reopened table paints a covered cell');
	check(await until(async () => (await painted(2, 2)).vAlign === 'middle' && (await painted(2, 0)).vAlign === 'middle'), 'the reopened table lost the alignment');
	check(JSON.stringify(cellTexts(await slideXml())) === JSON.stringify([['A1\nB1\nA2\nB2', '', 'C1'], ['', '', 'C2'], ['A3', 'B3', 'C3']]), `the reopened table holds ${JSON.stringify(cellTexts(await slideXml()))}`);
	check(errors.length === 2 && errors.every((c) => /^table_(merge_partial|split_unsupported)$/.test(c)), `unexpected error events: ${errors}`);

	// ---- the grid columns keep their ids, and the columns Insert Left / Right add get ids of their own (#1279) ----
	await open(IDS_DECK, 'ids.pptx');
	check(JSON.stringify(colIds(await slideXml())) === '[20000,20001]', `the fixture's column ids are ${JSON.stringify(colIds(await slideXml()))}`);
	await clickCell(1, 0);
	await page.keyboard.type('x');
	await sleepFrames();
	// Catches: any table edit rebuilding the grid with bare columns, which drops the authored ids.
	check(await until(async () => (await slideXml()).includes('x') && JSON.stringify(colIds(await slideXml())) === '[20000,20001]'), `a text edit changed the column ids: ${JSON.stringify(colIds(await slideXml()))}`);
	await openTab('Table Layout');
	await button('tablelayout.col-right').click();
	check(await until(async () => count(await slideXml(), '<a:gridCol ') === 3), 'Insert Right did not add the column');
	await button('tablelayout.col-left').click();
	check(await until(async () => count(await slideXml(), '<a:gridCol ') === 4), 'Insert Left did not add the column');
	const ids = colIds(await slideXml());
	// Catches: an inserted column copying its source's id, so two columns of the table share one.
	check(ids.length === 4 && new Set(ids).size === 4 && ids.includes(20000) && ids.includes(20001), `the column ids after two inserts are ${JSON.stringify(ids)}`);
	const again = await savedBytes();
	await open(again, 'ids-again.pptx');
	check(JSON.stringify(colIds(await slideXml())) === JSON.stringify(ids), `the column ids changed on reopen: ${JSON.stringify(colIds(await slideXml()))} (was ${JSON.stringify(ids)})`);

	// Catches: any of this throwing an uncaught page error.
	check(pageErrors.length === 0, `uncaught page errors: ${pageErrors}`);
} catch (e) {
	failures.push(`threw: ${e.message.split('\n')[0]}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx table merge:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx table merge: a drag or Shift+click selects a range of cells, Merge Cells merges it (one cell, caret in it, text gathered, Tab skips the covered cells, a range over part of a merge takes in all of it), Split Cells splits it back, Align Top/Center/Bottom set and paint where the text sits, each is one undo step, a save and reopen keep them, and the grid columns keep and add their ids');
