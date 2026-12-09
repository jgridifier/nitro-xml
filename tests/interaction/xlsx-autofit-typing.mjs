// SPDX-License-Identifier: MIT
/**
 * xlsx everyday typing (#1191): a date typed into a default-width column, or Currency applied to a number, widens the column
 * instead of painting `########`; Wrap Text grows the row; Alt+Enter breaks a line in the cell editor and the formula bar (and
 * turns Wrap Text on); Ctrl+; and Ctrl+Shift+: enter the date and the time. A column or row the file sized by hand is left alone,
 * one Ctrl+Z takes the value and its automatic size back together, and the saved file stores `<col width>` / `<row ht>` without
 * customWidth / customHeight. Real keys against the xlsx demo (Chromium by default).
 * Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-autofit-typing.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const LONG = 'alpha beta gamma delta epsilon zeta eta theta iota kappa lambda';

/**
 * One sheet. A2 is a long text and B2 the number 1234.5. Column E is 8.43 wide with customWidth, row 9 is 15pt with customHeight and
 * holds a wrapped cell (style 1), so those two are the "sized by hand" cases. Everything else is default size.
 */
const workbook = () => {
	const sheet =
		`${XML}<worksheet ${NS}><cols><col min="5" max="5" width="8.43" customWidth="1"/></cols><sheetData>` +
		`<row r="2"><c r="A2" t="inlineStr"><is><t>${LONG}</t></is></c><c r="B2"><v>1234.5</v></c></row>` +
		`<row r="9" ht="15" customHeight="1"><c r="A9" s="1" t="inlineStr"><is><t>x</t></is></c></row>` +
		'</sheetData></worksheet>';
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf/><xf applyAlignment="1"><alignment wrapText="1"/></xf></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', sheet],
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

/** The demo with this test's workbook loaded as an editor. */
const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push(`${e.detail && e.detail.code}: ${e.detail && e.detail.message}`));
	});
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'typing.xlsx', mimeType: 'application/octet-stream', buffer: workbook() });
	await step('workbook opens', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const tabs = [...el.shadowRoot.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim());
		const a2 = el.shadowRoot.querySelector('[data-testid="cell-A2"]');
		return tabs.join() === 'Data' && !!a2 && a2.textContent.includes('alpha');
	}, null, { timeout: TIMEOUT, polling: 'raf' }));
};

/** What the grid paints for a cell: its text, its size, and (read only if painted) nothing else. */
const painted = (page, ref) =>
	inEl(page, 'xlsx', (el, sr, r) => {
		const c = sr.querySelector(`[data-testid="cell-${r}"]`);
		if (!c) return null;
		const b = c.getBoundingClientRect();
		return { text: (c.querySelector('.xg-t') || c).textContent, w: Math.round(b.width), h: Math.round(b.height) };
	}, ref);
const waitPainted = (page, ref, ok, label) =>
	pollUntil(page, (r) => {
		const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
		if (!c) return null;
		const b = c.getBoundingClientRect();
		return { text: (c.querySelector('.xg-t') || c).textContent, w: Math.round(b.width), h: Math.round(b.height), errors: window.__errors.slice() };
	}, ref, (p) => !!p && ok(p), { timeout: TIMEOUT, label });
