// SPDX-License-Identifier: MIT
/**
 * xlsx cut and paste is a MOVE (#1190): real Ctrl+X then Ctrl+V on the issue's two scenarios.
 * - A3 = 3, B3 = `A3*10`; cut A3:B3, paste at G5: H5 reads `=G5*10` and shows 30 (it showed 0).
 * - B1 = `A1*10`; cut A1, paste at D9: B1 reads `=D9*10` and still shows 30.
 * The moved cells leave their old place only when pasted, and the whole move is one undo step (Ctrl+Z restores every
 * formula and value, Ctrl+Y moves again). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-cut-move.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';

const RED = 'rgb(255, 199, 206)';
const NONE = 'rgba(0, 0, 0, 0)';

/**
 * Two sheets, `Data` and `Other` (A1 = 1), `Data`: A1 = 3, B1 = A1*10, A3 = 3, B3 = A3*10 (cached 30), A4 = 5, and a
 * conditional format over A3:B4 that fills the cells above 2 red.
 */
const workbook = () => {
	const sheet =
		`${XML}<worksheet ${NS}><sheetData>` +
		'<row r="1"><c r="A1"><v>3</v></c><c r="B1"><f>A1*10</f><v>30</v></c></row>' +
		'<row r="3"><c r="A3"><v>3</v></c><c r="B3"><f>A3*10</f><v>30</v></c></row>' +
		'<row r="4"><c r="A4"><v>5</v></c></row>' +
		'</sheetData>' +
		'<conditionalFormatting sqref="A3:B4"><cfRule type="cellIs" dxfId="0" priority="1" operator="greaterThan"><formula>2</formula></cfRule></conditionalFormatting>' +
		'</worksheet>';
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/><sheet name="Other" sheetId="2" r:id="rId3"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/><Relationship Id="rId3" Type="${REL}/worksheet" Target="worksheets/sheet2.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="1"><xf/></cellXfs><dxfs count="1"><dxf><fill><patternFill><bgColor rgb="FFFFC7CE"/></patternFill></fill></dxf></dxfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', sheet],
		['xl/worksheets/sheet2.xml', `${XML}<worksheet ${NS}><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>`],
	]);
};

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const ready = (page) =>
	page.waitForFunction(
		() => {
			const el = document.querySelector('nitro-xlsx');
			return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c'));
		},
		null,
		{ timeout: 60_000, polling: 'raf' },
	);

/** The demo with this test's workbook loaded, an editor, with the host's `error` events recorded. */
const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
	});
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'cut.xlsx', mimeType: 'application/octet-stream', buffer: workbook() });
	// Sync predicate (the old document is torn down while the new one opens): the new workbook's tab and cell are up.
	await step('workbook opens', page.waitForFunction(() => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const tabs = [...sr.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim());
		const b3 = sr.querySelector('[data-testid="cell-B3"]');
		return tabs.join() === 'Data,Other' && !!b3 && b3.textContent.trim() === '30';
	}, null, { timeout: TIMEOUT, polling: 'raf' }));
};

/** The text a cell shows ('' for an empty or not rendered cell). */
const shown = (page, ref) =>
	page.evaluate((r) => {
		const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
		return c ? c.textContent.trim() : '';
	}, ref);
const waitShown = (page, ref, want) => pollUntil(page, (r) => {
	const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
	return c ? c.textContent.trim() : '';
}, ref, (t) => t === want, { timeout: TIMEOUT, label: `${ref} shows ${JSON.stringify(want)}` });
/** The fill the grid paints a cell with ('' for a cell that is not rendered). */
const fillOf = (page, ref) =>
	page.evaluate((r) => {
		const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
		return c ? getComputedStyle(c).backgroundColor : '';
	}, ref);
const waitFill = (page, ref, want) => pollUntil(page, (r) => {
	const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
	return c ? getComputedStyle(c).backgroundColor : '';
}, ref, (f) => f === want, { timeout: TIMEOUT, label: `${ref} is filled ${want}` });
const formulaBar = (page) => inEl(page, 'xlsx', (el, sr) => (sr.querySelector('.xfb-field') || {}).textContent?.trim() ?? '');
const waitFormulaBar = (page, want) => pollUntil(page, () => {
	const f = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-field');
	return f ? f.textContent.trim() : '';
}, null, (t) => t === want, { timeout: TIMEOUT, label: `formula bar reads ${want}` });
const errors = (page) => page.evaluate(() => window.__errors.slice());

