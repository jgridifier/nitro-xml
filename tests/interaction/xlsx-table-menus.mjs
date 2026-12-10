// SPDX-License-Identifier: MIT
/**
 * Excel tables in a real browser (#1145): the Format as Table gallery and the header filter menus.
 * The workbook already holds a table (Table1, A1:C5, Medium 2) made of a real table part, with a column touching it (D) and a row
 * of data below it, so "only the table moves" and "the part survives a save" are about a file Excel wrote, not one this session made.
 *  - the gallery is a grid of 60 thumbnails in Light, Medium and Dark sections, each drawn from the engine's style definitions (the
 *    Medium 2 thumbnail's header is the colour the sheet paints that header), hovering names the style, and picking one inside the
 *    table restyles it in one undo step and saves into the table part;
 *  - a header button opens the filter menu (Sort A to Z, Sort Z to A, the value checklist with Select All, Clear Filter); OK hides the
 *    rows, Clear Filter shows them, sorting moves only the table's rows, each is one undo step, and the criteria and hidden rows are
 *    saved in xl/tables/table1.xml (never in the sheet's own autoFilter) and come back on reopen.
 * Real mouse and keyboard against the xlsx demo. Every wait is on page state (a synchronous predicate or a poll), never a fixed delay.
 * Run: node tests/interaction/xlsx-table-menus.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * SHOT_DIR=<dir> also saves 1440x900 screenshots of each state there.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, pollUntil, zipEntries } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 15_000;
const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const str = (r, t) => `<c r="${r}" t="inlineStr"><is><t>${t}</t></is></c>`;

/** Table1 over A1:C5 (Item, Qty, Price) with its own table part, D2:D5 touching it, and a lone row below a gap. */
function workbook() {
	const data = [['Bolt', 30, 1.5], ['Nut', 9, 0.25], ['Washer', 40, 0.1], ['Screw', 12, 0.75]];
	const rows = [`<row r="1">${['Item', 'Qty', 'Price'].map((t, c) => str(`${'ABC'[c]}1`, t)).join('')}</row>`];
	data.forEach(([name, qty, price], i) => {
		const r = i + 2;
		rows.push(`<row r="${r}">${str(`A${r}`, name)}<c r="B${r}"><v>${qty}</v></c><c r="C${r}"><v>${price}</v></c>${str(`D${r}`, `n${i + 1}`)}</row>`);
	});
	rows.push(`<row r="8">${str('A8', 'Other')}<c r="B8"><v>99</v></c></row>`);
	const table = `${XML}<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Table1" displayName="Table1" ref="A1:C5" totalsRowShown="0"><autoFilter ref="A1:C5"/><tableColumns count="3"><tableColumn id="1" name="Item"/><tableColumn id="2" name="Qty"/><tableColumn id="3" name="Price"/></tableColumns><tableStyleInfo name="TableStyleMedium2" showFirstColumn="0" showLastColumn="0" showRowStripes="1" showColumnStripes="0"/></table>`;
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/><Override PartName="/xl/tables/table1.xml" ContentType="${CT}.table+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="1"><xf/></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', `${XML}<worksheet ${NS} xmlns:r="${REL}"><sheetData>${rows.join('')}</sheetData><tableParts count="1"><tablePart r:id="rId1"/></tableParts></worksheet>`],
		['xl/worksheets/_rels/sheet1.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/table" Target="../tables/table1.xml"/></Relationships>`],
		['xl/tables/table1.xml', table],
	]);
}

const tid = (id) => `[data-testid="${id}"]`;
const el = (page, fn, arg) => inEl(page, 'xlsx', fn, arg);
const shot = async (page, name) => {
	if (!process.env.SHOT_DIR) return;
	// Menus and dialogs fade in: shoot once nothing is animating.
	await pollUntil(page, () => document.getAnimations({ subtree: true }).filter((a) => a.playState === 'running').length, null, (n) => n === 0, { timeout: T, label: 'animations settle' });
	await page.screenshot({ path: join(process.env.SHOT_DIR, `${name}.png`) });
};

async function load(page, bytes) {
	await el(page, async (e, sr, arr) => e.loadBuffer(new Uint8Array(arr).buffer, 'table.xlsx'), [...bytes]);
	await page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-A1]'), undefined, { timeout: T, polling: 50 });
}

