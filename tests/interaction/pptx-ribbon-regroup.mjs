// SPDX-License-Identifier: MIT
/**
 * PowerPoint ribbon regroup and the contextual Table Layout tab (#1168, #1211), on the built pptx-full demo (Chromium).
 * Insert, Slide Show and View list PowerPoint's groups in PowerPoint's order for the controls the editor has; Table Layout
 * is offered only while a table or a cell caret is active and goes when the selection leaves the table; Insert Above, Below,
 * Left, Right and Delete Rows, Columns, Table each change the table in one undo step, keep the cell formats of the row or
 * column they were inserted from, and survive a save and a reopen. Real mouse and keyboard; waits on state only.
 * Run: node tests/interaction/pptx-ribbon-regroup.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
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
const FIXTURE = [['Name', 'Value'], ['Alpha', '42']];

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	page.setDefaultTimeout(15_000);
	const pageErrors = [];
	page.on('pageerror', (e) => pageErrors.push(String(e)));
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.readonly === false && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });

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
		check(await until(() => page.evaluate(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('td[data-row-index="1"][data-cell-index="0"]'))), `${name}: the table never painted`);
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
	const cellCount = (xml) => (xml.match(/<a:tc[ >]/g) || []).length;
	/** Rows of cell texts of the saved slide's first table. */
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
	const shape = async () => {
		const xml = await slideXml();
		return { texts: cellTexts(xml), rows: count(xml, '<a:tr '), cols: count(xml, '<a:gridCol '), margins: count(xml, 'marT="45720"'), tables: count(xml, '<a:tbl>') };
	};
	const shapeIs = (want) => async () => {
		const s = await shape();
		return Object.entries(want).every(([k, v]) => JSON.stringify(s[k]) === JSON.stringify(v));
	};
	const selection = () => page.evaluate(() => document.querySelector('nitro-pptx').getSelection());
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
	const clickCell = async (r, c) => {
		const sel = `td[data-row-index="${r}"][data-cell-index="${c}"]`;
		let box = null;
		// The slide is fitted and repainted after a load: click once the cell holds still.
		check(
			await until(
				async () => {
					await page.evaluate((s) => document.querySelector('nitro-pptx').shadowRoot.querySelector(s)?.scrollIntoView({ block: 'center', inline: 'center' }), sel);
					const now = await rect(sel);
					const still = !!now && !!box && JSON.stringify(now) === JSON.stringify(box);
					box = now;
					return still;
				},
			),
			`cell ${r},${c} never held still`,
		);
		await page.mouse.click(box.x + 6, box.y + box.h / 2);
		check(await until(() => caretIn(r, c)), `a click did not put the caret in cell ${r},${c}`);
	};
	const clickEmptySlide = async () => {
		const slide = await rect('[aria-roledescription=slide]');
		await page.mouse.click(slide.x + slide.w - 8, slide.y + slide.h - 8);
		check(await until(async () => !(await selection()).shapeId), 'a click on the empty slide did not clear the selection');
	};

	// ---- ribbon helpers (the ribbon is in the page, not in the element's shadow root) ----
	const tabNames = () => page.evaluate(() => [...document.querySelectorAll('.ox [role=tab][data-t]')].map((t) => t.dataset.t));
	const openTab = async (name) => {
		await page.getByRole('tab', { name, exact: true }).click();
		check(await until(() => page.evaluate((n) => document.querySelector(`.ox [role=tab][data-t="${n}"]`)?.getAttribute('aria-selected') === 'true', name)), `the ${name} tab did not open`);
	};
	/** The open tab's groups, each with the labels of the controls the user sees in it. */
	const groups = () =>
		page.evaluate(() =>
			[...document.querySelectorAll('.ox .rbn .rg')]
				.filter((g) => !g.hidden)
				.map((g) => [g.getAttribute('aria-label'), [...g.querySelectorAll('.rb')].filter((b) => !b.hidden).map((b) => b.querySelector('span')?.textContent.trim() || b.getAttribute('aria-label'))]),
		);
	const tabGroups = async (name, want) => {
		await openTab(name);
		const ok = await until(groups, (g) => JSON.stringify(g) === JSON.stringify(want));
		check(ok, `${name} tab: expected ${JSON.stringify(want)}, got ${JSON.stringify(await groups())}`);
	};
	const button = (id) => page.locator(`.ox .rbn [data-testid="ribbon-command-${id}"]`);

	await open(DECK, 'table.pptx');

	// ---- Insert, Slide Show and View: PowerPoint's group order, only controls that work ----
	// Catches: the Insert tab keeping the Insert Row / Delete Row / Insert Column buttons PowerPoint does not have there,
	// or listing Pictures and Shapes before Tables, or under the old names (Picture, Shape); SmartArt and Equation sit
	// where PowerPoint puts them (after Icons, before Symbol).
	await tabGroups('Insert', [
		['Slides', ['New Slide']],
		['Tables', ['Table']],
		['Images', ['Pictures']],
		['Illustrations', ['Shapes', 'Icons', 'SmartArt', 'Chart']],
		['Links', ['Link']],
		['Comments', ['Comment']],
		['Text', ['Text Box', 'Header & Footer', 'WordArt']],
		['Symbols', ['Equation', 'Symbol']],
		['Media', ['Video', 'Audio']],
	]);
	// Catches: Presenter View sitting in Start Slide Show (PowerPoint puts it under Monitors).
	await tabGroups('Slide Show', [
		['Start Slide Show', ['From Beginning', 'From Current Slide']],
		['Monitors', ['Use Presenter View']],
		['Set Up', ['Set Up Slide Show', 'Hide Slide', 'Use Timings']],
	]);
	// Catches: Zoom listed before Show (PowerPoint reads Presentation Views, Show, Zoom), or Notes missing from Show.
	await tabGroups('View', [
		['Presentation Views', ['Normal', 'Slide Sorter']],
		['Show', ['Notes', 'Slide pane', 'Gridlines']],
		['Zoom', ['Zoom out', 'Zoom in', '100%', 'Fit to Window']],
		['Slides', ['Previous', 'Next']],
	]);
	// Catches: View > Show > Notes doing nothing, or not following the status bar's Notes button.
	const notesPressed = () => page.evaluate(() => document.querySelector('.ox [data-nts]').getAttribute('aria-pressed') === 'true');
	const showNotes = button('notes');
	check((await showNotes.getAttribute('aria-pressed')) === 'false', 'View > Show > Notes starts pressed');
	await showNotes.click();
	check(await until(notesPressed), 'View > Show > Notes did not open the notes pane');
	check(await until(async () => (await showNotes.getAttribute('aria-pressed')) === 'true'), 'View > Show > Notes did not show as pressed');
	await showNotes.click();
	check(await until(notesPressed, (v) => !v), 'View > Show > Notes did not close the notes pane');
	await openTab('Home');

	// ---- Table Layout: offered while a table or a caret in one is active ----
	// Catches: Table Layout showing with no table selected.
	check(JSON.stringify(await tabNames()) === JSON.stringify(['Home', 'Insert', 'Design', 'Transitions', 'Animations', 'Slide Show', 'Review', 'View']), `tabs with nothing selected: ${await tabNames()}`);
	await clickCell(1, 0);
	// Catches: the contextual tab not appearing when the caret is put in a table cell.
	check(await until(tabNames, (t) => t.includes('Table Layout')), `no Table Layout tab with the caret in a cell: ${await tabNames()}`);
	check((await tabNames()).at(-1) === 'Table Layout', `Table Layout is not the last tab: ${await tabNames()}`);
	await clickEmptySlide();
	// Catches: the tab staying after a click on the slide leaves the table.
	check(await until(tabNames, (t) => !t.includes('Table Layout')), `Table Layout stayed after a click on the slide: ${await tabNames()}`);
	const frame = await rect('[data-pptx-kind="table"]');
	await page.mouse.click(frame.x + 2, frame.y + frame.h / 2);
	// Catches: the tab missing while the table is selected as a whole (no caret in a cell).
	check(await until(tabNames, (t) => t.includes('Table Layout')), `no Table Layout tab with the table selected: ${await tabNames()}`);
	await clickEmptySlide();
	check(await until(tabNames, (t) => !t.includes('Table Layout')), 'Table Layout stayed after the table was deselected');
	await clickCell(1, 0);
	check(await until(tabNames, (t) => t.includes('Table Layout')), 'no Table Layout tab with the caret in a cell (second time)');
	await tabGroups('Table Layout', [
		['Rows & Columns', ['Insert Above', 'Insert Below', 'Insert Left', 'Insert Right']],
		['Delete', ['Delete Columns', 'Delete Rows', 'Delete Table']],
		['Merge', ['Merge Cells', 'Split Cells']],
		['Cell Size', ['Table Row Height: the height of the selected rows', 'Distribute Rows', 'Table Column Width: the width of the selected columns', 'Distribute Columns']],
		['Alignment', ['Align Top', 'Center Vertically', 'Align Bottom', 'Cell Margins']],
	]);
	// Catches: the open Table Layout tab going when its context ends but leaving the ribbon on no tab (it must fall back to Home).
	await clickEmptySlide();
	check(await until(tabNames, (t) => !t.includes('Table Layout')), 'Table Layout stayed after the selection left the table');
	check(await until(() => page.evaluate(() => document.querySelector('.ox [role=tab][aria-selected=true]')?.dataset.t)) && (await page.evaluate(() => document.querySelector('.ox [role=tab][aria-selected=true]')?.dataset.t)) === 'Home', 'the ribbon did not fall back to Home when Table Layout went');

	// ---- each Rows & Columns and Delete command: it changes the table, one Ctrl+Z restores it ----
	const before = await shape();
	check(JSON.stringify(before.texts) === JSON.stringify(FIXTURE) && before.margins === 4, `the fixture is not what the test expects: ${JSON.stringify(before)}`);
	const cases = [
		// id, what the table holds after it, caret cell after it (row, col) when the table is still there
		['tablelayout.row-above', { rows: 3, cols: 2, texts: [['Name', 'Value'], ['', ''], ['Alpha', '42']], margins: 6 }, [1, 0]],
		['tablelayout.row-below', { rows: 3, cols: 2, texts: [['Name', 'Value'], ['Alpha', '42'], ['', '']], margins: 6 }, [2, 0]],
		['tablelayout.col-left', { rows: 2, cols: 3, texts: [['', 'Name', 'Value'], ['', 'Alpha', '42']], margins: 6 }, [1, 0]],
		['tablelayout.col-right', { rows: 2, cols: 3, texts: [['Name', '', 'Value'], ['Alpha', '', '42']], margins: 6 }, [1, 1]],
		['tablelayout.delete-row', { rows: 1, cols: 2, texts: [['Name', 'Value']], margins: 2 }, [0, 0]],
		['tablelayout.delete-column', { rows: 2, cols: 1, texts: [['Value'], ['42']], margins: 2 }, [1, 0]],
	];
	for (const [id, want, caret] of cases) {
		await clickCell(1, 0);
		await openTab('Table Layout');
		// Catches: the command acting on another row or column than the caret's, or adding bare cells without the cell properties.
		await button(id).click();
		check(await until(shapeIs(want)), `${id}: expected ${JSON.stringify(want)}, got ${JSON.stringify(await shape())}`);
		// Catches: the caret left in the old cell after an insert (typing then goes into its text, #1479), or in a cell that
		// moved or is gone, so the next key or command acts on the wrong cell.
		check(await until(() => caretIn(...caret)), `${id}: the caret is not in cell ${caret}`);
		await page.keyboard.press('Control+z');
		// Catches: the command taking several undo steps, or Undo leaving the row, column or cells behind.
		check(await until(shapeIs({ texts: FIXTURE, rows: 2, cols: 2, margins: 4 })), `${id}: one Ctrl+Z did not restore the table: ${JSON.stringify(await shape())}`);
		await page.keyboard.press('Control+y');
		check(await until(shapeIs(want)), `${id}: Ctrl+Y did not redo it`);
		await page.keyboard.press('Control+z');
		check(await until(shapeIs({ texts: FIXTURE })), `${id}: the second Ctrl+Z did not restore the table`);
		await clickEmptySlide();
		await openTab('Home');
	}

	// Catches: text typed right after Insert Below going into the old cell, mid-word, with the new row left empty (#1479).
	await clickCell(1, 0);
	await openTab('Table Layout');
	await button('tablelayout.row-below').click();
	check(await until(shapeIs({ rows: 3 })), 'Insert Below did not add the row before typing');
	await page.keyboard.type('Beta');
	check(await until(shapeIs({ texts: [['Name', 'Value'], ['Alpha', '42'], ['Beta', '']] })), `typing after Insert Below: ${JSON.stringify((await shape()).texts)}`);
	await page.keyboard.press('Control+z');
	await page.keyboard.press('Control+z');
	check(await until(shapeIs({ texts: FIXTURE, rows: 2 })), 'two Ctrl+Z did not take back the typing and the row');
	await clickEmptySlide();
	await openTab('Home');

	// ---- Delete Rows on the last row removes the table, as PowerPoint does; one Ctrl+Z brings it back ----
	await clickCell(1, 0);
	await openTab('Table Layout');
	await button('tablelayout.delete-row').click();
	check(await until(shapeIs({ rows: 1 })), 'Delete Rows did not delete the row');
	check(await until(() => caretIn(0, 0)), 'the caret did not move to the row that took its place');
	await button('tablelayout.delete-row').click();
	// Catches: Delete Rows on the only row leaving an empty table (or refusing), where PowerPoint removes the table.
	check(await until(shapeIs({ tables: 0 })), `Delete Rows on the last row left the table: ${JSON.stringify(await shape())}`);
	// Catches: Table Layout staying open on a slide that has no table.
	check(await until(tabNames, (t) => !t.includes('Table Layout')), 'Table Layout stayed after its table was deleted');
	await page.keyboard.press('Control+z');
	check(await until(shapeIs({ tables: 1, rows: 1 })), 'Ctrl+Z did not bring the deleted table back');
	await page.keyboard.press('Control+z');
	check(await until(shapeIs({ texts: FIXTURE, rows: 2 })), 'the second Ctrl+Z did not restore the row');
	await clickEmptySlide();
	await openTab('Home');

	// ---- Delete Table ----
	await clickCell(0, 1);
	await openTab('Table Layout');
	await button('table.delete').click();
	check(await until(shapeIs({ tables: 0 })), 'Delete Table left the table');
	check(await until(tabNames, (t) => !t.includes('Table Layout')), 'Table Layout stayed after Delete Table');
	await page.keyboard.press('Control+z');
	check(await until(shapeIs({ texts: FIXTURE, tables: 1 })), 'Ctrl+Z did not bring the table back after Delete Table');
	await openTab('Home');

	// ---- save, reopen, check the XML ----
	await clickCell(1, 1);
	await openTab('Table Layout');
	await button('tablelayout.row-below').click();
	check(await until(shapeIs({ rows: 3 })), 'Insert Below did not add the row before the save');
	await button('tablelayout.col-right').click();
	check(await until(shapeIs({ cols: 3 })), 'Insert Right did not add the column before the save');
	const savedDeck = await savedBytes();
	await open(savedDeck, 'reopened.pptx');
	const xml = await slideXml();
	// Catches: the inserted row and column not reaching `a:tbl`, `a:gridCol`, `a:tr` and `a:tc`, or losing the cell properties.
	check(count(xml, '<a:tr ') === 3 && count(xml, '<a:gridCol ') === 3 && cellCount(xml) === 9, `the reopened table has the wrong structure: ${count(xml, '<a:tr ')} rows, ${count(xml, '<a:gridCol ')} gridCol, ${cellCount(xml)} tc`);
	check(count(xml, 'marT="45720"') === 9, `the inserted cells lost their cell properties: ${count(xml, 'marT="45720"')} of 9 cells keep them`);
	check(JSON.stringify(cellTexts(xml)) === JSON.stringify([['Name', 'Value', ''], ['Alpha', '42', ''], ['', '', '']]), `the reopened table holds ${JSON.stringify(cellTexts(xml))}`);
	check(count(xml, 'sz="1200"') === 13, `the inserted cells lost the text size of the cells they were copied from: ${count(xml, 'sz="1200"')}`);
	check(JSON.stringify(await tabNames()) === JSON.stringify(['Home', 'Insert', 'Design', 'Transitions', 'Animations', 'Slide Show', 'Review', 'View']), `a reopened deck shows Table Layout with nothing selected: ${await tabNames()}`);
	await clickCell(2, 2);
	check(await until(tabNames, (t) => t.includes('Table Layout')), 'no Table Layout tab with the caret in a cell of the reopened table');

	// Catches: any of this throwing an uncaught page error.
	check(pageErrors.length === 0, `uncaught page errors: ${pageErrors}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx ribbon regroup:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx ribbon regroup: Insert, Slide Show and View list PowerPoint\'s groups in order, Table Layout shows for a cell caret or a selected table and goes with it, Insert Above/Below/Left/Right and Delete Rows/Columns/Table change the table in one undo step, the last row deletes the table, and a save and reopen keep the cells');
