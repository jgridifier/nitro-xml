// SPDX-License-Identifier: MIT
/**
 * xlsx clock and print as Excel has them (#1258, #1259), against the xlsx demo with a real mouse and keyboard:
 *  - `=TODAY()` shows today's date as m/d/yyyy (computed here from the browser's own Date), `=TODAY()+30` shows the date
 *    30 days on (not a serial), `=NOW()` shows a date and a time, and a typed `2026-03-12` shows `3/12/2026`;
 *  - Ctrl+P after a fill (Ctrl+D, a fill-handle drag, a double-click on the handle) opens the print view with the filled
 *    cells, without an error, and the print document's CSS keeps fills (`print-color-adjust: exact`);
 *  - Ctrl+P on a sheet with nothing on it says so in a message box, with no uncaught rejection.
 * `window.print` is replaced by a recorder (a headless browser has no print dialog); everything before it, the print
 * layout the engine plans and the loader builds, is the real one. Chromium by default (SELECTION_BROWSERS=...). Waits on
 * state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-clock-print.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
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
/** A sheet "Clock": `rows` is a list of rows, each a list of cell XML strings. */
const workbook = (rows) => {
	// A to E are wide enough for a long date: Excel widens a column to fit a date typed into it, this engine not yet for a formula's.
	const cols = '<cols><col min="1" max="5" width="18" customWidth="1"/></cols>';
	const sheetData = rows.map((cells, i) => `<row r="${i + 1}">${cells.join('')}</row>`).join('');
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Clock" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf/><xf numFmtId="14" applyNumberFormat="1"/></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', `${XML}<worksheet ${NS}>${cols}<sheetData>${sheetData}</sheetData></worksheet>`],
	]);
};
/** Data: A1:A4 (the neighbour column of the double-click), B1 = 7 (Ctrl+D, drag, double-click). */
const DATA = () => workbook([
	[text('A1', 'a'), '<c r="B1"><v>7</v></c>'],
	[text('A2', 'b')],
	[text('A3', 'c')],
	[text('A4', 'd')],
]);
const EMPTY = () => workbook([]);
/** As an earlier day's save leaves it: A1 `=TODAY()` and B1 `=A1+1`, both short dates, with values cached on 4/9/1900. */
const STORED = () => workbook([
	['<c r="A1" s="1"><f>TODAY()</f><v>100</v></c>', '<c r="B1" s="1"><f>A1+1</f><v>101</v></c>'],
]);

/**
 * As STORED, with 20,000 rows of formulas under it, so the engine takes long enough to build in the background that the load
 * is reported well before it is done.
 */
const STORED_BIG = () => workbook([
	['<c r="A1" s="1"><f>TODAY()</f><v>100</v></c>', '<c r="B1" s="1"><f>A1+1</f><v>101</v></c>'],
	...Array.from({ length: 20_000 }, (_, i) => {
		const r = i + 2;
		return [`<c r="A${r}"><v>${r}</v></c>`, `<c r="B${r}"><f>A${r}*2</f><v>${r * 2}</v></c>`, `<c r="C${r}"><f>B${r}+A${r}</f><v>${r * 3}</v></c>`];
	}),
]);

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const open = async (page, base, bytes) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step('viewer is up', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c') && el.shadowRoot.querySelector('.xfb-name'));
	}, null, { timeout: 60_000, polling: 'raf' }));
	await page.evaluate(() => {
		window.__errors = [];
		window.__rejections = [];
		window.__atLoad = null;
		// The page opens a sample of its own first: only the load that shows a date in A1 is the file this test opens.
		document.querySelector('nitro-xlsx').addEventListener('nitro-load', () => {
			const a1 = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-A1]')?.textContent.trim() ?? '';
			if (/^\d{1,2}\/\d{1,2}\/\d{4}$/.test(a1)) window.__atLoad = a1;
		});
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
		window.addEventListener('unhandledrejection', (e) => window.__rejections.push(String((e.reason && e.reason.message) || e.reason)));
		// A headless browser has no print dialog: record the print layout at the moment the browser would print it.
		window.__prints = [];
		window.print = () => {
			const el = document.querySelector('nitro-xlsx');
			const sr = el.shadowRoot;
			const styles = [...document.querySelectorAll('style[data-nxp]'), ...sr.querySelectorAll('style[data-nxp]')];
			window.__prints.push({
				pages: sr.querySelectorAll('.nxp-page').length,
				css: styles.map((s) => s.textContent).join('\n'),
				cells: Object.fromEntries([...sr.querySelectorAll('.nxp-surface [data-testid^=cell-]')].map((n) => [n.dataset.testid, n.textContent.trim()])),
			});
			window.dispatchEvent(new Event('afterprint'));
		};
	});
	await page.locator('input[type=file]').setInputFiles({ name: 'clock.xlsx', mimeType: 'application/octet-stream', buffer: bytes });
	await step('workbook opens', pollUntil(page, () => {
		const el = document.querySelector('nitro-xlsx');
		return [...el.shadowRoot.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim()).join();
	}, null, (t) => t === 'Clock', { timeout: TIMEOUT, label: 'sheet tabs' }));
};