/** What the sheet paints: the rows on screen (0-based), each header's text, the filter buttons' state, and the cells that matter. */
const painted = (page) =>
	el(page, (e, sr) => {
		const text = (r) => (sr.querySelector(`[data-testid=cell-${r}]`) || {}).textContent ?? null;
		const button = (c) => sr.querySelector(`[data-testid=table-filter-button-${c}1]`);
		return {
			rows: [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((x) => +x.dataset.index).filter((i) => i < 8),
			names: ['A2', 'A3', 'A4', 'A5'].map(text),
			beside: ['D2', 'D3', 'D4', 'D5'].map(text),
			below: text('A8'),
			buttons: sr.querySelectorAll('.xg-tb').length,
			on: ['A', 'B', 'C'].map((c) => !!button(c)?.classList.contains('xg-af-on')),
			headerFill: sr.querySelector('[data-testid=cell-A1]') ? getComputedStyle(sr.querySelector('[data-testid=cell-A1]')).backgroundColor : null,
		};
	});
/** Poll `read()` until `ok(seen)`; the timeout names what was last seen. */
async function until(label, read, ok) {
	const deadline = Date.now() + T;
	let seen;
	for (;;) {
		seen = await read();
		if (ok(seen)) return seen;
		if (Date.now() > deadline) throw new Error(`${label}: not met; last seen ${JSON.stringify(seen)}`);
		await new Promise((r) => setTimeout(r, 50));
	}
}
const waitState = (page, label, ok) => until(label, () => painted(page), ok);
const savedEntries = async (page) => zipEntries(Buffer.from(await el(page, async (e) => Array.from(await e.save()))));
const saved = async (page, part) => (await savedEntries(page))[part]?.().toString('utf8');

const centre = (page, selector) =>
	el(page, (e, sr, s) => {
		const b = sr.querySelector(s);
		if (!b) return null;
		const r = b.getBoundingClientRect();
		return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
	}, selector);

/** A real press on a table header's filter button; the menu is open (and loaded) when this returns. */
async function openMenu(page, col) {
	const at = await centre(page, `[data-testid=table-filter-button-${col}1]`);
	if (!at) throw new Error(`no filter button on ${col}1`);
	await page.mouse.click(at.x, at.y);
	await page.locator(tid('autofilter-menu')).waitFor({ state: 'visible', timeout: T });
	await pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('[data-testid=autofilter-value]').length, null, (n) => n > 0, { timeout: T, label: `${col} menu values` });
}
const menuClosed = (page) => pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=autofilter-menu]').hidden, null, (h) => h === true, { timeout: T, label: 'menu closes' });

async function clickCell(page, ref) {
	const at = await centre(page, `[data-testid=cell-${ref}]`);
	await page.mouse.click(at.x, at.y);
	await pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? '', null, (s) => s === ref, { timeout: T, label: `selection ${ref}` });
}

