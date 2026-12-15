// SPDX-License-Identifier: MIT
/**
 * xlsx fill handle as Excel has it (#1194): dragging it continues a two-seed list (Mon, Tue -> Wed, Thu, Fri), a
 * double-click on it fills down to the end of the data beside the selection (it does not open the cell editor), the Auto Fill
 * Options button re-does the fill as Copy Cells in one undo step and goes away on Escape or a click elsewhere, and
 * Home > Fill > Series... fills a linear series up to its stop value. Real mouse and keyboard against the xlsx demo
 * (Chromium by default; SELECTION_BROWSERS=chromium,webkit,firefox). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-fill-series.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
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

const text = (ref, s) => `<c r="${ref}" t="inlineStr"><is><t>${s}</t></is></c>`;
/**
 * A1 Mon, A2 Tue (two-seed list); C1:C5 neighbour data and D1 "Item 1" (double-click); F1 "Item 1" (Auto Fill Options);
 * H1 1 (Series dialog); J1 Tue, K1 Mon (nothing here, a spare).
 */
const workbook = () => {
	const rows = [
		[text('A1', 'Mon'), text('C1', 'a'), text('D1', 'Item 1'), text('F1', 'Item 1'), '<c r="H1"><v>1</v></c>'],
		[text('A2', 'Tue'), text('C2', 'b')],
		[text('C3', 'c')],
		[text('C4', 'd')],
		[text('C5', 'e')],
	];
	const sheetData = rows.map((cells, i) => `<row r="${i + 1}">${cells.join('')}</row>`).join('');
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Fill" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="1"><xf/></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', `${XML}<worksheet ${NS}><sheetData>${sheetData}</sheetData></worksheet>`],
	]);
};

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step('viewer is up', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c') && el.shadowRoot.querySelector('.xfb-name'));
	}, null, { timeout: 60_000, polling: 'raf' }));
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
	});
	await page.locator('input[type=file]').setInputFiles({ name: 'fill.xlsx', mimeType: 'application/octet-stream', buffer: workbook() });
	await step('workbook opens', pollUntil(page, () => {
		const el = document.querySelector('nitro-xlsx');
		return [...el.shadowRoot.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim()).join();
	}, null, (t) => t === 'Fill', { timeout: TIMEOUT, label: 'sheet tabs' }));
	// The grid is this workbook's (not the demo's, whose geometry differs) once its first cell is painted.
	await step('the workbook is painted', waitCell(page, 'A1', 'Mon'));
};

/** Centre of every column and row header, in client pixels. */
const geom = (page) =>
	page.evaluate(() => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const m = (s, a, b) => [...sr.querySelectorAll(s)].map((e) => { const r = e.getBoundingClientRect(); return [r[a], r[b]]; });
		return { cols: m('.xg-hdr-col .xg-hd', 'x', 'width'), rows: m('.xg-hdr-row .xg-hd', 'y', 'height') };
	});
const COL = (ref) => ref.charCodeAt(0) - 65;
const point = (g, ref) => {
	const c = COL(ref);
	const r = Number(ref.slice(1)) - 1;
	return { x: g.cols[c][0] + g.cols[c][1] / 2, y: g.rows[r][0] + g.rows[r][1] / 2 };
};
/** What a cell shows ('' when nothing is painted for it). */
const shown = (page, ref) =>
	page.evaluate((r) => { const n = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid=cell-${r}]`); return n ? n.textContent.trim() : ''; }, ref);
const waitCell = (page, ref, want) =>
	pollUntil(page, (r) => { const n = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid=cell-${r}]`); return n ? n.textContent.trim() : ''; }, ref, (t) => t === want, { timeout: TIMEOUT, label: `${ref} shows "${want}"` });
const waitSelection = (page, want) =>
	pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === want, { timeout: TIMEOUT, label: `selection is ${want}` });
/**
 * Centre of the fill handle once it is drawn at the bottom-right corner of `last`, the selection's last cell. The engine
 * reports a selection before the overlay repaints, so a handle found earlier is still the previous selection's: pressing
 * there lands on a cell, not on the handle (a person only ever presses the handle they can see).
 */