/** Where grid cell (col, row) is on screen, from the cells A1, B1 and A3, which this workbook always paints. */
const grids = new WeakMap();
const grid = async (page) => {
	// Measured once, while all three cells are still painted (a cut empties one of them).
	if (grids.has(page)) return grids.get(page);
	// Waits on state, read inside the page: WebKit can report no box for a cell that is in the DOM with its value.
	const rects = await pollUntil(page, () => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		return ['A1', 'B1', 'A3'].map((r) => {
			const c = sr.querySelector(`[data-testid="cell-${r}"]`);
			if (!c) return null;
			const b = c.getBoundingClientRect();
			return { x: b.x, y: b.y, width: b.width, height: b.height };
		});
	}, null, (rs) => rs.every((b) => b && b.width > 0 && b.height > 0), { timeout: TIMEOUT, label: 'A1, B1 and A3 are not painted' });
	const [a1, b1, a3] = rects;
	const w = b1.x - a1.x;
	const h = (a3.y - a1.y) / 2;
	const at = (col, row) => ({ x: a1.x + w * col + w / 2, y: a1.y + h * row + h / 2 });
	grids.set(page, at);
	return at;
};

/** Real Ctrl+X on `from` (a cell, or a range given by its two corner cells), then real Ctrl+V on `to` (zero-based col, row). */
const cutPaste = async (page, from, to, between) => {
	const at = await grid(page);
	const [first, last] = from;
	const p = at(...first);
	await page.mouse.click(p.x, p.y);
	if (last) {
		const q = at(...last);
		await page.keyboard.down('Shift');
		await page.mouse.click(q.x, q.y);
		await page.keyboard.up('Shift');
	}
	// The cut is marked (its outline is up) once the editor has taken the cells; a paste before that has nothing to move.
	await page.keyboard.press('Control+x');
	await step('cut outline shows', waitOutline(page, true));
	if (between) await between();
	const t = at(...to);
	await page.mouse.click(t.x, t.y);
	await page.keyboard.press('Control+v');
};

/** Selects a sheet tab by name. */
const openTab = async (page, name) => {
	await page.locator('.shbar .sheets [role=tab]', { hasText: new RegExp(`^${name}$`) }).click();
	await step(`sheet ${name} opens`, page.waitForFunction((n) => {
		const t = [...document.querySelectorAll('.shbar .sheets [role=tab]')].find((x) => x.textContent.trim() === n);
		return !!t && t.getAttribute('aria-current') === 'true';
	}, name, { timeout: TIMEOUT, polling: 'raf' }));
};

