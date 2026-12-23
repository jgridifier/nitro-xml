// SPDX-License-Identifier: MIT
/**
 * Print Titles in the xlsx editor (#1306): the rows named in Page Layout > Print Titles open every printed page after the
 * first, ahead of that page's own rows, and the Print Titles box has Columns to repeat at left next to Rows to repeat at top.
 *  - Rows to repeat at top, set through the dialog, are the first rows of pages 2 and up of the print (Ctrl+P) and page 1 does not
 *    print them twice; the rows carry on where the page before ended.
 *  - Columns to repeat at left saved with the rows are one name in Excel's form (`'Data Sheet'!$A:$A,'Data Sheet'!$1:$2`), and
 *    the reopened file shows both fields; clearing the rows keeps the columns.
 *  - A refused field says why in the box and writes nothing; a file whose Print_Titles name cannot be read is refused when printing
 *    (a message box and a `nitro-error`), with the name left as it was.
 * `window.print` is replaced by a recorder (a headless browser has no print dialog); the print layout the engine plans and the
 * loader builds is the real one. Chromium by default (SELECTION_BROWSERS=...). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-print-titles.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const ROWS = 120;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const num = (ref, v) => `<c r="${ref}"><v>${v}</v></c>`;

/** One sheet, "Data Sheet" (a name that needs quoting in a reference), 120 rows tall: three printed pages on Letter. */
const workbook = (names = '') => {
	const rows = Array.from({ length: ROWS }, (_, i) => `<row r="${i + 1}">${num(`A${i + 1}`, i + 1)}${num(`B${i + 1}`, (i + 1) * 2)}</row>`);
	const sheet = `${XML}<worksheet ${NS}><sheetData>${rows.join('')}</sheetData><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/><pageSetup paperSize="1"/></worksheet>`;
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Data Sheet" sheetId="1" r:id="rId1"/></sheets>${names}</workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`],
		['xl/worksheets/sheet1.xml', sheet],
	]);
};
/** The name as Excel wrote it for a file whose rows to repeat are 1 to 2 and columns A. */
const EXCEL_NAMES = `<definedNames><definedName name="_xlnm.Print_Titles" localSheetId="0">'Data Sheet'!$A:$A,'Data Sheet'!$1:$2</definedName></definedNames>`;
/** A name Excel would not write: a cell range, not rows or columns. */
const BAD_NAMES = `<definedNames><definedName name="_xlnm.Print_Titles" localSheetId="0">'Data Sheet'!$A$1:$B$2</definedName></definedNames>`;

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

const opened = (page) =>
	page.waitForFunction(
		() => {
			const el = document.querySelector('nitro-xlsx');
			const a1 = el.shadowRoot.querySelector('[data-testid="cell-A1"]');
			return !!el.document && !el.document._eR && !!a1 && a1.textContent.trim() === '1';
		},
		null,
		{ timeout: TIMEOUT, polling: 'raf' },
	);

/** The demo with `bytes` loaded as an editor, on the Page Layout tab; print is recorded instead of opening a dialog. */
const open = async (page, base, bytes) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'titles.xlsx', mimeType: 'application/octet-stream', buffer: bytes });
	await step('workbook opens', opened(page));
	await page.evaluate(() => {
		window.__nitroErrors = [];
		window.__prints = [];
		const el = document.querySelector('nitro-xlsx');
		el.addEventListener('nitro-error', (e) => window.__nitroErrors.push(`${e.detail && e.detail.code}: ${e.detail && e.detail.message}`));
		// A headless browser has no print dialog: record, per printed page, the rows of column A it holds, in paint order.
		window.print = () => {
			const sr = el.shadowRoot;
			window.__prints.push([...sr.querySelectorAll('.nxp-page')].map((p) => [...p.querySelectorAll('[data-testid^=cell-A]')].map((n) => Number(n.dataset.testid.slice('cell-A'.length)))));
			window.dispatchEvent(new Event('afterprint'));
		};
	});
	await page.locator('button[role=tab][data-t="Page Layout"]').click();
	await step('Page Layout tab selected', page.locator('button[role=tab][data-t="Page Layout"][aria-selected=true]').waitFor({ state: 'visible', timeout: TIMEOUT }));
};

const cell = (page, ref) => page.getByTestId(`cell-${ref}`);
const BTN = (page, id) => page.getByTestId(`ribbon-command-${id}`).locator('visible=true');
const waitSetup = (page, test, label) => step(`setup: ${label}`, pollUntil(page, () => {
	const raw = document.querySelector('nitro-xlsx')._ch?.querySelector('.t button[aria-current="true"]')?.dataset.pl;
	return raw ? JSON.parse(raw) : null;
}, null, (s) => !!s && test(s), { timeout: TIMEOUT, label }));