/** The width of column `col` and height of row `row` (1-based), from the headers. */
const headers = (page) =>
	inEl(page, 'xlsx', (el, sr) => ({
		cols: Object.fromEntries([...sr.querySelectorAll('.xg-hdr-col .xg-hd')].map((h) => [h.textContent.trim(), Math.round(h.getBoundingClientRect().width)])),
		rows: Object.fromEntries([...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((h) => [h.textContent.trim(), Math.round(h.getBoundingClientRect().height)])),
	}));
const waitHeaders = (page, ok, label) =>
	pollUntil(page, () => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		return {
			cols: Object.fromEntries([...sr.querySelectorAll('.xg-hdr-col .xg-hd')].map((h) => [h.textContent.trim(), Math.round(h.getBoundingClientRect().width)])),
			rows: Object.fromEntries([...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((h) => [h.textContent.trim(), Math.round(h.getBoundingClientRect().height)])),
		};
	}, null, ok, { timeout: TIMEOUT, label });

const nameBox = (page) => page.locator('.xfb-name');
const goTo = async (page, ref) => {
	await nameBox(page).click();
	await page.keyboard.type(ref);
	await page.keyboard.press('Enter');
	await step(`selection is ${ref}`, pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` }));
};
const saved = async (page) => zipEntries(Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save()))));
const sheetXml = async (page) => (await saved(page))['xl/worksheets/sheet1.xml']().toString('utf8');
const stylesXml = async (page) => (await saved(page))['xl/styles.xml']().toString('utf8');
const today = (page) =>
	page.evaluate(() => {
		const d = new Date();
		return `${d.getMonth() + 1}/${d.getDate()}/${d.getFullYear()}`;
	});

const CHECKS = [
	{
		id: 'xlsx.typed-date-widens-the-column-and-undoes-with-it',
		// Catches: a date typed into a default-width column painting `########`; the widened column left behind by Ctrl+Z (a second
		// undo step); and the automatic width saved as customWidth (Excel would never re-fit it) or not saved at all.
		fn: async (page) => {
			await goTo(page, 'D5');
			const before = (await headers(page)).cols.D;
			await page.keyboard.type('2024-01-15');
			await page.keyboard.press('Enter');
			const p = await step('date is painted', waitPainted(page, 'D5', (c) => c.text.trim() !== '' && !c.text.includes('#'), 'D5 shows the date'));
			if (!/2024/.test(p.text)) return `D5 paints "${p.text}", want the date`;
			const h = await headers(page);
			if (!(h.cols.D > before)) return `column D is ${h.cols.D}px after the entry, was ${before}px`;
			const xml = await sheetXml(page);
			const col = /<col [^>]*min="4"[^>]*>/.exec(xml);
			if (!col || !/width="/.test(col[0])) return `saved sheet has no <col> for D: ${col && col[0]}`;
			if (/customWidth/.test(col[0])) return `automatic width saved as customWidth: ${col[0]}`;
			await page.keyboard.press('Control+z');
			await step('one undo takes value and width back', waitHeaders(page, (s) => s.cols.D === before, 'column D back to its width'));
			const after = await painted(page, 'D5');
			if (after && after.text.trim() !== '') return `D5 still paints "${after.text}" after one Ctrl+Z`;
			return null;
		},
	},
	{
		id: 'xlsx.currency-shortcut-widens-the-column',
		// Catches: Ctrl+Shift+4 on 1234.5 in a default-width column painting `########` instead of widening the column.
		fn: async (page) => {
			await goTo(page, 'B2');
			const before = (await headers(page)).cols.B;
			await page.keyboard.press('Control+Shift+$');
			const p = await step('currency is painted', waitPainted(page, 'B2', (c) => c.text.includes('$'), 'B2 shows currency'));
			if (p.text.includes('#')) return `B2 paints "${p.text}"`;
			if (!/1,234\.50/.test(p.text)) return `B2 paints "${p.text}", want $1,234.50`;
			if (!((await headers(page)).cols.B > before)) return `column B did not widen from ${before}px`;
			return null;
		},
	},
	{
		id: 'xlsx.wrap-text-grows-the-row',
		// Catches: Wrap Text leaving the row at 20px so only the last line shows; and the automatic height saved as customHeight.
		fn: async (page) => {
			await goTo(page, 'A2');
			const before = (await headers(page)).rows['2'];
			await page.getByTestId('ribbon-command-home.wrap-text').locator('visible=true').click();
			const h = await step('row grows', waitHeaders(page, (s) => s.rows['2'] > before + 20, 'row 2 taller'));
			const cell = await painted(page, 'A2');
			if (!cell || cell.h !== h.rows['2']) return `A2 paints ${JSON.stringify(cell)} but row 2 is ${h.rows['2']}px`;
			const xml = await sheetXml(page);
			const row = /<row [^>]*r="2"[^>]*>/.exec(xml);
			if (!row || !/ht="/.test(row[0])) return `saved row 2 has no ht: ${row && row[0]}`;
			if (/customHeight/.test(row[0])) return `automatic height saved as customHeight: ${row[0]}`;
			await page.keyboard.press('Control+z');
			await step('undo takes the wrap and height back', waitHeaders(page, (s) => s.rows['2'] === before, 'row 2 back to its height'));
			return null;
		},
	},
	{
		id: 'xlsx.alt-enter-breaks-a-line-in-the-cell-editor',
		// Catches: Alt+Enter doing nothing (or committing) in the in-cell editor, the saved value losing the line break, Wrap Text
		// staying off, and the row staying one line tall.
		fn: async (page) => {
			await goTo(page, 'F3');
			await page.keyboard.type('a');
			await page.keyboard.press('Alt+Enter');
			await page.keyboard.type('b');
			await page.keyboard.press('Alt+Enter');
			await page.keyboard.type('c');
			const lines = await step('editor holds three lines', pollUntil(page, () => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-edit')].map((e) => e.textContent).join('|'), null, (t) => t === 'a\nb\nc', { timeout: TIMEOUT, label: 'editor text' }));
			if (lines !== 'a\nb\nc') return `editor holds ${JSON.stringify(lines)}`;
			await page.keyboard.press('Enter');
			await step('row 3 holds three lines', waitHeaders(page, (s) => s.rows['3'] >= 60, 'row 3 three lines tall'));
			const xml = await sheetXml(page);
			if (!/a\nb\nc/.test(xml) && !/a&#10;b&#10;c/.test(xml)) {
				const sst = (await saved(page))['xl/sharedStrings.xml'];
				if (!sst || !/a\nb\nc|a&#10;b&#10;c/.test(sst().toString('utf8'))) return 'the saved value lost its line breaks';
			}
			if (!/wrapText="1"/.test(await stylesXml(page))) return 'Wrap Text was not turned on';
			await page.keyboard.press('Control+z');
			await step('one undo takes value, wrap and height back', waitHeaders(page, (s) => s.rows['3'] === 20, 'row 3 back to 20px'));
			return null;
		},
	},
	{
		id: 'xlsx.alt-enter-breaks-a-line-in-the-formula-bar',
		// Catches: Alt+Enter doing nothing in the formula bar, or committing the cell from it.
		fn: async (page) => {
			await goTo(page, 'F4');
			await page.keyboard.press('F2');
			await page.keyboard.type('a');
			await page.locator('.xfb-field').click();
			await page.keyboard.press('Alt+Enter');
			await page.keyboard.type('b');
			const text = await step('formula bar holds two lines', pollUntil(page, () => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				return (sr.querySelector('.xfb-field') || {}).textContent;
			}, null, (t) => typeof t === 'string' && t.includes('\n') && t.endsWith('b'), { timeout: TIMEOUT, label: 'formula bar text' }));
			if (text.replace(/ /g, ' ') !== 'a\nb') return `formula bar holds ${JSON.stringify(text)}`;
			await page.keyboard.press('Enter');
			await step('row 4 holds two lines', waitHeaders(page, (s) => s.rows['4'] >= 40, 'row 4 two lines tall'));
			return null;
		},
	},
	{
		id: 'xlsx.ctrl-semicolon-and-ctrl-colon-enter-the-date-and-time',
		// Catches: Ctrl+; and Ctrl+Shift+: doing nothing, entering text instead of a date or time value, inserting at the wrong place
		// while editing, and the date painting `########`.
		fn: async (page) => {
			const date = await today(page);
			await goTo(page, 'H2');
			await page.keyboard.press('Control+;');
			const d = await step('date is entered', waitPainted(page, 'H2', (c) => c.text.trim() !== '', 'H2 shows the date'));
			if (d.text.trim() !== date) return `Ctrl+; entered "${d.text}", want ${date}`;
			await goTo(page, 'H3');
			await page.keyboard.press('Control+Shift+:');
			const t = await step('time is entered', waitPainted(page, 'H3', (c) => c.text.trim() !== '', 'H3 shows the time'));
			if (!/^\d{1,2}:\d{2} [AP]M$/.test(t.text.trim())) return `Ctrl+Shift+: entered "${t.text}", want h:mm AM/PM`;
			await goTo(page, 'H4');
			await page.keyboard.type('on ');
			await page.keyboard.press('Control+;');
			const text = await step('date goes in at the caret', pollUntil(page, () => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-edit')].map((e) => e.textContent).join('|'), null, (v) => v.length > 3, { timeout: TIMEOUT, label: 'editor text' }));
			if (text !== `on ${date}`) return `editing Ctrl+; left "${text}", want "on ${date}"`;
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.hand-sized-column-and-row-keep-their-size',
		// Catches: autowidth widening a column the file sized (customWidth), which Excel leaves at `########`, and autofit growing a row
		// the file sized (customHeight).
		fn: async (page) => {
			const before = await headers(page);
			await goTo(page, 'E7');
			await page.keyboard.type('2024-01-15');
			await page.keyboard.press('Enter');
			const p = await step('date is painted', waitPainted(page, 'E7', (c) => c.text.trim() !== '', 'E7 shows something'));
			if (!p.text.includes('#')) return `E7 paints "${p.text}", want #### for a column sized by the file`;
			await goTo(page, 'A9');
			await page.keyboard.type(`${LONG} ${LONG}`);
			await page.keyboard.press('Enter');
			await step('A9 holds the text', waitPainted(page, 'A9', (c) => c.text.includes('alpha'), 'A9 shows the text'));
			const after = await headers(page);
			if (after.cols.E !== before.cols.E) return `column E went from ${before.cols.E}px to ${after.cols.E}px`;
			if (after.rows['9'] !== before.rows['9']) return `row 9 went from ${before.rows['9']}px to ${after.rows['9']}px`;
			return null;
		},
	},
];

export async function runXlsxAutofitTypingChecks(browserNames) {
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
						await open(page, server.url);
						msg = await c.fn(page);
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
	const summary = `xlsx autofit typing: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxAutofitTypingChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