const outlined = (page) => page.evaluate(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-sel-cut'));
const waitOutline = (page, want) => pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-sel-cut'), null, (v) => v === want, { timeout: TIMEOUT, label: `cut outline ${want ? 'shown' : 'gone'}` });

/** Types `text` into the cell at `to` and waits until it shows: everything queued before it has been handled. */
const typeAt = async (page, ref, col, row, text) => {
	const at = await grid(page);
	const p = at(col, row);
	await page.mouse.click(p.x, p.y);
	await page.keyboard.type(text);
	await page.keyboard.press('Enter');
	await step(`${ref} shows ${text}`, waitShown(page, ref, text));
};

export { open, grid, shown, waitShown, waitFormulaBar, formulaBar };

const CHECKS = [
	{
		id: 'xlsx.cut-paste-block-moves-its-formulas',
		// Catches: #1190, a cut A3:B3 pasted at G5 keeping `=A3*10` in H5 (reading the emptied A3: 0), the moved block
		// still on the sheet after the paste, or the cells leaving at the cut instead of the paste.
		fn: async (page) => {
			await cutPaste(page, [[0, 2], [1, 2]], [6, 4]);
			await step('H5 shows 30', waitShown(page, 'H5', '30'));
			await step('G5 holds the 3', waitShown(page, 'G5', '3'));
			await step('A3 left', waitShown(page, 'A3', ''));
			await step('B3 left', waitShown(page, 'B3', ''));
			const at = await grid(page);
			const h5 = at(7, 4);
			await page.mouse.click(h5.x, h5.y);
			await step('H5 formula', waitFormulaBar(page, '=G5*10'));
			const e = await errors(page);
			return e.length ? `errors: ${JSON.stringify(e)}` : null;
		},
	},
	{
		id: 'xlsx.cut-paste-cell-moves-the-formulas-that-read-it',
		// Catches: #1190, a formula outside the cut (B1 = A1*10) still reading A1 after A1 moved to D9 (dropping to 0),
		// a move that takes more than one undo step, and an undo or redo that leaves a formula or value behind.
		fn: async (page) => {
			await cutPaste(page, [[0, 0]], [3, 8]);
			await step('D9 holds the 3', waitShown(page, 'D9', '3'));
			await step('B1 still shows 30', waitShown(page, 'B1', '30'));
			await step('A1 left', waitShown(page, 'A1', ''));
			const at = await grid(page);
			const b1 = at(1, 0);
			await page.mouse.click(b1.x, b1.y);
			await step('B1 formula follows the move', waitFormulaBar(page, '=D9*10'));
			// One undo step: the 3 is back in A1, D9 is empty again and B1 reads A1 again.
			await page.keyboard.press('Control+z');
			await step('undo puts A1 back', waitShown(page, 'A1', '3'));
			await step('undo empties D9', waitShown(page, 'D9', ''));
			// (The formula bar is not repainted by an undo; reselect the cell to read what it holds now.)
			const reselect = async () => {
				const away = at(5, 5);
				await page.mouse.click(away.x, away.y);
				await page.mouse.click(b1.x, b1.y);
			};
			await reselect();
			await step('undo restores B1', waitFormulaBar(page, '=A1*10'));
			if ((await shown(page, 'B1')) !== '30') return `after undo B1 shows ${await shown(page, 'B1')}`;
			await page.keyboard.press('Control+y');
			await step('redo moves again', waitShown(page, 'D9', '3'));
			await reselect();
			await step('redo rewrites B1', waitFormulaBar(page, '=D9*10'));
			if ((await shown(page, 'B1')) !== '30') return `after redo B1 shows ${await shown(page, 'B1')}`;
			const e = await errors(page);
			return e.length ? `errors: ${JSON.stringify(e)}` : null;
		},
	},
	{
		id: 'xlsx.cut-paste-to-another-sheet',
		// Catches: #1190, a cut-paste to another sheet that refused or left B1 reading the emptied A1; the moved cell's
		// formula must read through to the sheet it left.
		fn: async (page) => {
			await cutPaste(page, [[0, 0]], [3, 8], () => openTab(page, 'Other'));
			await step('D9 holds the 3 on Other', waitShown(page, 'D9', '3'));
			await openTab(page, 'Data');
			await step('A1 left Data', waitShown(page, 'A1', ''));
			await step('B1 still shows 30', waitShown(page, 'B1', '30'));
			const at = await grid(page);
			const b1 = at(1, 0);
			await page.mouse.click(b1.x, b1.y);
			await step('B1 reads Other', waitFormulaBar(page, '=Other!D9*10'));
			const e = await errors(page);
			return e.length ? `errors: ${JSON.stringify(e)}` : null;
		},
	},
	{
		id: 'xlsx.cut-paste-cf-block-to-another-sheet',
		// Catches: #1203, a cut-paste to another sheet that refuses a block under a conditional format, leaves the old
		// rule over the cells that moved (a value typed there paints red), drops the rule from the moved cells (the
		// destination paints nothing) or takes the rule off the cells that stayed; and an undo that leaves it behind.
		fn: async (page) => {
			await cutPaste(page, [[0, 2], [1, 2]], [3, 8], () => openTab(page, 'Other'));
			await step('D9 holds the 3 on Other', waitShown(page, 'D9', '3'));
			await step('E9 shows 30', waitShown(page, 'E9', '30'));
			await step('D9 paints the moved rule', waitFill(page, 'D9', RED));
			await step('E9 paints the moved rule', waitFill(page, 'E9', RED));
			await openTab(page, 'Data');
			await step('A3 left Data', waitShown(page, 'A3', ''));
			await step('A4 keeps the rule', waitFill(page, 'A4', RED));
			// A value typed where the block was no longer paints: the area was split, not just copied.
			await typeAt(page, 'A3', 0, 2, '9');
			const typed = await fillOf(page, 'A3');
			if (typed !== NONE) return `A3 paints ${typed} after the rule moved away`;
			// One undo for the typing, one for the move: both sheets are back as they were.
			await page.keyboard.press('Control+z');
			await step('undo takes the typing back', waitShown(page, 'A3', ''));
			await page.keyboard.press('Control+z');
			// The undo shows the sheet the move landed on: the cells are gone from it.
			await openTab(page, 'Other');
			await step('undo empties D9', waitShown(page, 'D9', ''));
			await step('undo empties E9', waitShown(page, 'E9', ''));
			const left = await fillOf(page, 'D9');
			if (left === RED) return 'D9 still paints the moved rule after the undo';
			await openTab(page, 'Data');
			await step('undo puts A3 back', waitShown(page, 'A3', '3'));
			await step('undo paints A3 again', waitFill(page, 'A3', RED));
			const e = await errors(page);
			return e.length ? `errors: ${JSON.stringify(e)}` : null;
		},
	},
	{
		id: 'xlsx.cut-paste-escape-cancels-the-cut',
		// Catches: a cut that keeps its outline after Escape, or that still moves the cells when pasted afterwards.
		fn: async (page) => {
			const at = await grid(page);
			const a1 = at(0, 0);
			await page.mouse.click(a1.x, a1.y);
			await page.keyboard.press('Control+x');
			await step('outline shows', waitOutline(page, true));
			await page.keyboard.press('Escape');
			await step('outline goes', waitOutline(page, false));
			const d9 = at(3, 8);
			await page.mouse.click(d9.x, d9.y);
			await page.keyboard.press('Control+v');
			await typeAt(page, 'G7', 6, 6, '8');
			if ((await shown(page, 'D9')) !== '') return `D9 shows ${await shown(page, 'D9')} after a paste of a cancelled cut`;
			if ((await shown(page, 'A1')) !== '3') return `A1 shows ${await shown(page, 'A1')}`;
			const e = await errors(page);
			return e.length ? `errors: ${JSON.stringify(e)}` : null;
		},
	},
	{
		id: 'xlsx.cut-paste-an-edit-cancels-the-cut',
		// Catches: a cut that survives an edit made after it (the outline stays and the paste still moves the cells).
		fn: async (page) => {
			const at = await grid(page);
			const a1 = at(0, 0);
			await page.mouse.click(a1.x, a1.y);
			await page.keyboard.press('Control+x');
			await step('outline shows', waitOutline(page, true));
			await typeAt(page, 'G5', 6, 4, '9');
			await step('outline goes', waitOutline(page, false));
			const d9 = at(3, 8);
			await page.mouse.click(d9.x, d9.y);
			await page.keyboard.press('Control+v');
			await typeAt(page, 'G7', 6, 6, '8');
			if ((await shown(page, 'D9')) !== '') return `D9 shows ${await shown(page, 'D9')} after an edit cancelled the cut`;
			if ((await shown(page, 'A1')) !== '3') return `A1 shows ${await shown(page, 'A1')}`;
			const e = await errors(page);
			return e.length ? `errors: ${JSON.stringify(e)}` : null;
		},
	},
];

export async function runXlsxCutMoveChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					// Only Chromium has these permission names; the other engines paste from the copy event's own data.
					if (name === 'chromium') await context.grantPermissions(['clipboard-read', 'clipboard-write']);
					const page = await context.newPage();
					let msg;
					try {
						await open(page, server.url);
						await grid(page);
						msg = await c.fn(page, server);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
						const seen = await page.evaluate(async () => ({ errors: window.__errors, selection: (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, cells: ['A1', 'B1', 'A3', 'B3', 'D9', 'G5', 'H5'].map((r) => { const n = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`); return `${r}=${n ? n.textContent.trim() : '-'}`; }) })).catch(() => null);
						msg += ` (page: ${JSON.stringify(seen)})`;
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
	const summary = `xlsx cut move: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxCutMoveChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
