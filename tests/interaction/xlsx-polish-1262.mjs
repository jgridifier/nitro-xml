// SPDX-License-Identifier: MIT
/**
 * xlsx everyday polish (#1262), in a real browser:
 *  - Wrap Text turns an automatic row into the height of the lines the cell paints, and AutoFit Row Height (a header-border
 *    double-click, Home > Format) gives a wrapped row the same height: the painted line count times Excel's 15 pt line.
 *  - A filtered sheet shows its visible row numbers in blue and a funnel on the filtered column's arrow only; clearing the
 *    filter takes both away and "N of M records found" stays while the filter is on.
 *  - The status bar says Ready, Enter, Edit or Point as the cell editor does, and its live region is written on a change only.
 * Real mouse and keys against the xlsx demo (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-polish-1262.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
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
const LONG = 'The quick brown fox jumps over the lazy dog and keeps running through the green field until the sun sets behind the hills far away from the village where everybody sleeps quietly tonight';
const str = (ref, text, s = 0) => `<c r="${ref}"${s ? ` s="${s}"` : ''} t="inlineStr"><is><t>${text}</t></is></c>`;
/** Excel's line for 11 pt Calibri: 15 pt, 20 px. A wrapped row is as many of these as the cell paints lines. */
const LINE_PX = 20;
const BLUE = 'rgb(11, 102, 208)';

const book = (sheetXml) =>
	zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf/><xf applyAlignment="1"><alignment wrapText="1"/></xf></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', sheetXml],
	]);

/**
 * Column A is 30 characters wide. A1 holds a long text in an automatic row (Wrap Text target). Rows 3 and 5 hold the same text
 * wrapped, 15 pt by hand: the AutoFit targets. A7 is empty (typing).
 */
const wrapBook = () =>
	book(
		`${XML}<worksheet ${NS}><cols><col min="1" max="1" width="30" customWidth="1"/></cols><sheetData>` +
			`<row r="1">${str('A1', LONG)}</row>` +
			`<row r="3" ht="15" customHeight="1">${str('A3', LONG, 1)}</row>` +
			`<row r="5" ht="15" customHeight="1">${str('A5', LONG, 1)}</row>` +
			'</sheetData></worksheet>',
	);