const handle = (page, g, last) => {
	const c = COL(last);
	const r = Number(last.slice(1)) - 1;
	const corner = { x: g.cols[c][0] + g.cols[c][1], y: g.rows[r][0] + g.rows[r][1] };
	return step(`the fill handle is drawn at ${last}`, pollUntil(page, (want) => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		for (const q of ['.nx-sel-handle', '.xg-handle']) {
			for (const h of sr.querySelectorAll(q)) {
				const b = h.getBoundingClientRect();
				if (!b.width || !b.height) continue;
				const x = b.x + b.width / 2, y = b.y + b.height / 2;
				if (Math.abs(x - want.x) <= 6 && Math.abs(y - want.y) <= 6) return { x, y };
			}
		}
		return null;
	}, corner, (h) => !!h, { timeout: TIMEOUT, label: 'fill handle' }));
};
/** Click a cell and wait until the engine has selected it. */
const select = async (page, g, ref) => {
	const p = point(g, ref);
	await page.mouse.click(p.x, p.y);
	await step(`${ref} is selected`, waitSelection(page, ref));
};
const dragHandle = async (page, g, from, to) => {
	const h = await handle(page, g, from);
	const p = point(g, to);
	await page.mouse.move(h.x, h.y);
	await page.mouse.down();
	await page.mouse.move(p.x, p.y, { steps: 8 });
	await page.mouse.up();
};
/** SHOTS=<dir> keeps a picture of the states a person would look at (for a PR); nothing else reads it. */
const snap = (page, name) => (process.env.SHOTS ? page.screenshot({ path: join(process.env.SHOTS, `${name}.png`) }) : null);
const optionsButton = (page) => page.getByTestId('fill-options');
const dialogsOpen = (page) => page.evaluate(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-edit'));

const CHECKS = [
	{
		id: 'xlsx.fill-series.drag-continues-a-two-seed-list-and-undoes-in-one-step',
		// Catches: Mon, Tue dragged down repeating Mon, Tue (the pre-#1194 behaviour), a fill that is not one undo step, and a
		// selection that does not grow to the filled block.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'A1');
			await page.keyboard.press('Shift+ArrowDown');
			await step('A1:A2 is selected', waitSelection(page, 'A1:A2'));
			await dragHandle(page, g, 'A2', 'A5');
			await step('A3 is Wed', waitCell(page, 'A3', 'Wed'));
			await step('A4 is Thu', waitCell(page, 'A4', 'Thu'));
			await step('A5 is Fri', waitCell(page, 'A5', 'Fri'));
			await snap(page, 'fill-drag-two-seeds');
			await step('the filled block is selected', waitSelection(page, 'A1:A5'));
			await page.keyboard.press('Control+z');
			await step('one Undo removes the whole fill', waitCell(page, 'A5', ''));
			if ((await shown(page, 'A3')) !== '' || (await shown(page, 'A2')) !== 'Tue') return `after one Undo A2="${await shown(page, 'A2')}" A3="${await shown(page, 'A3')}"`;
			return null;
		},
	},
	{
		id: 'xlsx.fill-series.double-click-fills-to-the-end-of-the-neighbour-data',
		// Catches: a double-click on the handle opening the cell editor instead of filling, a fill that stops short of or runs
		// past C5 (the last row of the data on the left), and a fill that is more than one undo step.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'D1');
			const h = await handle(page, g, 'D1');
			await page.mouse.dblclick(h.x, h.y);
			await step('D5 is Item 5', waitCell(page, 'D5', 'Item 5'));
			await snap(page, 'fill-double-click');
			if ((await shown(page, 'D2')) !== 'Item 2' || (await shown(page, 'D6')) !== '') return `D2="${await shown(page, 'D2')}" D6="${await shown(page, 'D6')}"`;
			if (await dialogsOpen(page)) return 'the cell editor opened on the double-click';
			await step('the filled block is selected', waitSelection(page, 'D1:D5'));
			await page.keyboard.press('Control+z');
			await step('one Undo removes the whole fill', waitCell(page, 'D5', ''));
			if ((await shown(page, 'D1')) !== 'Item 1') return `after Undo D1="${await shown(page, 'D1')}"`;
			return null;
		},
	},
	{
		id: 'xlsx.fill-series.options-button-copy-cells-is-one-undo-step',
		// Catches: no Auto Fill Options button after a drag, a menu without Excel's four entries, Copy Cells not copying (Item 1
		// kept stepping), the re-do leaving two undo steps (one Ctrl+Z must undo drag and re-do together), and a button that is
		// still there after Escape.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'F1');
			await dragHandle(page, g, 'F1', 'F3');
			await step('F3 is Item 3', waitCell(page, 'F3', 'Item 3'));
			await step('the Auto Fill Options button appears', optionsButton(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await snap(page, 'fill-options-button');
			await optionsButton(page).click();
			await page.getByTestId('fill-option-copy').waitFor({ state: 'visible', timeout: TIMEOUT });
			await snap(page, 'fill-options-menu');
			const names = await page.getByRole('menuitemradio').allTextContents();
			if (names.map((n) => n.replace(/^\W+/, '').trim()).join('|') !== 'Copy Cells|Fill Series|Fill Formatting Only|Fill Without Formatting') return `menu entries: ${names.join('|')}`;
			await page.getByTestId('fill-option-copy').click();
			await step('F3 is copied', waitCell(page, 'F3', 'Item 1'));
			if ((await shown(page, 'F2')) !== 'Item 1') return `F2="${await shown(page, 'F2')}", want Item 1`;
			await step('the button stays for another choice', optionsButton(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await page.keyboard.press('Escape');
			await step('Escape removes the button', optionsButton(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
			await page.keyboard.press('Control+z');
			await step('one Undo removes drag and re-do together', waitCell(page, 'F3', ''));
			if ((await shown(page, 'F2')) !== '' || (await shown(page, 'F1')) !== 'Item 1') return `after one Undo F1="${await shown(page, 'F1')}" F2="${await shown(page, 'F2')}"`;
			return null;
		},
	},
	{
		id: 'xlsx.fill-series.options-button-goes-away-on-the-next-selection',
		// Catches: an Auto Fill Options button that outlives a click on another cell (it must go with the selection change).
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'F1');
			await dragHandle(page, g, 'F1', 'F3');
			await step('F3 is Item 3', waitCell(page, 'F3', 'Item 3'));
			await step('the Auto Fill Options button appears', optionsButton(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await select(page, g, 'H1');
			await step('the click removes the button', optionsButton(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
			return null;
		},
	},
	{
		id: 'xlsx.fill-series.home-fill-series-fills-to-the-stop-value',
		// Catches: no Fill menu in the Editing group or no Series... entry, a dialog that ignores step or stop (1, 3, 5, 7, 9 and
		// no 11), a bad step that closes the dialog, a selection that does not grow to the series, and a fill that is not one
		// undo step.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'H1');
			await page.locator('.ox .rbn [data-testid="ribbon-command-fill"]').locator('visible=true').first().click();
			await page.getByRole('menuitem', { name: 'Series...', exact: true }).click();
			await step('the Series dialog opens', page.getByTestId('fill-series-dialog').waitFor({ state: 'visible', timeout: TIMEOUT }));
			await snap(page, 'fill-series-dialog');
			await page.getByTestId('fs-step').fill('two');
			await page.getByTestId('fs-ok').click();
			await step('a bad step is explained', page.getByTestId('fs-error').filter({ hasText: 'number' }).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await page.getByTestId('fs-step').fill('2');
			await page.getByTestId('fs-stop').fill('9');
			await page.getByTestId('fs-ok').click();
			await step('the dialog closes', page.getByTestId('fill-series-dialog').waitFor({ state: 'detached', timeout: TIMEOUT }));
			await step('H5 is 9', waitCell(page, 'H5', '9'));
			await snap(page, 'fill-series-done');
			const got = [];
			for (const r of ['H1', 'H2', 'H3', 'H4', 'H5', 'H6']) got.push(await shown(page, r));
			if (got.join() !== '1,3,5,7,9,') return `H1:H6 = ${got.join()}, want 1,3,5,7,9,`;
			await step('the series is selected', waitSelection(page, 'H1:H5'));
			await page.keyboard.press('Control+z');
			await step('one Undo removes the series', waitCell(page, 'H5', ''));
			if ((await shown(page, 'H1')) !== '1') return `after Undo H1="${await shown(page, 'H1')}"`;
			return null;
		},
	},
];

export async function runXlsxFillSeriesChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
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
	const summary = `xlsx fill series: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxFillSeriesChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