/** The viewer-only page (no editor is built): open `bytes` and wait for the grid. */
const openViewerOnly = async (page, base, bytes) => {
	await page.goto(`${base}/xlsx-view.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step('viewer is up', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document);
	}, null, { timeout: 60_000, polling: 'raf' }));
	await page.evaluate(() => {
		const el = document.querySelector('nitro-xlsx');
		window.__atLoad = null;
		// The page's own sample can still be loading (the first paint comes before its load report): only the load of
		// the document opened after this point is the file this test opens.
		const sample = el.document;
		el.addEventListener('nitro-load', () => {
			if (el.document !== sample) window.__atLoad = el.shadowRoot.querySelector('[data-testid=cell-A1]')?.textContent.trim() ?? '';
		});
	});
	await page.locator('input[type=file]').setInputFiles({ name: 'stored.xlsx', mimeType: 'application/octet-stream', buffer: bytes });
	await step('the grid is painted', pollUntil(page, () => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		return sr.querySelector('[data-testid=cell-A1]') ? sr.querySelector('[data-testid=cell-A1]').textContent.trim() : '';
	}, null, (t) => t !== '', { timeout: TIMEOUT, label: 'A1 shows' }));
};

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
const shown = (page, ref) =>
	page.evaluate((r) => { const n = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid=cell-${r}]`); return n ? n.textContent.trim() : ''; }, ref);