/** A filter range A1:B7 with no filter on, and a cell below it (row 9) that is not part of it. */
const filterBook = () => {
	const rows = [['Name', 'Region'], ['Ann', 'East'], ['Bob', 'West'], ['Cy', 'East'], ['Di', 'West'], ['Eve', 'East'], ['Fay', 'West']];
	const body = rows.map((r, i) => `<row r="${i + 1}">${str(`A${i + 1}`, r[0])}${str(`B${i + 1}`, r[1])}</row>`).join('');
	return book(`${XML}<worksheet ${NS}><sheetData>${body}<row r="9">${str('A9', 'outside')}</row></sheetData><autoFilter ref="A1:B7"/></worksheet>`);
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

/** The demo with this test's workbook loaded as an editor. */
const open = async (page, base, bytes, firstCell) => {
	await page.addInitScript(() => {
		// Errors the page reports, quoted when a fit fails: an engine that refused the measured font table says so here.
		window.__nitroErrors = [];
		document.addEventListener('nitro-error', (e) => window.__nitroErrors.push(String(e.detail?.message ?? e.detail?.code ?? e.detail)), true);
	});
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'polish.xlsx', mimeType: 'application/octet-stream', buffer: bytes });
	await step('workbook opens', page.waitForFunction((ref) => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${ref}"]`)?.textContent.trim(), firstCell, { timeout: TIMEOUT, polling: 'raf' }));
	// The previous document's engine error flag must be gone before anything is typed.
	await step('the opened document is ready', page.waitForFunction(() => { const d = document.querySelector('nitro-xlsx').document; return !!d && !d._eR; }, null, { timeout: TIMEOUT, polling: 'raf' }));
};

/** Painted height in px of each row header, keyed by the row number shown. */
const rowHeights = (page) =>
	inEl(page, 'xlsx', (el, sr) => Object.fromEntries([...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((h) => [h.textContent.trim(), Math.round(h.getBoundingClientRect().height)])));
const waitRows = (page, want, label) =>
	step(label, page.waitForFunction(
		(w) => {
			const sr = document.querySelector('nitro-xlsx').shadowRoot;
			const s = Object.fromEntries([...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((h) => [h.textContent.trim(), Math.round(h.getBoundingClientRect().height)]));
			return Object.entries(w).every(([row, min]) => s[row] >= min);
		},
		want,
		{ timeout: TIMEOUT, polling: 'raf' },
	));

/** How many lines the cell paints: the distinct tops of the text's own line boxes. */
const paintedLines = (page, ref) =>
	inEl(
		page,
		'xlsx',
		(el, sr, r) => {
			const t = sr.querySelector(`[data-testid="cell-${r}"] .xg-t`);
			const box = t.querySelector('.xg-tx') || t;
			const range = document.createRange();
			range.selectNodeContents(box);
			return new Set([...range.getClientRects()].filter((q) => q.width > 0).map((q) => Math.round(q.top))).size;
		},
		ref,
	);

const rowHdr = (page, n) =>
	inEl(
		page,
		'xlsx',
		(el, sr, i) => {
			const hd = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((h) => +h.dataset.index === i);
			if (!hd) return null;
			const r = hd.getBoundingClientRect();
			return { x: r.left + r.width / 2, midY: r.top + r.height / 2, bottomY: r.bottom };
		},
		n - 1,
	);

const goTo = async (page, ref) => {
	await page.locator('.xfb-name').click();
	await page.keyboard.type(ref);
	await page.keyboard.press('Enter');
	await step(`selection is ${ref}`, pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` }));
};

const rib = (page, id) => page.getByTestId(`ribbon-command-${id}`).locator('visible=true');
const menuItem = (page, id) => page.locator('.dm:not([hidden])').getByTestId(`ribbon-command-${id}`);

/** The row's height must be the lines the cell paints times Excel's line; returns a problem string or null. */
const fitProblem = async (page, row, ref, label) => {
	const lines = await paintedLines(page, ref);
	const h = (await rowHeights(page))[String(row)];
	if (lines < 5 || lines > 8) return `${label}: ${ref} paints ${lines} lines, the fixture wants 5 to 8`;
	if (Math.abs(h - lines * LINE_PX) > 1) {
		// What the engine had to go on, so a failure on a browser that is not at hand says why (font, wrap width, the text laid out in one line).
		const diag = await inEl(
			page,
			'xlsx',
			(el, sr, r) => {
				const t = sr.querySelector(`[data-testid="cell-${r}"] .xg-t`);
				const cs = getComputedStyle(t);
				const probe = document.createElement('span');
				probe.style.cssText = 'position:absolute;visibility:hidden;white-space:pre';
				probe.textContent = t.textContent;
				t.append(probe);
				const oneLine = probe.getBoundingClientRect().width;
				probe.remove();
				return { clientWidth: t.clientWidth, fontSize: cs.fontSize, fontFamily: cs.fontFamily, padding: cs.paddingLeft + '/' + cs.paddingRight, oneLine, errors: window.__nitroErrors };
			},
			ref,
		);
		return `${label}: row ${row} is ${h}px for ${lines} painted lines, want ${lines * LINE_PX}px (${JSON.stringify(diag)})`;
	}
	return null;
};

// ---------- filter helpers ----------
const arrows = (page) =>
	inEl(page, 'xlsx', (el, sr) =>
		[...sr.querySelectorAll('.xg-af')].map((b) => ({ col: +b.dataset.afCol, funnel: getComputedStyle(b, '::before').clipPath !== 'none' })),
	);
/** Row number text -> computed colour, for the visible row headers. */
const rowColours = (page) =>
	inEl(page, 'xlsx', (el, sr) => Object.fromEntries([...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((h) => [h.textContent.trim(), getComputedStyle(h).color])));
const openArrow = async (page, col) => {
	await page.evaluate((c) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`.xg-af[data-af-col="${c}"]`).click(), col);
	await step('the filter menu opens', page.waitForFunction(() => { const m = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-af-menu'); return !!m && !m.hidden && !!m.querySelector('[data-testid="autofilter-value"]'); }, null, { timeout: TIMEOUT, polling: 'raf' }));
};
const menu = (page) => page.locator('nitro-xlsx').locator('.xg-af-menu');

// ---------- mode helpers ----------
const mode = (page) => page.evaluate(() => document.querySelector('.sb [data-status-mode]')?.textContent ?? null);
const waitMode = (page, want) =>
	step(`the status bar says ${want}`, page.waitForFunction((w) => document.querySelector('.sb [data-status-mode]')?.textContent === w, want, { timeout: TIMEOUT, polling: 'raf' }).catch(async (e) => {
		throw new Error(`${String(e.message).split('\n')[0]}; it says ${JSON.stringify(await mode(page))}`);
	}));

const CHECKS = [
	{
		id: 'xlsx.wrap-text-and-autofit-fit-the-painted-lines',
		book: wrapBook,
		first: 'A1',
		// Catches: a wrapped cell of 6 painted lines getting a row of 9 or 10 lines (the line count came from a flat per-character
		// width estimate, not the font's advances), Wrap Text leaving an automatic row one line tall, and AutoFit Row Height (the
		// header double-click, Home > Format) fitting differently from Wrap Text itself.
		fn: async (page) => {
			if ((await rowHeights(page))['1'] !== LINE_PX) return `row 1 starts at ${(await rowHeights(page))['1']}px, want ${LINE_PX}`;
			await goTo(page, 'A1');
			await rib(page, 'home.wrap-text').click();
			await waitRows(page, { 1: 2 * LINE_PX }, 'Wrap Text grows the automatic row');
			let problem = await fitProblem(page, 1, 'A1', 'Wrap Text');
			if (problem) return problem;

			const r3 = await rowHdr(page, 3);
			await page.mouse.move(r3.x, r3.bottomY - 2);
			await page.mouse.dblclick(r3.x, r3.bottomY - 2);
			await waitRows(page, { 3: 2 * LINE_PX }, 'the header double-click fits row 3');
			problem = await fitProblem(page, 3, 'A3', 'header double-click');
			if (problem) return problem;

			const r5 = await rowHdr(page, 5);
			await page.mouse.click(r5.x, r5.midY);
			await rib(page, 'cells.format').click();
			await menuItem(page, 'format.autofit-rows').click();
			await waitRows(page, { 5: 2 * LINE_PX }, 'Home > Format > AutoFit Row Height fits row 5');
			return fitProblem(page, 5, 'A5', 'Format > AutoFit Row Height');
		},
	},
	{
		id: 'xlsx.filtered-sheet-shows-blue-row-numbers-and-a-funnel',
		book: filterBook,
		first: 'A1',
		// Catches: a filtered range keeping black row numbers, a funnel missing on the filtered column's arrow or shown on the
		// others, the colour reaching rows outside the filter range, the colour or funnel staying after Clear Filter, and the
		// "N of M records found" text going away while the filter is on.
		fn: async (page) => {
			await step('the filter arrows are painted', page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-af').length === 2, null, { timeout: TIMEOUT, polling: 'raf' }));
			const before = await rowColours(page);
			if (Object.values(before).some((c) => c === BLUE)) return `row numbers are blue before any filter: ${JSON.stringify(before)}`;
			if ((await arrows(page)).some((a) => a.funnel)) return `an arrow shows a funnel before any filter: ${JSON.stringify(await arrows(page))}`;

			await openArrow(page, 1);
			await menu(page).getByTestId('autofilter-select-all').uncheck();
			await menu(page).locator('.xg-af-item').filter({ hasText: 'East' }).locator('input').check();
			await menu(page).getByTestId('autofilter-ok').click();
			await step('only the East rows are left', page.waitForFunction(() => document.querySelector('[data-af-found]')?.textContent === '3 of 6 records found', null, { timeout: TIMEOUT, polling: 'raf' }));
			// A selected row's number takes the selection colour; the active cell moves out of the range first.
			await goTo(page, 'A9');
			await step('row 1 is no longer the selected row', page.waitForFunction(() => ![...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-hdr-row .xg-hd-sel')].some((h) => h.textContent.trim() === '1'), null, { timeout: TIMEOUT, polling: 'raf' }));
			const on = await rowColours(page);
			for (const n of ['1', '2', '4', '6'])
				if (on[n] !== BLUE) {
					const classes = await inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((h) => `${h.textContent.trim()}:${h.className}`).join(' | '));
					return `row ${n} is ${on[n]} while filtered, want ${BLUE} (headers: ${classes})`;
				}
			for (const n of ['3', '5', '7']) if (n in on) return `row ${n} is hidden by the filter but its number is painted`;
			for (const n of ['8', '9']) if (on[n] === BLUE) return `row ${n} is outside the filter range but its number is blue`;
			const funnels = await arrows(page);
			if (funnels.length !== 2 || funnels.filter((a) => a.funnel).map((a) => a.col).join() !== '1') return `funnel on ${JSON.stringify(funnels)}, want column 1 only`;
			if ((await page.evaluate(() => document.querySelector('[data-af-found]')?.textContent)) !== '3 of 6 records found') return 'the records count did not stay while the filter is on';

			await openArrow(page, 1);
			await menu(page).getByTestId('autofilter-clear-col').click();
			await step('every row is back', page.waitForFunction(() => document.querySelector('[data-af-found]')?.textContent === '' && !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-hdr-row .xg-hd[data-index="6"]'), null, { timeout: TIMEOUT, polling: 'raf' }));
			const off = await rowColours(page);
			if (Object.values(off).some((c) => c === BLUE)) return `row numbers stay blue after Clear Filter: ${JSON.stringify(off)}`;
			if ((await arrows(page)).some((a) => a.funnel)) return `a funnel stays after Clear Filter: ${JSON.stringify(await arrows(page))}`;
			return null;
		},
	},
	{
		id: 'xlsx.status-bar-mode-follows-the-cell-editor',
		book: wrapBook,
		first: 'A1',
		// Catches: no mode in the status bar, a mode that lags or sticks (Enter after Enter was pressed, Edit after Esc), F2 and
		// the formula bar not saying Edit, a reference pointed at with an arrow not saying Point, the live region being
		// rewritten on every keystroke (a screen reader would repeat it) instead of on a change, and a missing polite announcement.
		fn: async (page) => {
			const attrs = await page.evaluate(() => {
				const s = document.querySelector('.sb [data-status-mode]');
				return s && { live: s.getAttribute('aria-live'), role: s.getAttribute('role') };
			});
			if (!attrs || attrs.live !== 'polite' || attrs.role !== 'status') return `the mode indicator is ${JSON.stringify(attrs)}, want a polite status region`;
			await waitMode(page, 'Ready');
			await goTo(page, 'A7');
			await waitMode(page, 'Ready');
			// Every write to the live region from here on is counted.
			await page.evaluate(() => {
				const s = document.querySelector('.sb [data-status-mode]');
				window.__modeWrites = 0;
				new MutationObserver((r) => { window.__modeWrites += r.length; }).observe(s, { childList: true, characterData: true, subtree: true });
			});
			await page.keyboard.type('a');
			await waitMode(page, 'Enter');
			await page.keyboard.type('bcd');
			await page.keyboard.press('Enter');
			await waitMode(page, 'Ready');
			const writes = await page.evaluate(() => window.__modeWrites);
			if (writes !== 2) return `typing four characters and pressing Enter wrote the live region ${writes} times, want 2 (Enter, Ready)`;
			await goTo(page, 'A7');
			await page.keyboard.press('F2');
			await waitMode(page, 'Edit');
			await page.keyboard.press('Escape');
			await waitMode(page, 'Ready');
			// The formula bar edits in Edit mode.
			await page.locator('.xfb-field').click();
			await waitMode(page, 'Edit');
			await page.keyboard.press('Escape');
			await waitMode(page, 'Ready');
			// A formula: typing is Enter, an arrow key at an operand position points at a cell, an operator is Enter again.
			await goTo(page, 'B9');
			await page.keyboard.type('=');
			await waitMode(page, 'Enter');
			await page.keyboard.press('ArrowUp');
			await waitMode(page, 'Point');
			await page.keyboard.type('+');
			await waitMode(page, 'Enter');
			await page.keyboard.press('Escape');
			await waitMode(page, 'Ready');
			return null;
		},
	},
];

export async function runXlsxPolish1262Checks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || process.env.ONLY.split(',').includes(k.id))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
						await open(page, server.url, c.book(), c.first);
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
	const summary = `xlsx polish 1262: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxPolish1262Checks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