/** Open Print Titles, type both fields, press OK; resolves once the box has closed. */
const setTitles = async (page, rows, cols) => {
	await BTN(page, 'page.print-titles-dialog').click();
	const rowsBox = page.getByTestId('print-titles-rows');
	await step('the Print Titles box opens', rowsBox.waitFor({ state: 'visible', timeout: TIMEOUT }));
	await rowsBox.fill(rows);
	await page.getByTestId('print-titles-cols').fill(cols);
	await page.getByTestId('print-titles-ok').click();
	await step('the Print Titles box closes', rowsBox.waitFor({ state: 'hidden', timeout: TIMEOUT }));
};

const saved = async (page) => zipEntries(Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save()))));
const bookXml = (entries) => entries['xl/workbook.xml']().toString('utf8');

/** Ctrl+P on the grid; resolves with the rows of column A on each printed page. */
const printNow = async (page) => {
	await cell(page, 'A1').click();
	await page.keyboard.press('Control+p');
	await step('the print view opens', pollUntil(page, () => window.__prints.length, null, (n) => n >= 1, { timeout: 60_000, label: 'a print' }));
	return page.evaluate(() => window.__prints[0]);
};

const CHECKS = [
	{
		id: 'xlsx.print-titles.rows-repeat-at-the-top-of-pages-2-and-up-and-page-1-is-not-doubled',
		// Catches: print titles saved but not repeated (pages 2 and 3 starting at their own first row), page 1 printing the title
		// rows twice, a page that leaves no room for the repeated rows (they would be cut or push rows off the page), and a page
		// that skips or repeats a body row.
		fn: async (page) => {
			await setTitles(page, '$1:$2', '');
			await waitSetup(page, (s) => s.pt === '$1:$2', 'the rows are reported');
			const pages = await printNow(page);
			if (pages.length < 3) return `${pages.length} printed pages, want at least 3: ${JSON.stringify(pages)}`;
			const first = pages[0];
			if (first[0] !== 1 || first.filter((r) => r === 1).length !== 1 || first.filter((r) => r === 2).length !== 1) return `page 1 does not start with rows 1 and 2 once: ${first.slice(0, 5)}`;
			// The painter keeps a row or so past the page's edge in the DOM (the paper clips it), so a page may list its successor's
			// first row: a page may reach the row its successor starts at, never fall short of it, and never start before it.
			let reach = Math.max(...first);
			let start = 1;
			for (const [i, rows] of pages.slice(1).entries()) {
				if (rows[0] !== 1 || rows[1] !== 2) return `page ${i + 2} starts with ${rows.slice(0, 4)}, want the title rows 1 and 2`;
				const body = rows.slice(2);
				if (body.some((r, k) => r !== body[0] + k)) return `page ${i + 2} skips or repeats a row: ${body}`;
				if (body[0] <= start) return `page ${i + 2} starts its own rows at ${body[0]}, not after the page before (${start})`;
				if (body[0] > reach + 1) return `page ${i + 2} skips rows ${reach + 1} to ${body[0] - 1}`;
				start = body[0];
				reach = Math.max(...body);
			}
			if (reach !== ROWS) return `the pages end at row ${reach}, want ${ROWS}`;
			return null;
		},
	},
	{
		id: 'xlsx.print-titles.columns-to-repeat-at-left-save-with-the-rows-and-reopen',
		// Catches: the Columns field missing, a name written without the sheet quotes or in an order Excel does not use, setting
		// the columns wiping the rows (or the rows wiping the columns), and a reopened file whose box is empty.
		fn: async (page, server) => {
			await setTitles(page, '$1:$2', '$A:$A');
			await waitSetup(page, (s) => s.pt === '$1:$2' && s.pc === '$A:$A', 'both fields are reported');
			let book = bookXml(await saved(page));
			if (!book.includes(`<definedName name="_xlnm.Print_Titles" localSheetId="0">'Data Sheet'!$A:$A,'Data Sheet'!$1:$2</definedName>`)) return `no name in Excel's form: ${book}`;
			const bytes = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
			const second = await page.context().newPage();
			await open(second, server.url, Buffer.from(bytes));
			await waitSetup(second, (s) => s.pt === '$1:$2' && s.pc === '$A:$A', 'the reopened file reports both');
			await BTN(second, 'page.print-titles-dialog').click();
			const rows = second.getByTestId('print-titles-rows');
			await step('the box opens with the saved fields', rows.waitFor({ state: 'visible', timeout: TIMEOUT }));
			const shown = [await rows.inputValue(), await second.getByTestId('print-titles-cols').inputValue()];
			if (shown.join('|') !== '$1:$2|$A:$A') return `the box shows ${shown.join('|')}, want $1:$2|$A:$A`;
			// Clearing the rows keeps the columns; the name is the columns alone.
			await rows.fill('');
			await second.getByTestId('print-titles-ok').click();
			await step('the box closes', rows.waitFor({ state: 'hidden', timeout: TIMEOUT }));
			await waitSetup(second, (s) => s.pt === null && s.pc === '$A:$A', 'the rows are cleared');
			book = bookXml(await saved(second));
			if (!book.includes(`localSheetId="0">'Data Sheet'!$A:$A</definedName>`) || book.includes('$1:$2')) return `clearing the rows left ${book}`;
			return null;
		},
	},
	{
		id: 'xlsx.print-titles.a-refused-field-says-why-and-writes-nothing',
		// Catches: a Columns field that takes rows (or the reverse), a refusal that closes the box without saying why, and the valid
		// field beside a refused one being written anyway.
		fn: async (page) => {
			await BTN(page, 'page.print-titles-dialog').click();
			const rows = page.getByTestId('print-titles-rows');
			await step('the Print Titles box opens', rows.waitFor({ state: 'visible', timeout: TIMEOUT }));
			await rows.fill('$1:$2');
			await page.getByTestId('print-titles-cols').fill('1:2');
			await page.getByTestId('print-titles-ok').click();
			await step('the box says why', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="print-titles-error"]').textContent, null, (t) => /column/i.test(t), { timeout: TIMEOUT, label: 'refusal text' }));
			if (!(await rows.isVisible())) return 'the Print Titles box closed on a refusal';
			await page.getByTestId('print-titles-cancel').click();
			await step('the box closes', rows.waitFor({ state: 'hidden', timeout: TIMEOUT }));
			if (/Print_Titles/.test(bookXml(await saved(page)))) return 'a refused value was written';
			// The refusal is the expected outcome here: take it out so the harness does not read it as a failure.
			await page.evaluate(() => window.__nitroErrors.splice(0));
			return null;
		},
	},
	{
		id: 'xlsx.print-titles.a-name-excel-wrote-repeats-rows-and-columns-in-the-print',
		bytes: () => workbook(EXCEL_NAMES),
		// Catches: Print_Titles read from the file only in its rows-only form (a name with both parts ignored), and the title rows
		// missing from the pages after the first of a file Excel saved.
		fn: async (page) => {
			const pages = await printNow(page);
			if (pages.length < 3) return `${pages.length} printed pages, want at least 3`;
			for (const [i, rows] of pages.slice(1).entries()) if (rows[0] !== 1 || rows[1] !== 2) return `page ${i + 2} starts with ${rows.slice(0, 3)}, want 1,2`;
			return null;
		},
	},
	{
		id: 'xlsx.print-titles.a-name-that-cannot-be-read-is-refused-when-printing-and-left-alone',
		bytes: () => workbook(BAD_NAMES),
		// Catches: a malformed Print_Titles printed as if the sheet had none (the person never learns why the titles are
		// missing), the refusal not reaching the host as nitro-error, and the name being rewritten by the refusal.
		fn: async (page) => {
			await cell(page, 'A1').click();
			await page.keyboard.press('Control+p');
			const box = page.getByTestId('print-error');
			await step('the message box opens', box.waitFor({ state: 'visible', timeout: TIMEOUT }));
			const said = await page.getByTestId('print-error-text').textContent();
			if (!/print titles/i.test(said)) return `the message says "${said}"`;
			await page.getByTestId('print-error-ok').click();
			await step('OK closes it', box.waitFor({ state: 'detached', timeout: TIMEOUT }));
			const got = await page.evaluate(() => ({ prints: window.__prints.length, errors: window.__nitroErrors.splice(0) }));
			if (got.prints) return 'the browser was asked to print despite the refusal';
			if (!got.errors.some((e) => /^print_titles_invalid:/.test(e))) return `no print_titles_invalid nitro-error: ${got.errors.join(' | ')}`;
			if (!bookXml(await saved(page)).includes(`'Data Sheet'!$A$1:$B$2</definedName>`)) return 'the refusal changed the name';
			return null;
		},
	},
];

export async function runXlsxPrintTitlesChecks(browserNames) {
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
						await open(page, server.url, (c.bytes || workbook)());
						msg = await c.fn(page, server);
						const errors = await page.evaluate(() => window.__nitroErrors.slice());
						if (!msg && errors.length) msg = `nitro-error: ${errors.join(' | ')}`;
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
	const summary = `xlsx print titles: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxPrintTitlesChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