const CHECKS = [
	{
		id: 'xlsx.table-menus.filter-menu-hides-rows-clears-undoes-and-saves-in-the-table-part',
		// Catches: a header button that does nothing, a menu missing Sort A to Z, Sort Z to A, Select All or Clear Filter, OK hiding the wrong rows, a filter that also hides rows outside the table or writes the sheet's own autoFilter, Clear Filter or Undo needing more than one step, and hidden rows or criteria lost on save and reopen.
		async fn(page) {
			await load(page, workbook());
			await page.evaluate(() => {
				window.__tmErr = [];
				document.querySelector('nitro-xlsx').addEventListener('nitro-error', (e) => window.__tmErr.push(`${e.detail.code}: ${e.detail.message}`));
			});
			const start = await painted(page);
			if (start.buttons !== 3) return `${start.buttons} filter buttons on the existing table`;
			await openMenu(page, 'A');
			await shot(page, 'filter-menu');
			for (const id of ['autofilter-sort-asc', 'autofilter-sort-desc', 'autofilter-select-all', 'autofilter-clear-col', 'autofilter-ok']) {
				if (!(await page.locator(tid(id)).count())) return `the menu has no ${id}`;
			}
			const sortLabels = await page.locator(`${tid('autofilter-sort-asc')}, ${tid('autofilter-sort-desc')}`).allTextContents();
			if (sortLabels.join('|') !== 'Sort A to Z|Sort Z to A') return `sort entries read ${sortLabels}`;
			const values = await page.locator(tid('autofilter-value')).evaluateAll((l) => l.map((x) => x.parentElement.textContent));
			if (values.join(',') !== 'Bolt,Nut,Screw,Washer') return `the checklist lists ${values}`;
			if (!(await page.locator(tid('autofilter-clear-col')).isDisabled())) return 'Clear Filter is enabled on an unfiltered column';
			// Keep Nut and Screw.
			await page.locator(tid('autofilter-select-all')).uncheck();
			for (const v of ['Nut', 'Screw']) await page.locator('label.xg-af-item', { hasText: new RegExp(`^${v}$`) }).locator('input').check();
			await page.locator(tid('autofilter-ok')).click();
			await menuClosed(page);
			const hidden = await waitState(page, 'Bolt and Washer rows hidden', (s) => !s.rows.includes(1) && !s.rows.includes(3));
			if (JSON.stringify(hidden.rows) !== '[0,2,4,5,6,7]') return `rows on screen after the filter: ${hidden.rows}`;
			if (!hidden.on[0] || hidden.on[1]) return `filtered state of the buttons: ${hidden.on}`;
			if (hidden.below !== 'Other') return 'the row below the table was touched';
			await shot(page, 'filtered');
			// One undo step takes the filter back, one redo brings it again.
			await page.keyboard.press('Control+z');
			const undone = await waitState(page, 'Ctrl+Z shows every row', (s) => s.rows.includes(1) && s.rows.includes(3));
			if (undone.on[0]) return 'the button still shows a filter after Ctrl+Z';
			await page.keyboard.press('Control+Shift+z');
			await waitState(page, 'Ctrl+Shift+Z hides them again', (s) => !s.rows.includes(1) && s.on[0]);
			// Saved: the criteria in the table part, the hidden rows in the sheet, no autoFilter on the sheet.
			const entries = await savedEntries(page);
			const part = entries['xl/tables/table1.xml']?.().toString('utf8') ?? '';
			if (!/<autoFilter ref="A1:C5"><filterColumn colId="0"><filters( blank="1")?><filter val="Nut"\/><filter val="Screw"\/><\/filters><\/filterColumn><\/autoFilter>/.test(part)) return `the table part is wrong: ${part}`;
			if (!/<tableColumns count="3">/.test(part) || !/TableStyleMedium2/.test(part)) return `the table part lost its columns or style: ${part}`;
			const sheet = entries['xl/worksheets/sheet1.xml']?.().toString('utf8') ?? '';
			if (/<autoFilter/.test(sheet)) return 'the table filter was written as the sheet\'s own autoFilter';
			if (!/<row r="2"[^>]*hidden="1"/.test(sheet) || !/<row r="4"[^>]*hidden="1"/.test(sheet) || /<row r="3"[^>]*hidden="1"/.test(sheet)) return `hidden rows in the sheet part: ${sheet}`;
			if (!/<tablePart /.test(sheet)) return 'the sheet lost its tablePart';
			// Reopened from the saved file: still filtered.
			const bytes = await el(page, async (e) => Array.from(await e.save()));
			await load(page, Buffer.from(bytes));
			await waitState(page, 'the reopened file is still filtered', (s) => s.buttons === 3 && !s.rows.includes(1) && s.on[0]);
			await shot(page, 'reopened');
			// Clear Filter: the rows return and the button goes off, in one step.
			await openMenu(page, 'A');
			if (await page.locator(tid('autofilter-clear-col')).isDisabled()) return 'Clear Filter is disabled on a filtered column';
			await page.locator(tid('autofilter-clear-col')).click();
			await menuClosed(page);
			await waitState(page, 'Clear Filter shows every row', (s) => s.rows.includes(1) && s.rows.includes(3) && !s.on[0]);
			await page.keyboard.press('Control+z');
			await waitState(page, 'one Ctrl+Z brings the filter back', (s) => !s.rows.includes(1) && s.on[0]);
			const afterClear = await saved(page, 'xl/tables/table1.xml');
			if (!/<filterColumn colId="0">/.test(afterClear ?? '')) return `the filter was not kept by the undo: ${afterClear}`;
			const errs = await page.evaluate(() => window.__tmErr);
			return errs.length ? `errors: ${errs}` : null;
		},
	},
	{
		id: 'xlsx.table-menus.sort-moves-only-the-tables-rows-in-one-undo-step',
		// Catches: Sort Z to A reaching the column that touches the table or the row below it, ordering by the wrong column, Undo needing more than one step, and the sort left out of the table part.
		async fn(page) {
			await load(page, workbook());
			await openMenu(page, 'B');
			await page.locator(tid('autofilter-sort-desc')).click();
			await menuClosed(page);
			// Qty descending: Washer 40, Bolt 30, Screw 12, Nut 9.
			const sorted = await waitState(page, 'rows follow Qty, largest first', (s) => s.names.join() === 'Washer,Bolt,Screw,Nut');
			if (sorted.beside.join() !== 'n1,n2,n3,n4') return `the column beside the table moved: ${sorted.beside}`;
			if (sorted.below !== 'Other') return 'the row below the table moved';
			await shot(page, 'sorted');
			const part = await saved(page, 'xl/tables/table1.xml');
			if (!/<sortState ref="A2:C5"><sortCondition descending="1" ref="B2:B5"\/><\/sortState>/.test(part ?? '')) return `the sort is not in the table part: ${part}`;
			await page.keyboard.press('Control+z');
			await waitState(page, 'one Ctrl+Z restores the order', (s) => s.names.join() === 'Bolt,Nut,Washer,Screw');
			await openMenu(page, 'A');
			await page.locator(tid('autofilter-sort-asc')).click();
			await menuClosed(page);
			const asc = await waitState(page, 'Sort A to Z', (s) => s.names.join() === 'Bolt,Nut,Screw,Washer');
			return asc.beside.join() === 'n1,n2,n3,n4' ? null : `the column beside the table moved: ${asc.beside}`;
		},
	},
	{
		id: 'xlsx.table-menus.gallery-is-a-grid-of-real-style-thumbnails-and-restyles-in-one-step',
		// Catches: a gallery that is still a list or has fewer than the 60 styles, sections not named Light, Medium and Dark, thumbnails that are not the colours the style paints, no style name on hover, a pick that opens Create Table inside an existing table or takes more than one undo step, and a restyle that is not saved into the table part.
		async fn(page) {
			await load(page, workbook());
			await clickCell(page, 'B3');
			const before = await painted(page);
			await page.locator(tid('ribbon-command-home.format-as-table')).click();
			const gallery = page.locator(tid('table-gallery'));
			await gallery.waitFor({ state: 'visible', timeout: T });
			// The tiles open at once; the engine's drawings land a moment later.
			await until('all 60 thumbnails drawn', () => gallery.locator('.tgi svg').count(), (n) => n === 60);
			const shape = await gallery.evaluate((g) => ({
				tiles: g.querySelectorAll('.tgi').length,
				sections: [...g.querySelectorAll('.lgm-h')].map((h) => h.textContent),
				counts: [...g.querySelectorAll('.tgm-g')].map((s) => s.querySelectorAll('.tgi').length),
				distinct: new Set([...g.querySelectorAll('.tgi svg')].map((s) => s.innerHTML)).size,
				columns: getComputedStyle(g.querySelector('.tgm-g')).gridTemplateColumns.split(' ').length,
			}));
			if (shape.tiles !== 60) return `the gallery has ${shape.tiles} tiles`;
			if (shape.sections.join() !== 'Light,Medium,Dark' || shape.counts.join() !== '21,28,11') return `sections ${shape.sections} hold ${shape.counts}`;
			if (shape.columns !== 7) return `the grid is ${shape.columns} across`;
			// The engine's styles Medium 16-21 and Dark 8-11 are drawn like Medium 2-7 and Dark 1-4 (the #1198 definitions), so 50 differ.
			if (shape.distinct < 50) return `only ${shape.distinct} different thumbnails`;
			await shot(page, 'style-gallery');
			// The Medium 2 thumbnail's header is the colour the sheet paints the Medium 2 header.
			const medium2 = page.locator(tid('ribbon-command-home.format-as-table-medium-2'));
			await medium2.hover();
			await until('hover names the style', () => gallery.locator('.tgm-n').textContent(), (t) => t === 'Table Style Medium 2');
			const fill = await medium2.evaluate((b) => b.querySelector('rect')?.getAttribute('fill'));
			const rgb = (hex) => `rgb(${[1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)).join(', ')})`;
			if (!fill || rgb(fill) !== before.headerFill) return `the thumbnail header is ${fill}, the sheet paints ${before.headerFill}`;
			await shot(page, 'style-gallery-hover');
			// A pick inside the table restyles it, no dialog, one undo step.
			await page.locator(tid('ribbon-command-home.format-as-table-dark-2')).click();
			const dark = await waitState(page, 'the header takes the Dark 2 fill', (s) => s.headerFill !== before.headerFill);
			if (await page.locator(tid('table-dialog')).count()) return 'picking a style inside a table opened Create Table';
			const part = await saved(page, 'xl/tables/table1.xml');
			if (!/name="TableStyleDark2"/.test(part ?? '') || /TableStyleMedium2/.test(part ?? '')) return `the table part holds the wrong style: ${part}`;
			await page.keyboard.press('Control+z');
			await waitState(page, 'one Ctrl+Z gives Medium 2 back', (s) => s.headerFill === before.headerFill);
			await page.keyboard.press('Control+Shift+z');
			await waitState(page, 'Ctrl+Shift+Z restyles again', (s) => s.headerFill === dark.headerFill);
			return null;
		},
	},
];

export async function runTableMenuChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
					const page = await context.newPage();
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n').slice(0, 12).join('\n')}`;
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
	return { ok: bad.length === 0, rows, summary: `xlsx table menus: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('') };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runTableMenuChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