const waitCell = (page, ref, want) =>
	pollUntil(page, (r) => { const n = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid=cell-${r}]`); return n ? n.textContent.trim() : ''; }, ref, (t) => t === want, { timeout: TIMEOUT, label: `${ref} shows "${want}"` });
const waitSelection = (page, want) =>
	pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === want, { timeout: TIMEOUT, label: `selection is ${want}` });
const select = async (page, g, ref) => {
	const p = point(g, ref);
	await page.mouse.click(p.x, p.y);
	await step(`${ref} is selected`, waitSelection(page, ref));
};
/** The fill handle at the bottom-right corner of `last`, once it is drawn (a person presses the handle they can see). */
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
/** Type `s` into the selected cell and commit it with Enter. */
const enter = async (page, g, ref, s) => {
	await select(page, g, ref);
	await page.keyboard.type(s);
	await page.keyboard.press('Enter');
};
/** `m/d/yyyy` of the browser's own local date, `days` from now. */
const dateText = (page, days = 0) =>
	page.evaluate((n) => { const d = new Date(); d.setDate(d.getDate() + n); return `${d.getMonth() + 1}/${d.getDate()}/${d.getFullYear()}`; }, days);

/** Ctrl+P, then wait for the print layout the browser would print; the layout is what `window.print` recorded. */
const printNow = async (page) => {
	await page.keyboard.press('Control+p');
	return step('the print view opens', pollUntil(page, () => window.__prints.length, null, (n) => n >= 1, { timeout: TIMEOUT, label: 'a print' }))
		.then(() => page.evaluate(() => window.__prints[0]));
};
/** What the filled cell must show in the print view, the print CSS must keep fills, and nothing may have failed. */
const checkPrint = async (page, view, cell, want) => {
	if (view.pages < 1) return `the print view has ${view.pages} pages`;
	if (view.cells[`cell-${cell}`] !== want) return `the print view shows ${cell}="${view.cells[`cell-${cell}`]}", want ${want}`;
	if (!/print-color-adjust:\s*exact/.test(view.css)) return 'the print CSS has no print-color-adjust: exact';
	if (!/-webkit-print-color-adjust:\s*exact/.test(view.css)) return 'the print CSS has no -webkit-print-color-adjust: exact';
	const failed = await page.evaluate(() => ({ errors: window.__errors, rejections: window.__rejections }));
	if (failed.errors.length || failed.rejections.length) return `errors ${JSON.stringify(failed.errors)} rejections ${JSON.stringify(failed.rejections)}`;
	return null;
};

const CHECKS = [
	{
		id: 'xlsx.clock.today-now-and-iso-entry-show-dates',
		// Catches: `=TODAY()` showing a serial or the harness's fixed 10/3/2026, `=TODAY()+30` showing 46328-style serials, `=NOW()` with
		// no time, and `2026-03-12` shown as typed instead of the short date Excel gives it.
		fn: async (page) => {
			const g = await geom(page);
			await enter(page, g, 'E1', '=TODAY()');
			const before = await dateText(page);
			await step('E1 shows today', pollUntil(page, (r) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid=cell-${r}]`)?.textContent.trim() ?? '', 'E1', (t) => /^\d{1,2}\/\d{1,2}\/\d{4}$/.test(t), { timeout: TIMEOUT, label: 'E1 is a date' }));
			const got = await shown(page, 'E1');
			const after = await dateText(page);
			if (got !== before && got !== after) return `=TODAY() shows "${got}", the browser's date is ${before}`;
			await enter(page, g, 'E2', '=TODAY()+30');
			await step('E2 is a date', pollUntil(page, (r) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid=cell-${r}]`)?.textContent.trim() ?? '', 'E2', (t) => t !== '', { timeout: TIMEOUT, label: 'E2 shows' }));
			const plus = await shown(page, 'E2');
			const want30 = [await dateText(page, 30)];
			if (!want30.includes(plus) && plus !== (await dateText(page, 31))) return `=TODAY()+30 shows "${plus}", want ${want30[0]}`;
			await enter(page, g, 'E3', '=NOW()');
			await step('E3 shows a date and a time', pollUntil(page, (r) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid=cell-${r}]`)?.textContent.trim() ?? '', 'E3', (t) => /^\d{1,2}\/\d{1,2}\/\d{4} \d{1,2}:\d{2}$/.test(t), { timeout: TIMEOUT, label: 'E3 is a date-time' }));
			await enter(page, g, 'E4', '2026-03-12');
			await step('E4 shows the short date', waitCell(page, 'E4', '3/12/2026'));
			// One undo takes the entry and its date format away together.
			await page.keyboard.press('Control+z');
			await step('Undo clears E4', waitCell(page, 'E4', ''));
			return null;
		},
	},
	...[
		['ctrl-d', 'B3', async (page, g) => {
			await select(page, g, 'B1');
			await page.keyboard.press('Shift+ArrowDown');
			await page.keyboard.press('Shift+ArrowDown');
			await step('B1:B3 is selected', waitSelection(page, 'B1:B3'));
			await page.keyboard.press('Control+d');
			await step('B3 is filled', waitCell(page, 'B3', '7'));
		}],
		['fill-handle-drag', 'B4', async (page, g) => {
			await select(page, g, 'B1');
			const h = await handle(page, g, 'B1');
			const to = point(g, 'B4');
			await page.mouse.move(h.x, h.y);
			await page.mouse.down();
			await page.mouse.move(to.x, to.y, { steps: 8 });
			await page.mouse.up();
			await step('B4 is filled', waitCell(page, 'B4', '7'));
		}],
		['double-click-fill', 'B4', async (page, g) => {
			await select(page, g, 'B1');
			const h = await handle(page, g, 'B1');
			await page.mouse.dblclick(h.x, h.y);
			await step('B4 is filled', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-B4]')?.textContent.trim() ?? '', null, (t) => t !== '', { timeout: TIMEOUT, label: 'B4 shows' }));
		}],
	].map(([name, cell, doFill]) => ({
		id: `xlsx.print.after-${name}-opens-the-print-view`,
		// Catches: Ctrl+P after a fill throwing `sheet "Clock" has nothing to print` (the print plan read the sheet as opened, not as
		// edited), and a print view that lacks the filled cells.
		fn: async (page) => {
			const g = await geom(page);
			await doFill(page, g);
			const want = await shown(page, cell);
			if (want === '') return `${cell} is empty after the fill`;
			const view = await printNow(page);
			return checkPrint(page, view, cell, want);
		},
	})),
	{
		id: 'xlsx.clock.stored-today-in-a-viewer-only-open-shows-the-saved-value',
		// Catches: a viewer-only open running an engine on the way to the load report or the first scroll (a multi-second stall on a
		// big workbook) to replace the TODAY() a file was saved with: the open must paint, report the load and scroll like a
		// file without a clock, which shows the values as saved (refreshing them needs a build of the engine that does not block).
		viewer: true,
		fn: async (page) => {
			await step('nitro-load fires', pollUntil(page, () => window.__atLoad, null, (t) => t !== null, { timeout: TIMEOUT, label: 'nitro-load' }));
			const atLoad = await page.evaluate(() => window.__atLoad);
			if (atLoad !== '4/9/1900') return `nitro-load fired with A1 showing "${atLoad}", not the saved 4/9/1900`;
			// After a worker round trip (the worker answers once any step it was running is over) the grid is still as saved.
			await page.evaluate(() => document.querySelector('nitro-xlsx').shellAction('ui'));
			const [a1, b1] = [await shown(page, 'A1'), await shown(page, 'B1')];
			if (a1 !== '4/9/1900' || b1 !== '4/10/1900') return `a viewer-only open shows A1 "${a1}" and B1 "${b1}", not the saved 4/9/1900 and 4/10/1900`;
			const failed = await page.evaluate(() => ({ errors: window.__errors || [] }));
			if (failed.errors.length) return `errors ${JSON.stringify(failed.errors)}`;
			return null;
		},
	},
	{
		id: 'xlsx.clock.stored-today-in-an-editable-open-shows-today-after-the-load',
		// Catches: an editable open that keeps the TODAY() a file was saved with (and `=A1+1` beside it) instead of today and tomorrow,
		// or that calculates them before the load is reported (a blocking engine run: nitro-load fired late and scrolling stalled).
		big: true,
		fn: async (page) => {
			const before = await dateText(page);
			await step('nitro-load fires', pollUntil(page, () => window.__atLoad, null, (t) => t !== null, { timeout: TIMEOUT, label: 'nitro-load' }));
			const atLoad = await page.evaluate(() => window.__atLoad);
			if (atLoad !== '4/9/1900') return `nitro-load fired with A1 showing "${atLoad}", not the saved 4/9/1900: the clock was calculated before the load was reported`;
			await step('A1 leaves the saved date', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-A1]')?.textContent.trim() ?? '', null, (t) => t !== '' && t !== '4/9/1900', { timeout: 60_000, label: 'A1 is replaced' }));
			const got = await shown(page, 'A1');
			const after = await dateText(page);
			if (got !== before && got !== after) return `=TODAY() shows "${got}", the browser's date is ${before}`;
			const next = await dateText(page, got === before ? 1 : 2);
			await step('B1 follows A1', waitCell(page, 'B1', next));
			const failed = await page.evaluate(() => ({ errors: window.__errors || [] }));
			if (failed.errors.length) return `errors ${JSON.stringify(failed.errors)}`;
			return null;
		},
	},
	{
		id: 'xlsx.print.an-empty-sheet-says-so-in-a-message-box',
		// Catches: a print that fails with an uncaught rejection and nothing on screen (Ctrl+P on a sheet with nothing on it).
		fn: async (page) => {
			await select(page, await geom(page), 'A1');
			await page.keyboard.press('Control+p');
			const box = page.getByTestId('print-error');
			await step('the message box opens', box.waitFor({ state: 'visible', timeout: TIMEOUT }));
			const said = await page.getByTestId('print-error-text').textContent();
			if (!/nothing to print/.test(said)) return `the message says "${said}"`;
			await page.getByTestId('print-error-ok').click();
			await step('OK closes it', box.waitFor({ state: 'detached', timeout: TIMEOUT }));
			const failed = await page.evaluate(() => ({ prints: window.__prints.length, rejections: window.__rejections }));
			if (failed.prints) return 'the browser was asked to print an empty sheet';
			if (failed.rejections.length) return `uncaught: ${JSON.stringify(failed.rejections)}`;
			return null;
		},
		empty: true,
	},
];

export async function runXlsxClockPrintChecks(browserNames) {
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
						if (c.viewer) {
							await openViewerOnly(page, server.url, STORED());
						} else {
							await open(page, server.url, c.empty ? EMPTY() : c.big ? STORED_BIG() : DATA());
							if (c.big) await step('the workbook is painted', waitCell(page, 'A1', '4/9/1900'));
							else if (!c.empty) await step('the workbook is painted', waitCell(page, 'A1', 'a'));
						}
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
	const summary = `xlsx clock and print: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxClockPrintChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
